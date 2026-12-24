// kael-orchestrate: orchestrate mode for the "Kael" model that kael-claude adds to Claude Code.
//
// On each prompt, ask kael-gateway (POST /kael/orchestrate) whether the prompt is a
// large task that splits into separate pieces. If it is, attach a brief the user
// doesn't see: plan, delegate each step to a Sonnet subagent, review. The gateway
// sees the brief's marker and runs the main thread on the planner model.
//
// Off by default: in a benchmark it cost ~5x a Sonnet-only run for ~10% less wall time
// (README, Orchestrate mode). `/orchestrate on` turns it on for this session,
// `/orchestrate off` back off, `/orchestrate` toggles; KAEL_ORCH_DEFAULT=on (or JEV_ORCH_DEFAULT) starts a
// session with it on. The word "swarm" in a prompt orchestrates that turn wide, whatever the toggle
// says. Any failure falls through to a normal prompt.

import { atom, read, update } from 'claude-code'
import type { EngineInterface, Register } from 'claude-code'

import { isHarnessPrompt, recentContext } from './harness'

const enabled = atom({ plugin: 'kael-orchestrate', key: 'enabled' } as const, false)
const active = atom({ plugin: 'kael-orchestrate', key: 'active' } as const, false)
/// Workers (subagents) the planner started during the orchestrated turn: ids still
/// running, and how many have finished. Drives the status line.
const workers = atom({ plugin: 'kael-orchestrate', key: 'workers' } as const, { running: [] as string[], done: 0 })
const NO_WORKERS = { running: [] as string[], done: 0 }

export function statusText(active: boolean, running: number, done: number): string | undefined {
  if (!active && running === 0) return undefined
  if (running === 0 && done === 0) return 'orchestrating · planning'
  const r = `${running} worker${running === 1 ? '' : 's'} running`
  return running === 0 ? `orchestrating · ${done} done, reviewing` : `orchestrating · ${r}, ${done} done`
}

const DEFAULT_GATEWAY = 'http://127.0.0.1:18780'
const CHECK_TIMEOUT_MS = 5000

export const BRIEF = `<kael-orchestrate>
Orchestrate mode (Kael): you are running on the expensive planner model, so plan and review, and leave all file edits to cheaper subagents. Don't use Write, Edit or NotebookEdit yourself in this turn, however small the change.
1. Plan: read only what you need to split the work into self-contained steps, each one checkable on its own. If it is really one small step, that is a plan of one step.
2. Delegate: one Agent call per step, so never bundle unrelated steps into one subagent. Give each a complete brief (the files involved, what to change, how to verify it, what to report back). Don't choose the worker's model: it is picked for you from the task. Run the steps in parallel: put every step that doesn't depend on another and edits different files into ONE message as several Agent calls, never one call per message. Only a step that needs another's result, or edits the same file, waits for it.
3. Review: don't take a worker's report on trust. When the steps report back, check the result against the request yourself (read the diffs, run the tests or the build), send any step that fell short back out as a new Agent call with what was wrong, and only then report to the user. Look hardest at steps that touch security (auth, permissions, secrets, crypto, untrusted input): their workers may run on a cheaper model than yours, so read those diffs line by line.
</kael-orchestrate>`

/// The brief for a prompt that says "swarm": same planner and workers as orchestrate mode, but
/// fanned out as wide as the work allows. Prefers Kael's `mcp__kael__delegate` tool with the
/// worker mailbox (`messaging: true`) when attached, falling back to the built-in Agent tool.
/// It keeps the marker, so the gateway runs the main thread on the planner model.
export const SWARM_BRIEF = `<kael-orchestrate>
Swarm mode (Kael): the user asked for a swarm, so fan this out as wide as the work allows. You are running on the expensive planner model, so plan and review, and leave all file edits to cheaper workers. Don't use Write, Edit or NotebookEdit yourself in this turn, however small the change.
1. Split: read only what you need, then cut the work into the smallest self-contained steps you can, each checkable on its own. Prefer many small steps to a few big ones. Steps that edit the same file are one step.
2. Fan out: if \`mcp__kael__delegate\` is available, start every independent step in parallel with \`mcp__kael__delegate\` (\`messaging: true\` and a clear \`part\` title, so workers run in isolated worktrees and can coordinate via \`send_message\`, \`read_messages\` and \`peers\`), then collect them with \`mcp__kael__wait\`. Only if \`mcp__kael__delegate\` is not available, fall back to one Agent call per step in ONE message. Give each worker a complete, self-contained brief (the files involved, what to change, how to verify it, what to report back). Don't choose the worker's model: it is picked for you from the task. Only a step that needs another's result waits for it.
3. Review: don't take a worker's report on trust. Read the diffs (\`show_diff\` / \`merge\` / \`discard\` when using \`delegate\`), check any mail noted by \`wait\`, run the tests or the build, send any step that fell short back out as a new worker with what was wrong, and only then report to the user. Look hardest at steps that touch security (auth, permissions, secrets, crypto, untrusted input): read those diffs line by line.
</kael-orchestrate>`

const SWARM_REQUEST =
  /(?<![\w-])swarm\s*:(?!\s*(?:disabled|off|false|no)\b)|\b(?:use|run|do|start|launch|try|enable|spin\s+up|spawn)\s+(?:a\s+|the\s+)?swarm\b|\b(?:with|via|using)\s+(?:a\s+|the\s+)?swarm\b|\bswarm\s+mode\b|\bgo\s+swarm\b|(?:^|\b(?:please|just|now|go|to|and|then|so|should|can\s+you|could\s+you|would\s+you|will\s+you|let['’]?s|help\s+me)\s+)\bswarm\s+(?:this|it|that|these|those|them|all|every\b|(?:our|the|this|these|those)\s+\w+)/gi
const CLAUSE_NEGATION =
  /\b(?:no|not|cannot|never|without|skip(?:ping)?|avoid(?:ing)?|instead\s+of|stop|disable(?:d)?|turn\s+off|switch\s+off|[a-z]+n['’]t)\b/i
const NON_NEGATING = /\b(?:don['’]?t|do\s+not)\s+forget\s+to\b/gi
const IGNORED_SWARM =
  /\bdocker\s+swarm\b|\bswarm\s+mode\s*(?::\s*(?:disabled|off|false|no)|(?:is\s+)?(?:disabled|off))\b/gi

/// Whether a prompt explicitly asks for a swarm ("swarm this", "use a swarm", "Swarm: add X"),
/// ignoring questions ("how do I use a swarm?"), plain/descriptive mentions ("fix the swarm view",
/// "they swarm the repo", "docker swarm"), and same-clause negations ("no swarm", "don't use a swarm").
export function wantsSwarm(text: string): boolean {
  for (const rawClause of text.split(/(?<=[\n.;!?,])/)) {
    const trimmed = rawClause.trim()
    if (!trimmed || trimmed.endsWith('?')) continue
    const clause = trimmed.replace(NON_NEGATING, ' ').replace(IGNORED_SWARM, ' ').trim()
    SWARM_REQUEST.lastIndex = 0
    let match: RegExpExecArray | null
    while ((match = SWARM_REQUEST.exec(clause)) !== null) {
      if (!CLAUSE_NEGATION.test(clause.slice(0, match.index))) {
        return true
      }
    }
  }
  return false
}

type Mode = 'toggle' | 'on' | 'off' | 'usage'

export function parseArgs(args: string): Mode {
  const a = args.trim().toLowerCase()
  if (a === '') return 'toggle'
  if (a === 'on' || a === 'off') return a
  return 'usage'
}

/// Whether the session runs on the gateway's model: `kael`, or `jev-code` from before the rename.
async function isKael($: EngineInterface): Promise<boolean> {
  const model = await $.session.model()
  return model.startsWith('kael') || model.startsWith('jev-code')
}

async function showStatus($: EngineInterface): Promise<void> {
  if (!(await isKael($))) {
    $.ui.status(undefined)
    return
  }
  const w = await read($, workers)
  const text = statusText(await read($, active), w.running.length, w.done)
  if (text) {
    $.ui.status(text)
    return
  }
  $.ui.status((await read($, enabled)) ? 'orchestrate: on' : 'orchestrate: off')
}

async function gatewayUrl($: EngineInterface): Promise<string> {
  const base = (await $.env.get('ANTHROPIC_BASE_URL')) ?? DEFAULT_GATEWAY
  return base.replace(/\/+$/, '')
}

/// The folder `kael-claude` started this session in goes along, as the gateway keeps what is written in
/// a folder with local-only mode on from Jev as well.
async function gatewayHeaders($: EngineInterface): Promise<Record<string, string>> {
  const env = typeof process !== 'undefined' ? process.env : undefined
  const candidates = [
    await $.env.get('KAEL_GATEWAY_TOKEN'),
    await $.env.get('JEV_GATEWAY_TOKEN'),
    env?.KAEL_GATEWAY_TOKEN,
    env?.JEV_GATEWAY_TOKEN,
  ]
  const token = candidates.map(v => v?.trim()).find(v => Boolean(v))
  const folder = await $.env.get('KAEL_FOLDER')
  return {
    'content-type': 'application/json',
    ...(token ? { 'X-Kael-Gateway-Token': token } : {}),
    ...(folder ? { 'x-kael-folder': folder } : {}),
  }
}

/// Whether the gateway says to orchestrate this prompt. False on any error or timeout.
async function shouldOrchestrate($: EngineInterface, prompt: string): Promise<boolean> {
  const check = (async () => {
    // The last answer rides along: a short prompt can only be judged against what it answers.
    const context = await $.session.messages({ as: 'api' }).then(recentContext, () => '')
    const res = await $.http.fetch(`${await gatewayUrl($)}/kael/orchestrate`, {
      method: 'POST',
      headers: await gatewayHeaders($),
      body: JSON.stringify({ prompt, context, session: await $.session.id() }),
    })
    if (!res.ok) return false
    const body = JSON.parse(res.text) as { trigger?: unknown }
    return body.trigger === true
  })()
  const timeout = $.clock.sleep(CHECK_TIMEOUT_MS).then(() => false)
  try {
    return await Promise.race([check, timeout])
  } catch {
    return false
  }
}

/// The model Jev picks for a worker's task, as an alias (`haiku`, `sonnet` or, under a Fable planner, `opus`), or
/// undefined to leave the planner's choice (any error, timeout, or Jev unavailable).
async function workerModel($: EngineInterface, prompt: string, toolUseId: string): Promise<string | undefined> {
  const ask = (async () => {
    const res = await $.http.fetch(`${await gatewayUrl($)}/kael/worker`, {
      method: 'POST',
      headers: await gatewayHeaders($),
      body: JSON.stringify({ prompt, session: await $.session.id(), tool_use_id: toolUseId }),
    })
    if (!res.ok) return undefined
    const model = (JSON.parse(res.text) as { model?: unknown }).model
    // Never Fable. The gateway sends opus only when Fable is the planner.
    return model === 'haiku' || model === 'sonnet' || model === 'opus' ? model : undefined
  })()
  const timeout = $.clock.sleep(CHECK_TIMEOUT_MS).then(() => undefined)
  try {
    return await Promise.race([ask, timeout])
  } catch {
    return undefined
  }
}

/// Tell the gateway a Stop ended this session's turn, and who sent it, for its turn log.
/// Fire and forget: a gateway that is down or slow changes nothing.
async function reportStop($: EngineInterface, source: string | undefined): Promise<void> {
  const send = (async () => {
    await $.http.fetch(`${await gatewayUrl($)}/kael/stop`, {
      method: 'POST',
      headers: await gatewayHeaders($),
      body: JSON.stringify({ session: await $.session.id(), source: source ?? 'user' }),
    })
  })()
  await Promise.race([send.catch(() => undefined), $.clock.sleep(CHECK_TIMEOUT_MS)])
}

export const register: Register = on => {
  on('session.start', async ($, e, next) => {
    await $.command.register({
      name: 'orchestrate',
      description: 'Orchestrate mode for the Kael model: toggle, or set on/off, for this session',
      argumentHint: '[on|off]',
      immediate: true,
    })
    const started = await next(e)
    // KAEL_ORCH_DEFAULT=on (or the older JEV_ORCH_DEFAULT) starts the session with orchestrate mode on (headless runs and
    // benchmarks can't type /orchestrate on). Anything else leaves the default, off.
    const orchDefault = (await $.env.get('KAEL_ORCH_DEFAULT')) || (await $.env.get('JEV_ORCH_DEFAULT'))
    if (orchDefault === 'on') await update($, enabled, () => true)
    await showStatus($)
    return started
  })

  on('command.run', { command: 'orchestrate' }, async ($, e) => {
    const mode = parseArgs(e.args)
    if (mode === 'usage') {
      const now = (await read($, enabled)) ? 'on' : 'off'
      return { text: `Usage: /orchestrate (toggle), /orchestrate on, /orchestrate off. Currently ${now}.` }
    }
    const next = await update($, enabled, was => (mode === 'toggle' ? !was : mode === 'on'))
    await showStatus($)
    const note = (await isKael($)) ? '' : ' (it only applies while the model is Kael)'
    return { text: `Orchestrate mode ${next ? 'on' : 'off'} for this session${note}.` }
  })

  on('prompt.submit', async ($, e, next) => {
    // Slash commands, prompts the user didn't type (including task notifications and
    // subagent hand-backs, which arrive unflagged), and prompts delivered into a
    // running turn are left alone.
    if (e.command || e.isMeta || e.turnId || isHarnessPrompt(e.text) || !(await isKael($))) {
      return next(e)
    }
    // "swarm" in a prompt is an explicit ask: it orchestrates that turn, wide, with no gate check
    // and even while /orchestrate is off.
    const swarm = wantsSwarm(e.text)
    if (!swarm && !(await read($, enabled))) {
      return next(e)
    }
    if (!swarm && !(await shouldOrchestrate($, e.text))) {
      return next(e)
    }
    await update($, active, () => true)
    await update($, workers, () => NO_WORKERS)
    await showStatus($)
    return next({ ...e, context: [...(e.context ?? []), swarm ? SWARM_BRIEF : BRIEF] })
  }).catch(($, e, next) => next(e))

  // A worker the planner starts while orchestrating: Jev picks its model from its task
  // (the planner's own choice stands if Jev can't be reached), and it counts as running.
  on('agent.spawn', async ($, e, next) => {
    const orchestrating = await read($, active)
    const model = orchestrating ? await workerModel($, e.prompt, e.tool_use_id) : undefined
    const started = await next(model ? { ...e, model } : e)
    try {
      const id = started && 'agentId' in started ? started.agentId : undefined
      if (id && (await read($, active))) {
        await update($, workers, w => ({ ...w, running: [...w.running, id] }))
        await showStatus($)
      }
    } catch {
      // Bookkeeping only: never fail a spawn over the status line.
    }
    return started
  })

  // A Stop ends the orchestrated turn at once: the status line stops saying "planning", and
  // the gateway's turn log records who stopped it (a person, another session, an app).
  // Noted before the first await, as Claude Code asks of a session.stop hook.
  on('session.stop', async ($, e, next) => {
    const result = next(e)
    if (e.isTurnRunning) {
      try {
        if (await read($, active)) {
          await update($, active, () => false)
          if ((await read($, workers)).running.length === 0) await update($, workers, () => NO_WORKERS)
          await showStatus($)
        }
        if (await isKael($)) await reportStop($, e.source)
      } catch {
        // Bookkeeping only: never get in the way of a Stop.
      }
    }
    return result
  })

  // A worker's turn carries its agentId; the main loop's carries none. Only the main
  // turn ending ends the orchestrated turn, so a worker finishing first can't clear it.
  on('turn.complete', async ($, e, next) => {
    try {
      if (e.agentId) {
        if ((await read($, workers)).running.includes(e.agentId)) {
          await update($, workers, w => ({ running: w.running.filter(x => x !== e.agentId), done: w.done + 1 }))
          if (!(await read($, active)) && (await read($, workers)).running.length === 0) {
            await update($, workers, () => NO_WORKERS)
          }
          await showStatus($)
        }
      } else if (await read($, active)) {
        await update($, active, () => false)
        // Background workers can outlive the turn: keep showing them until they finish.
        if ((await read($, workers)).running.length === 0) await update($, workers, () => NO_WORKERS)
        await showStatus($)
      }
    } catch {
      // Status only.
    }
    return next(e)
  })
}
