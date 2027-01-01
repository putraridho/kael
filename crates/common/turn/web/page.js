// Watch-only page for `kael party --web`. Everything a task says is untrusted: it reaches
// the DOM through `textContent` only.
import { apply, cleanKeepTabs, createState } from "./party_view.js";

const TOKEN_KEY = "kael_party_token";
const BACKOFF_MS = [500, 1000, 2000];
const GROUPS = [["important", "Important"], ["suggested", "Suggested"], ["resolved", "Resolved"]];
const RESTARTED = "Kael restarted: run kael party --web";
const IDLE = "Kael stopped after 10 idle minutes";
const WAITING = "waiting for you";
const NO_BOARD = [];

const $ = (id) => document.getElementById(id);

let screen = "pairing";
let state = freshState(NO_BOARD);
let taskKey = null;
let openedRow = null;
let socket = null;
let retry = null;
let tries = 0;
let everOpened = false;
let stopped = false;
let framePending = false;
let renderedBoard = null;
let renderedQuestions = "";
const openSuggestions = new Set();

function freshState(board) {
  const next = createState();
  next.board = board;
  return next;
}

function element(tag, className, content) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (content !== undefined) node.textContent = content;
  return node;
}

function show(name) {
  screen = name;
  for (const id of ["pairing", "board", "task"]) $(id).hidden = id !== name;
  updateTitle();
}

function setLink(message) {
  for (const node of document.querySelectorAll(".link")) node.textContent = message;
}

function disconnect() {
  clearTimeout(retry);
  retry = null;
  const old = socket;
  socket = null;
  old?.close();
}

function stop(message, { forget = false, pair = false } = {}) {
  stopped = true;
  disconnect();
  setLink("");
  if (forget) sessionStorage.removeItem(TOKEN_KEY);
  if (state.board === NO_BOARD) $("groups").replaceChildren();
  $("banner-text").textContent = message;
  $("banner-pair").hidden = !pair;
  $("banner").hidden = false;
}

const VALID_TOKEN = /^[0-9a-f]{64}$/;

function connect() {
  if (stopped) return;
  const token = sessionStorage.getItem(TOKEN_KEY);
  if (!VALID_TOKEN.test(token ?? "")) {
    sessionStorage.removeItem(TOKEN_KEY);
    showPairing();
    return;
  }
  const query = [];
  if (screen === "task") query.push(`task=${encodeURIComponent(taskKey)}`);
  query.push(`after=${state.last}`);
  if (state.epoch) query.push(`epoch=${encodeURIComponent(state.epoch)}`);
  const wsProto = location.protocol === "https:" ? "wss:" : "ws:";
  const ws = new WebSocket(`${wsProto}//${location.host}/ws?${query.join("&")}`, ["kael", `kael.${token}`]);
  socket = ws;
  ws.addEventListener("open", () => {
    if (ws !== socket) return;
    everOpened = true;
    setLink("");
  });
  ws.addEventListener("message", (message) => {
    if (ws === socket) received(message.data);
  });
  ws.addEventListener("close", (closed) => {
    if (ws === socket) lost(closed.code);
  });
}

function received(line) {
  tries = 0;
  apply(state, line);
  if (state.bye !== null) {
    if (state.bye === "idle") stop(IDLE);
    // A superseded daemon keeps no watchers: its replacement has a new random port,
    // so only a fresh page load can pair again.
    else stop(RESTARTED, { forget: state.bye === "superseded", pair: state.bye !== "superseded" });
  }
  // Not left to the frame below: a background tab draws no frames but shows its title.
  updateTitle();
  scheduleRender();
}

function lost(code) {
  socket = null;
  // A browser hides the HTTP status: a refused token shows as a close before the open.
  if (code === 1008 || !everOpened) {
    stop(RESTARTED, { forget: true, pair: true });
  } else if (tries >= BACKOFF_MS.length) {
    stop(RESTARTED, { pair: true });
  } else {
    setLink("reconnecting…");
    retry = setTimeout(connect, BACKOFF_MS[tries]);
    tries += 1;
  }
}

function enter(name) {
  disconnect();
  state = freshState(state.board);
  tries = 0;
  renderedBoard = null;
  renderedQuestions = "";
  renderedChunks = null;
  renderedChunkCount = 0;
  show(name);
  setLink("");
  render();
  connect();
}

function showBoard() {
  taskKey = null;
  openedRow = null;
  if (stopped) {
    // The daemon is gone: keep the board as it was instead of reconnecting into an error.
    show("board");
    render();
    return;
  }
  enter("board");
}

function showTask(row) {
  if (stopped) return;
  taskKey = row.task;
  openedRow = row;
  $("output").textContent = "";
  enter("task");
}

function showPairing() {
  disconnect();
  stopped = false;
  everOpened = false;
  state = freshState(NO_BOARD);
  $("banner").hidden = true;
  $("pair-error").textContent = "";
  show("pairing");
  $("code").focus();
}

function taskRow() {
  return state.board.find((row) => row.task === taskKey) ?? openedRow;
}

function isChannel(row) {
  return row.task.startsWith("channel-");
}

function titleOf(row) {
  const base = cleanKeepTabs(row.title) || (row.task === "everything" ? "Everything" : row.task);
  if (isChannel(row)) return `# ${base}`;
  return row.task === "everything" ? `★ ${base}` : base;
}

function updateTitle() {
  let waiting = state.board.filter((row) => row.status === WAITING).length;
  if (waiting === 0 && screen === "task" && state.openQuestions.length > 0) waiting = 1;
  const prefix = waiting > 0 ? `(${waiting} waiting) ` : "";
  const name = screen === "task" ? `${titleOf(taskRow())} · Kael Party` : "Kael Party";
  document.title = prefix + name;
}

function scheduleRender() {
  if (framePending) return;
  framePending = true;
  requestAnimationFrame(() => {
    framePending = false;
    render();
  });
}

function render() {
  if (screen === "board") renderBoard();
  else if (screen === "task") renderTask();
}

function statusBadge(status) {
  const badge = element("span", "status", `[${cleanKeepTabs(status)}]`);
  badge.dataset.status = status;
  return badge;
}

function boardRow(row) {
  const button = element("button", "row");
  button.type = "button";
  button.dataset.key = row.task;
  const sub = row.summary ? `${cleanKeepTabs(row.summary)} · ${cleanKeepTabs(row.dir)}` : cleanKeepTabs(row.dir);
  button.append(
    element("span", "title", titleOf(row)),
    statusBadge(row.status),
    element("span", "dir muted", sub),
  );
  button.addEventListener("click", () => showTask(row));
  return button;
}

function suggestionRow(row) {
  const details = element("details", "row suggestion");
  details.open = openSuggestions.has(row.task);
  details.addEventListener("toggle", () => {
    if (details.open) openSuggestions.add(row.task);
    else openSuggestions.delete(row.task);
  });
  const summary = element("summary");
  summary.dataset.key = row.task;
  summary.append(element("span", "title", titleOf(row)), statusBadge(row.status));
  details.append(
    summary,
    element("p", "dir muted", `in ${cleanKeepTabs(row.dir)}`),
    element("pre", "", cleanKeepTabs(row.prompt ?? "")),
    element("p", "muted", "accept or dismiss it in a terminal: run kael party"),
  );
  return details;
}

function renderBoard() {
  if (state.board === renderedBoard) return;
  renderedBoard = state.board;
  const groups = $("groups");
  const focused = document.activeElement?.dataset.key;
  const known = new Set(GROUPS.map(([group]) => group));
  const urgency = (status) => ({ "waiting for you": 0, failed: 1, "ready for review": 2, stopped: 3 }[status] ?? 4);
  const sections = GROUPS.map(([group, label]) => {
    const rows = state.board.filter((row) => row.group === group);
    if (group === "important") {
      const place = (row) => (row.task === "everything" ? 0 : isChannel(row) ? 1 : 2);
      rows.sort((a, b) => (place(a) - place(b)) || (urgency(a.status) - urgency(b.status)));
    }
    return [label, rows];
  });
  sections.push(["Other", state.board.filter((row) => !known.has(row.group))]);

  const nodes = [];
  for (const [label, rows] of sections) {
    if (rows.length === 0) continue;
    const section = element("section");
    section.append(element("h2", "", label));
    for (const row of rows) section.append(row.group === "suggested" ? suggestionRow(row) : boardRow(row));
    nodes.push(section);
  }
  if (nodes.length === 0) {
    const message = state.board === NO_BOARD ? "Connecting…" : "No tasks yet. Start one in a terminal.";
    nodes.push(element("p", "muted", message));
  }
  groups.replaceChildren(...nodes);
  if (focused !== undefined) {
    [...groups.querySelectorAll("[data-key]")].find((node) => node.dataset.key === focused)
      ?.focus({ preventScroll: true });
  }
}

function renderTask() {
  const row = taskRow();
  $("task-title").textContent = titleOf(row);
  $("task-dir").textContent = cleanKeepTabs(row.dir);
  $("task-status").textContent = `[${cleanKeepTabs(row.status)}]`;
  $("task-status").dataset.status = row.status;
  // Measured before the questions appear: showing them shrinks the output box, which is
  // exactly when a reader pinned to the bottom needs to be carried down.
  const output = $("output");
  const follow = output.scrollHeight - output.scrollTop - output.clientHeight < 40;
  renderQuestions();
  renderOutput();
  if (follow) output.scrollTop = output.scrollHeight;
}

// Rebuilt only on a change, so streaming output does not drop a selection in the box.
function renderQuestions() {
  const questions = state.openQuestions;
  const signature = JSON.stringify(questions);
  if (signature === renderedQuestions) return;
  renderedQuestions = signature;
  $("questions").hidden = questions.length === 0;
  $("answer-hint").textContent = `answer in a terminal: run kael party, then /open ${cleanKeepTabs(taskKey)}`;
  $("question-list").replaceChildren(...questions.map((question) => {
    const box = element("div");
    const choices = element("ol");
    choices.append(...question.choices.map((choice) => element("li", "", cleanKeepTabs(choice))));
    box.append(
      element("p", "", `[${cleanKeepTabs(question.id)}] ${question.ask}: ${question.summary}`),
      choices,
    );
    return box;
  }));
}

let renderedChunks = null;
let renderedChunkCount = 0;

function renderOutput() {
  const output = $("output");
  if (screen === "task" && state.hasJoined && state.currentTask === null && state.chunks.length === 0) {
    if (output.textContent !== "Task not found.") {
      output.textContent = "Task not found.";
    }
    renderedChunks = null;
    renderedChunkCount = 0;
    return;
  }
  if (renderedChunks !== state.chunks || state.chunks.length < renderedChunkCount) {
    output.textContent = "";
    renderedChunks = state.chunks;
    renderedChunkCount = 0;
  }
  if (state.chunks.length === renderedChunkCount) return;
  const added = state.chunks.slice(renderedChunkCount).join("");
  renderedChunkCount = state.chunks.length;
  if (added !== "") output.append(document.createTextNode(added));
}

async function pair(submitted) {
  submitted.preventDefault();
  const code = $("code").value.replace(/\s+/g, "").toUpperCase();
  if (!code) return;
  const error = $("pair-error");
  error.textContent = "";
  $("connect").disabled = true;
  try {
    // The default `cors` mode matters: the server needs the real `Origin` header.
    const response = await fetch("/session", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ code }),
    });
    if (response.status === 200) {
      const { token } = await response.json();
      sessionStorage.setItem(TOKEN_KEY, token);
      $("code").value = "";
      showBoard();
    } else if (response.status === 401) {
      error.textContent = "That code is wrong or expired. Run kael party --web for a new one.";
    } else {
      error.textContent = `Pairing failed (HTTP ${response.status}).`;
    }
  } catch {
    error.textContent = "Cannot reach Kael. Run kael party --web again.";
  } finally {
    $("connect").disabled = false;
  }
}

$("pair-form").addEventListener("submit", pair);
$("back").addEventListener("click", showBoard);
$("banner-pair").addEventListener("click", showPairing);
window.addEventListener("pagehide", disconnect);
window.addEventListener("pageshow", (shown) => {
  if (shown.persisted && screen !== "pairing") connect();
});

if (sessionStorage.getItem(TOKEN_KEY)) showBoard();
else showPairing();
