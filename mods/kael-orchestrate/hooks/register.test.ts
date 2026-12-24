import { expect, test } from 'claude-code/testing'
import type { On } from 'claude-code'

import { isHarnessPrompt, recentContext } from './harness'
import { BRIEF, SWARM_BRIEF, parseArgs, statusText, wantsSwarm } from './register'

type Setup = {
  model?: string
  trigger?: boolean
  gatewayDown?: boolean
  /// The gateway never answers; the check's timer fires instead.
  gatewayHangs?: boolean
  /// Collects every status line the mod sets.
  statuses?: unknown[]
  /// The conversation `$.session.messages` returns (default: empty).
  messages?: { role: string; content: { type: string; text?: string }[] }[]
  /// The value of JEV_ORCH_DEFAULT in the environment.
  envDefault?: string
  /// The value of KAEL_ORCH_DEFAULT in the environment.
  kaelDefault?: string
  /// Gateway token values returned by `$.env.get`.
  kaelToken?: string
  jevToken?: string
  /// What the gateway's /kael/worker answers (default: no opinion).
  workerModel?: string | null
  workerRequests?: string[]
}

/// Stand in for the engine and the gateway; returns the requests the mod sent.
function engine(on: On, s: Setup = {}) {
  const sent: { url: string; body: string; headers?: Record<string, string> }[] = []
  on('command.register', () => ({ value: { command: 'orchestrate' } }))
  on('session.start', (_, e) => ({ cwd: e.cwd }))
  on('session.model', () => ({ value: s.model ?? 'kael[1m]' }))
  on('session.id', () => ({ value: 'sess-1' }))
  on('session.messages', () => ({ value: s.messages ?? [] }) as never)
  on('env.get', (_, e) => ({
    value:
      e.name === 'JEV_ORCH_DEFAULT'
        ? s.envDefault
        : e.name === 'KAEL_ORCH_DEFAULT'
          ? s.kaelDefault
          : e.name === 'KAEL_GATEWAY_TOKEN'
            ? s.kaelToken
            : e.name === 'JEV_GATEWAY_TOKEN'
              ? s.jevToken
              : 'http://127.0.0.1:18780',
  }))
  on('ui.status', (_, e) => (s.statuses?.push(e), { value: undefined }))
  // The check's timeout: never fires unless the gateway hangs.
  on('clock.sleep', () => (s.gatewayHangs ? { value: undefined } : new Promise<never>(() => {})))
  on('http.fetch', (_, e) => {
    if (s.gatewayDown) throw new Error('connection refused')
    if (s.gatewayHangs) return new Promise<never>(() => {})
    const headers = e.init?.headers as Record<string, string> | undefined
    if (e.url.endsWith('/kael/worker')) {
      s.workerRequests?.push(String(e.init?.body ?? ''))
      sent.push({ url: e.url, body: String(e.init?.body ?? ''), headers })
      return { value: { status: 200, ok: true, headers: {}, text: JSON.stringify({ model: s.workerModel ?? null }) } }
    }
    sent.push({ url: e.url, body: String(e.init?.body ?? ''), headers })
    return { value: { status: 200, ok: true, headers: {}, text: JSON.stringify({ trigger: s.trigger ?? false }) } }
  })
  on('prompt.submit', (_, e) => ({ text: e.text, context: e.context }))
  return sent
}

/// A prompt as the person types it at an idle session.
const typed = (text: string) => ({ text, wait: false, origin: { kind: 'user' } }) as never

/// Starts a session and turns orchestrate mode on (it starts off).
async function start($: Parameters<Parameters<typeof test>[1]>[0]) {
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  await $.command.run({ command: 'orchestrate', args: 'on', origin: { kind: 'user' }, presentation: 'text' } as never)
}

const BIG = 'add audit logging across the API, the web app and the tests'

test('a multi-part prompt gets the brief', async ($, on) => {
  const sent = engine(on, { trigger: true })
  await start($)
  const r = await $.prompt.submit(typed(BIG))

  expect(r.context).toContain(BRIEF)
  expect(sent.length).toBe(1)
  expect(sent[0]?.url).toBe('http://127.0.0.1:18780/kael/orchestrate')
  expect(JSON.parse(sent[0]?.body ?? '{}')).toEqual({ prompt: BIG, context: '', session: 'sess-1' })
})

test('the last answer is sent with the prompt as context', async ($, on) => {
  const sent = engine(on, {
    trigger: true,
    messages: [
      { role: 'user', content: [{ type: 'text', text: 'what is left?' }] },
      { role: 'assistant', content: [{ type: 'text', text: 'Three things: 1) the API 2) the UI 3) the tests' }] },
    ],
  })
  await start($)
  await $.prompt.submit(typed('do 1 and 2'))
  expect(JSON.parse(sent[0]?.body ?? '{}').context).toBe('assistant: Three things: 1) the API 2) the UI 3) the tests')
})

test('recent context: last answer only, reminders stripped, clipped, empty when none', () => {
  const a = (text: string) => ({ role: 'assistant', content: [{ type: 'text', text }] })
  const u = (text: string) => ({ role: 'user', content: [{ type: 'text', text }] })
  expect(recentContext([])).toBe('')
  expect(recentContext([u('hi')])).toBe('')
  expect(recentContext([a('old'), u('q'), a('new answer')])).toBe('assistant: new answer')
  expect(recentContext([a('x <system-reminder>secret note</system-reminder> y')])).toBe('assistant: x  y')
  expect(recentContext([{ role: 'assistant', content: [{ type: 'tool_use' }, { type: 'text', text: 'ok' }] }])).toBe('assistant: ok')
  expect(recentContext([a('z'.repeat(1000))]).length).toBe('assistant: '.length + 600)
})

test('a prompt the gateway does not flag passes unchanged', async ($, on) => {
  engine(on, { trigger: false })
  await start($)
  const r = await $.prompt.submit(typed('what does this flag do?'))

  expect(r.context ?? []).not.toContain(BRIEF)
})

test('other models are never orchestrated or checked', async ($, on) => {
  const sent = engine(on, { trigger: true, model: 'claude-sonnet-5-5' })
  await start($)
  const r = await $.prompt.submit(typed(BIG))

  expect(r.context ?? []).not.toContain(BRIEF)
  expect(sent.length).toBe(0)
})

test('task notifications and hand-backs are never checked', async ($, on) => {
  const sent = engine(on, { trigger: true })
  await start($)
  const note = '<task-notification>\n<task-id>a1</task-id>\nadd audit logging across the API, the web app and the tests\n</task-notification>'
  const r = await $.prompt.submit(typed(note))

  expect(r.context ?? []).not.toContain(BRIEF)
  expect(sent.length).toBe(0)
})

test('harness prompts are recognised, typed ones are not', () => {
  expect(isHarnessPrompt('<task-notification>\n<task-id>a1</task-id>')).toBe(true)
  expect(isHarnessPrompt('  Another Claude session sent a message:\n<agent-message from="a">')).toBe(true)
  expect(isHarnessPrompt('Permission granted for this exact command only, as one whole string: "git status"')).toBe(true)
  expect(isHarnessPrompt('add audit logging across the API')).toBe(false)
  expect(isHarnessPrompt('why does the task-notification hook fire twice?')).toBe(false)
})

test('a gateway that is down lets the prompt through', async ($, on) => {
  engine(on, { gatewayDown: true })
  await start($)
  const r = await $.prompt.submit(typed(BIG))

  expect(r.text).toBe(BIG)
  expect(r.context ?? []).not.toContain(BRIEF)
})

test('a gateway that hangs times out and lets the prompt through', async ($, on) => {
  engine(on, { trigger: true, gatewayHangs: true })
  await start($)
  const r = await $.prompt.submit(typed(BIG))

  expect(r.text).toBe(BIG)
  expect(r.context ?? []).not.toContain(BRIEF)
})

test('it starts off: no check, no brief, until /orchestrate on', async ($, on) => {
  const sent = engine(on, { trigger: true })
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  const r = await $.prompt.submit(typed(BIG))

  expect(r.context ?? []).not.toContain(BRIEF)
  expect(sent.length).toBe(0)
})

test('JEV_ORCH_DEFAULT=on starts a session with orchestrate mode on', async ($, on) => {
  engine(on, { trigger: true, envDefault: 'on' })
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  expect((await $.prompt.submit(typed(BIG))).context).toContain(BRIEF)
})

test('KAEL_ORCH_DEFAULT=on starts it too, and wins over JEV_ORCH_DEFAULT', async ($, on) => {
  engine(on, { trigger: true, kaelDefault: 'on', envDefault: 'off' })
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  expect((await $.prompt.submit(typed(BIG))).context).toContain(BRIEF)
})

test('/orchestrate toggles, and on/off set', async ($, on) => {
  const sent = engine(on, { trigger: true })
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  const run = (args: string) =>
    $.command.run({ command: 'orchestrate', args, origin: { kind: 'user' }, presentation: 'text' } as never)

  expect((await run('')).text).toContain('on')
  expect((await run('')).text).toContain('off')
  expect((await $.prompt.submit(typed(BIG))).context ?? []).not.toContain(BRIEF)
  expect(sent.length).toBe(0)

  expect((await run('on')).text).toContain('on')
  expect((await run('off')).text).toContain('off')
  expect((await run('on')).text).toContain('on')
  expect((await $.prompt.submit(typed(BIG))).context).toContain(BRIEF)

  expect((await run('maybe')).text).toContain('Usage')
})

test('status line shows planning, running workers, then review', () => {
  expect(statusText(false, 0, 0)).toBeUndefined()
  expect(statusText(true, 0, 0)).toBe('orchestrating · planning')
  expect(statusText(true, 3, 0)).toBe('orchestrating · 3 workers running, 0 done')
  expect(statusText(true, 1, 2)).toBe('orchestrating · 1 worker running, 2 done')
  expect(statusText(true, 0, 3)).toBe('orchestrating · 3 done, reviewing')
  // The turn ended but a background worker is still going.
  expect(statusText(false, 1, 2)).toBe('orchestrating · 1 worker running, 2 done')
})

test('workers are counted, and a worker finishing does not end the orchestrated turn', async ($, on) => {
  const statuses: unknown[] = []
  engine(on, { trigger: true, statuses })
  let n = 0
  on('agent.spawn', () => ({ model: 'sonnet', agentId: `w${++n}` }))
  on('turn.complete', () => ({ text: '' }))
  await start($)
  await $.prompt.submit(typed(BIG))
  await $.agent.spawn({ prompt: 'step 1' } as never)
  await $.agent.spawn({ prompt: 'step 2' } as never)
  const seen = () => JSON.stringify(statuses)
  expect(seen()).toContain('2 workers running, 0 done')

  await $.turn.complete({ agentId: 'w1', answer: 'ok', durationMs: 1, isAborted: false, turnId: 't1', reason: 'answer' } as never)
  expect(seen()).toContain('1 worker running, 1 done')
  expect(JSON.stringify(statuses.at(-1))).not.toContain('orchestrate: on')

  await $.turn.complete({ agentId: 'w2', answer: 'ok', durationMs: 1, isAborted: false, turnId: 't2', reason: 'answer' } as never)
  expect(seen()).toContain('2 done, reviewing')

  await $.turn.complete({ answer: 'done', durationMs: 1, isAborted: false, turnId: 't0', reason: 'answer' } as never)
  expect(JSON.stringify(statuses.at(-1))).toContain('orchestrate: on')
})

test('Jev picks each worker\'s model while orchestrating, and only then', async ($, on) => {
  const asked: string[] = []
  engine(on, { trigger: true, workerModel: 'haiku', workerRequests: asked })
  const received: (string | undefined)[] = []
  on('agent.spawn', (_, e) => (received.push(e.model), { model: e.model ?? 'sonnet', agentId: `w${received.length}` }))
  on('turn.complete', () => ({ text: '' }))
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })

  // Orchestration off: the planner's choice is untouched and the gateway is not asked.
  await $.agent.spawn({ prompt: 'look around', model: 'sonnet' } as never)
  expect(received).toEqual(['sonnet'])
  expect(asked.length).toBe(0)

  await start($)
  await $.prompt.submit(typed(BIG))
  await $.agent.spawn({ prompt: 'harden the session cookie handling', model: 'sonnet' } as never)
  expect(received.at(-1)).toBe('haiku')
  expect(JSON.parse(asked[0] ?? '{}')).toEqual({ prompt: 'harden the session cookie handling', session: 'sess-1', tool_use_id: undefined })
})

test('the gateway may give a worker Opus (under a Fable planner), never Fable', async ($, on) => {
  const received: (string | undefined)[] = []
  engine(on, { trigger: true, workerModel: 'opus' })
  on('agent.spawn', (_, e) => (received.push(e.model), { model: e.model ?? 'sonnet', agentId: `w${received.length}` }))
  await start($)
  await $.prompt.submit(typed(BIG))
  await $.agent.spawn({ prompt: 'harden the session cookie handling', model: 'sonnet' } as never)
  expect(received).toEqual(['opus'])
})

test('an answer that is not haiku, sonnet or opus is ignored', async ($, on) => {
  const received: (string | undefined)[] = []
  engine(on, { trigger: true, workerModel: 'claude-fable-5-2' })
  on('agent.spawn', (_, e) => (received.push(e.model), { model: e.model ?? 'sonnet', agentId: 'w1' }))
  await start($)
  await $.prompt.submit(typed(BIG))
  await $.agent.spawn({ prompt: 'redesign the ledger', model: 'sonnet' } as never)
  expect(received).toEqual(['sonnet'])
})

test('with no answer from Jev the planner\'s model stands', async ($, on) => {
  const received: (string | undefined)[] = []
  engine(on, { trigger: true, workerModel: null })
  on('agent.spawn', (_, e) => (received.push(e.model), { model: e.model ?? 'sonnet', agentId: 'w1' }))
  await start($)
  await $.prompt.submit(typed(BIG))
  await $.agent.spawn({ prompt: 'rename the field', model: 'sonnet' } as never)
  expect(received).toEqual(['sonnet'])
})

test('"swarm" in a prompt gets the swarm brief with no gateway check, even with orchestrate off', async ($, on) => {
  const sent = engine(on, { trigger: false })
  await $.session.start({ cwd: '/', surface: 'terminal', isInteractive: true })
  const r = await $.prompt.submit(typed('swarm: rename the config field everywhere'))

  expect(r.context).toContain(SWARM_BRIEF)
  expect(r.context ?? []).not.toContain(BRIEF)
  expect(SWARM_BRIEF).toContain('mcp__kael__delegate')
  expect(SWARM_BRIEF).toContain('messaging: true')
  expect(sent.length).toBe(0)
})

test('swarm is never applied to other models or to harness prompts', async ($, on) => {
  engine(on, { model: 'claude-sonnet-5-5' })
  await start($)
  expect((await $.prompt.submit(typed('swarm this'))).context ?? []).not.toContain(SWARM_BRIEF)

  const note = '<task-notification>\n<task-id>a1</task-id>\nswarm\n</task-notification>'
  expect((await $.prompt.submit(typed(note))).context ?? []).not.toContain(SWARM_BRIEF)
})

test('wantsSwarm matches explicit swarm requests and ignores plain mentions and negations', () => {
  expect(wantsSwarm('swarm this')).toBe(true)
  expect(wantsSwarm('Please SWARM the migration')).toBe(true)
  expect(wantsSwarm('use a swarm to refactor the handlers')).toBe(true)
  expect(wantsSwarm('use swarm for this refactor')).toBe(true)
  expect(wantsSwarm('run a swarm on these files')).toBe(true)
  expect(wantsSwarm('do a swarm for this')).toBe(true)
  expect(wantsSwarm('enable swarm for this task')).toBe(true)
  expect(wantsSwarm('run this in swarm mode')).toBe(true)
  expect(wantsSwarm('spin up a swarm to update all callers')).toBe(true)
  expect(wantsSwarm('spawn a swarm for the modules')).toBe(true)
  expect(wantsSwarm('with swarm, update all modules')).toBe(true)
  expect(wantsSwarm('swarm our tests and docs')).toBe(true)
  expect(wantsSwarm('swarm: rename the config field everywhere')).toBe(true)
  expect(wantsSwarm("don't wait, use a swarm")).toBe(true)
  expect(wantsSwarm("don't forget to use a swarm")).toBe(true)
  expect(wantsSwarm("I didn't finish it, so use a swarm")).toBe(true)
  expect(wantsSwarm('how do I use a swarm?\nPlease use a swarm.')).toBe(true)

  expect(wantsSwarm('how do I use a swarm?')).toBe(false)
  expect(wantsSwarm('should we enable swarm mode?')).toBe(false)
  expect(wantsSwarm('they swarm the repo')).toBe(false)
  expect(wantsSwarm('when workers swarm the endpoint')).toBe(false)
  expect(wantsSwarm('fix the swarm view')).toBe(false)
  expect(wantsSwarm('add swarm.')).toBe(false)
  expect(wantsSwarm('swarm: disabled')).toBe(false)
  expect(wantsSwarm('swarm: off')).toBe(false)
  expect(wantsSwarm('swarm: false')).toBe(false)
  expect(wantsSwarm('swarm: no')).toBe(false)
  expect(wantsSwarm('swarm mode: off')).toBe(false)
  expect(wantsSwarm("don't use a swarm")).toBe(false)
  expect(wantsSwarm('do not run a swarm')).toBe(false)
  expect(wantsSwarm('never use a swarm')).toBe(false)
  expect(wantsSwarm('no swarm')).toBe(false)
  expect(wantsSwarm('port every handler, no swarm')).toBe(false)
  expect(wantsSwarm('can you do this without using a swarm')).toBe(false)
  expect(wantsSwarm('skip swarm mode')).toBe(false)
  expect(wantsSwarm('avoid using a swarm')).toBe(false)
  expect(wantsSwarm('instead of using a swarm, do it sequentially')).toBe(false)
  expect(wantsSwarm("don't swarm this")).toBe(false)
  expect(wantsSwarm('swarming')).toBe(false)
  expect(wantsSwarm('cargo swarm this')).toBe(false)
  expect(wantsSwarm('also swarm this')).toBe(false)
  expect(wantsSwarm('bullets swarm the target')).toBe(false)
  expect(wantsSwarm('turn off swarm mode')).toBe(false)
  expect(wantsSwarm('deploy to docker swarm')).toBe(false)
  expect(wantsSwarm('add audit logging')).toBe(false)
})

test('gateway requests include X-Kael-Gateway-Token from $.env.get and trim before fallback', async ($, on) => {
  const prevKael = process.env.KAEL_GATEWAY_TOKEN
  const prevJev = process.env.JEV_GATEWAY_TOKEN
  try {
    delete process.env.KAEL_GATEWAY_TOKEN
    delete process.env.JEV_GATEWAY_TOKEN
    const sent = engine(on, { trigger: true, workerModel: 'haiku', kaelToken: '   ', jevToken: '  jev-gw-tok  ' })
    on('agent.spawn', (_, e) => ({ model: e.model ?? 'sonnet', agentId: 'w1' }))
    on('session.stop', (_, e) => ({ isTurnRunning: e.isTurnRunning }))
    await start($)
    await $.prompt.submit(typed(BIG))
    await $.agent.spawn({ prompt: 'step 1' } as never)
    await $.session.stop({ isTurnRunning: true, source: 'session', via: 'client' })

    expect(sent.filter(r => r.url.includes('/kael/')).length).toBe(3)
    for (const req of sent) {
      expect(req.headers?.['X-Kael-Gateway-Token']).toBe('jev-gw-tok')
    }
  } finally {
    if (prevKael === undefined) delete process.env.KAEL_GATEWAY_TOKEN
    else process.env.KAEL_GATEWAY_TOKEN = prevKael
    if (prevJev === undefined) delete process.env.JEV_GATEWAY_TOKEN
    else process.env.JEV_GATEWAY_TOKEN = prevJev
  }
})

test('argument parsing', () => {
  expect(parseArgs('')).toBe('toggle')
  expect(parseArgs(' ON ')).toBe('on')
  expect(parseArgs('off')).toBe('off')
  expect(parseArgs('later')).toBe('usage')
})

test('a Stop ends the orchestrated turn and tells the gateway who sent it', async ($, on) => {
  const statuses: unknown[] = []
  const sent = engine(on, { trigger: true, statuses })
  on('session.stop', (_, e) => ({ isTurnRunning: e.isTurnRunning }))
  await start($)
  await $.prompt.submit(typed(BIG))
  expect(JSON.stringify(statuses.at(-1))).toContain('planning')

  await $.session.stop({ isTurnRunning: true, source: 'session', via: 'client' })
  expect(JSON.stringify(statuses.at(-1))).toContain('orchestrate: on')
  const stop = sent.find(r => r.url.endsWith('/kael/stop'))
  expect(JSON.parse(stop?.body ?? '{}')).toEqual({ session: 'sess-1', source: 'session' })
})

test('a Stop with no turn running sends nothing', async ($, on) => {
  const sent = engine(on, { trigger: true })
  on('session.stop', (_, e) => ({ isTurnRunning: e.isTurnRunning }))
  await start($)
  await $.session.stop({ isTurnRunning: false })
  expect(sent.some(r => r.url.endsWith('/kael/stop'))).toBe(false)
})
