// The watch-only view of a party task: wire lines in, the text a terminal would show out.
// It mirrors `Drawer` in crates/common/tui/src/app/party.rs with colour off, so a change
// there needs the same change here (tests/golden/party_view holds both to it).

const VERSION = 1;
const SUB_AGENT_STATES = ["spawned", "running", "done", "stopped"];
const TODO_STATES = ["open", "doing", "done"];
// Rust's White_Space set, which `trim` uses; JavaScript's own `trim` differs from it.
const WHITE_SPACE = /[\t\n\v\f\r \u0085\u00a0\u1680\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]/;

export function createState() {
  return {
    last: 0,
    epoch: "",
    currentTask: null,
    answer: null,
    midLine: false,
    lastNote: null,
    chunks: [],
    board: [],
    schedules: [],
    openQuestions: [],
    bye: null,
    hasJoined: false,
  };
}

export function text(state) {
  return state.chunks.join("");
}

export function apply(state, rawLine) {
  const line = parseLine(rawLine);
  if (line === null) return state;
  switch (line.type) {
    case "joined":
      joined(state, line);
      break;
    case "board":
      state.board = line.tasks;
      break;
    case "schedules":
      state.schedules = line.schedules;
      break;
    case "event":
      if (line.n > state.last) {
        state.last = line.n;
        draw(state, line.event);
      }
      break;
    case "refused":
      emit(state, `${close(state)}  (not done: ${line.why})\n`);
      break;
    case "bye":
      state.bye = line.why;
      break;
  }
  return state;
}

/** Text with every escape sequence and control character but newlines and tabs taken out. */
export function cleanKeepTabs(value) {
  return value.split("\t").map(cleanPiece).join("\t");
}

function cleanPiece(value) {
  let out = "";
  let i = 0;
  while (i < value.length) {
    const code = value.charCodeAt(i);
    if (code === 0x1b) {
      i += escapeLength(value, i);
      continue;
    }
    const control = code < 0x20 || (code >= 0x7f && code <= 0x9f);
    if (!control || code === 0x0a) out += value[i];
    i += 1;
  }
  return out;
}

function escapeLength(value, start) {
  if (start + 1 >= value.length) return 1;
  const kind = value[start + 1];
  let i = start + 2;
  if (kind === "[") {
    for (; i < value.length; i += 1) {
      const code = value.charCodeAt(i);
      if (code >= 0x40 && code <= 0x7e) return i + 1 - start;
      if (code < 0x20 || code > 0x3f) return i - start;
    }
    return value.length - start;
  }
  if ("]PX^_".includes(kind)) {
    for (; i < value.length; i += 1) {
      if (value[i] === "\x07") return i + 1 - start;
      if (value[i] === "\x1b" && value[i + 1] === "\\") return i + 2 - start;
    }
    return value.length - start;
  }
  return value.codePointAt(start + 1) > 0xffff ? 3 : 2;
}

const isText = (value) => typeof value === "string";
const isCount = (value) => Number.isSafeInteger(value) && value >= 0;
const isBool = (value) => typeof value === "boolean";
const isObject = (value) => value !== null && typeof value === "object" && !Array.isArray(value);
const isTexts = (value) => Array.isArray(value) && value.every(isText);
const isId = (value) => isText(value) && trimEnd(value) !== "";

function trimEnd(value) {
  let end = value.length;
  while (end > 0 && WHITE_SPACE.test(value[end - 1])) end -= 1;
  return value.slice(0, end);
}

function firstLine(value) {
  const at = value.indexOf("\n");
  if (at < 0) return value;
  return value.slice(0, value[at - 1] === "\r" ? at - 1 : at);
}

// A line the Rust reader would skip is `null` here too.
function parseLine(rawLine) {
  let value;
  try {
    value = JSON.parse(rawLine);
  } catch {
    return null;
  }
  if (!isObject(value) || value.v !== VERSION) return null;
  switch (value.type) {
    case "joined": {
      const { task, dir, mode, first, last, terminals, epoch } = value;
      if (![task, dir, mode].every(isText) || ![first, last, terminals].every(isCount)) return null;
      return { type: "joined", task, last, epoch: isText(epoch) ? epoch : "" };
    }
    case "board": {
      if (!Array.isArray(value.tasks) || !value.tasks.every(isBoardTask)) return null;
      return { type: "board", tasks: value.tasks.map(boardTask) };
    }
    case "schedules": {
      if (!Array.isArray(value.schedules)) return null;
      return { type: "schedules", schedules: value.schedules };
    }
    case "event": {
      if (!isText(value.task) || !isCount(value.n) || !isCount(value.at_ms)) return null;
      const event = parseEvent(value);
      return event === null ? null : { type: "event", n: value.n, event };
    }
    case "refused":
      return isText(value.id) && isText(value.why) ? { type: "refused", why: value.why } : null;
    case "bye":
      return isText(value.why) ? { type: "bye", why: value.why } : null;
    default:
      return null;
  }
}

function isBoardTask(item) {
  return isObject(item)
    && [item.task, item.title, item.dir, item.status, item.group].every(isText)
    && isCount(item.updated_ms);
}

function boardTask({ task, title, dir, status, group, updated_ms, prompt, summary, question, todos, workers, grill }) {
  return {
    task,
    title,
    dir,
    status,
    group,
    updated_ms,
    prompt: isText(prompt) ? prompt : null,
    summary: isText(summary) ? summary : null,
    question: isObject(question) ? question : null,
    todos: Array.isArray(todos) ? todos : [],
    workers: Array.isArray(workers) ? workers : [],
    grill: isText(grill) ? grill : null,
  };
}

// The event with its required fields checked, or `null`.
function parseEvent(value) {
  const valid = () => {
    switch (value.kind) {
      case "user":
      case "thinking":
      case "tool":
      case "hint":
      case "note":
      case "steered":
      case "route":
      case "moved":
        return isText(value.text);
      case "turn_started":
        return isCount(value.turn);
      case "text_delta":
      case "text":
        return isCount(value.answer) && isText(value.text);
      case "edit":
        return isText(value.path) && isTexts(value.removed) && isTexts(value.added);
      case "tool_result":
        return isBool(value.ok) && isText(value.text);
      case "failover":
        return isText(value.text) && isBool(value.will_retry) && isBool(value.discarded);
      case "sub_agent":
        return isText(value.agent_id) && SUB_AGENT_STATES.includes(value.state);
      case "background_group":
        return isCount(value.pgid) && isText(value.command);
      case "todos":
        return Array.isArray(value.items)
          && value.items.every((item) => isObject(item) && isText(item.text) && TODO_STATES.includes(item.state));
      case "turn_ended":
        return isCount(value.turn) && isText(value.status) && isText(value.text);
      case "terminals":
        return isCount(value.count);
      case "status":
        return isText(value.status);
      case "mode":
        return isText(value.mode);
      case "question":
        return isId(value.id) && isText(value.ask) && isText(value.summary) && isTexts(value.choices);
      case "answered":
        return isId(value.id) && isText(value.choice) && isText(value.by);
      case "question_withdrawn":
        return isId(value.id);
      default:
        return false;
    }
  };
  return valid() ? value : null;
}

function joined(state, line) {
  const task = line.task === "" ? null : line.task;
  const taskChanged = state.currentTask !== task;
  const restarted = line.epoch !== "" && state.epoch !== "" && line.epoch !== state.epoch;
  if (line.epoch !== "") state.epoch = line.epoch;
  state.hasJoined = true;
  if (!taskChanged && !restarted && line.last >= state.last) return;
  state.answer = null;
  state.midLine = false;
  state.lastNote = null;
  state.openQuestions = [];
  state.chunks = [];
  state.currentTask = task;
  // From zero, so the replay 1..=line.last that follows a fresh `joined` is never dropped.
  state.last = 0;
}

function emit(state, shown) {
  if (shown !== "") state.chunks.push(shown);
}

function close(state) {
  const open = state.midLine;
  state.midLine = false;
  return open ? "\n" : "";
}

function answerText(state, value) {
  if (value !== "") state.midLine = !value.endsWith("\n");
  return value;
}

function draw(state, event) {
  switch (event.kind) {
    case "text_delta":
      drawDelta(state, event.answer, cleanKeepTabs(event.text));
      return;
    case "text":
      drawText(state, event.answer, cleanKeepTabs(event.text));
      return;
    case "turn_started":
    case "terminals":
    case "todos":
      return;
    case "tool_result":
      if (event.ok) return;
      break;
    case "question":
      // The page shows the question itself; only the line it would have ended is kept.
      addQuestion(state, event);
      emit(state, close(state));
      return;
    case "turn_ended":
      if (cleanKeepTabs(event.status) === "answered") {
        emit(state, close(state));
        return;
      }
      break;
  }
  const shown = eventLine(state, event);
  if (event.kind === "hint" || event.kind === "note") {
    state.lastNote = firstLine(cleanKeepTabs(event.text));
  }
  emit(state, `${close(state)}${shown}\n`);
}

function drawDelta(state, id, value) {
  if (state.answer !== null && state.answer.id === id) {
    state.answer.drawn += value;
    emit(state, answerText(state, value));
    return;
  }
  const closed = close(state);
  state.answer = { id, drawn: value };
  emit(state, closed + answerText(state, value));
}

function drawText(state, id, value) {
  const drawn = state.answer !== null && state.answer.id === id ? state.answer.drawn : null;
  state.answer = null;
  if (drawn !== null && trimEnd(value) === trimEnd(drawn)) {
    emit(state, close(state));
    return;
  }
  if (drawn !== null && value.startsWith(drawn)) {
    const rest = answerText(state, value.slice(drawn.length));
    emit(state, rest + close(state));
    return;
  }
  const closed = close(state);
  const before = drawn !== null && closed === "" ? "\n" : closed;
  emit(state, `${before}${value}${value.endsWith("\n") ? "" : "\n"}`);
}

function addQuestion(state, event) {
  state.openQuestions = state.openQuestions.filter((q) => q.id !== event.id);
  state.openQuestions.push({
    id: event.id,
    ask: cleanKeepTabs(event.ask),
    summary: cleanKeepTabs(event.summary),
    choices: event.choices.slice(),
  });
}

function dropQuestion(state, id) {
  state.openQuestions = state.openQuestions.filter((q) => q.id !== id);
}

function eventLine(state, event) {
  const c = cleanKeepTabs;
  switch (event.kind) {
    case "user":
      return `› ${c(event.text)}`;
    case "status":
      return `  status: ${c(event.status)}`;
    case "mode":
      return `  now in ${c(event.mode)} mode`;
    case "answered": {
      dropQuestion(state, event.id);
      const id = c(event.id);
      return `  answered [${id}]: ${c(event.choice)} (${c(event.by)})`;
    }
    case "question_withdrawn": {
      dropQuestion(state, event.id);
      const id = c(event.id);
      return `  question withdrawn [${id}]`;
    }
    case "route":
    case "hint":
    case "note":
      return `  ${c(event.text)}`;
    case "thinking":
      return `  thinking: ${firstLine(c(event.text))}`;
    case "tool":
      return `  · ${c(event.text)}`;
    case "edit":
      return `  · edit ${c(event.path)} (-${event.removed.length} +${event.added.length})`;
    case "tool_result":
      return `  ✗ ${firstLine(c(event.text))}`;
    case "failover":
      return isCount(event.answer)
        ? `  ${c(event.text)} (the text above was taken back)`
        : `  ${c(event.text)}`;
    case "moved":
      return `  → ${c(event.text)}`;
    case "sub_agent": {
      const name = isText(event.nickname) ? event.nickname : event.agent_id;
      return `  · agent ${c(name)} ${c(event.state)}`;
    }
    case "background_group":
      return `  · left running: ${c(event.command)}`;
    case "steered":
      return `  (added to the turn: ${c(event.text)})`;
    case "turn_ended": {
      const status = c(event.status).replaceAll("_", " ");
      const why = firstLine(c(event.text));
      const note = state.lastNote;
      state.lastNote = null;
      return note === why ? `  turn ${status}` : `  turn ${status}: ${why}`;
    }
    default:
      return "";
  }
}
