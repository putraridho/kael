import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { describe, test } from "node:test";
import { fileURLToPath } from "node:url";

import { apply, cleanKeepTabs, createState, text } from "./party_view.js";

const GOLDEN = resolve(dirname(fileURLToPath(import.meta.url)), "../../../../tests/golden/party_view");

const line = (fields) => JSON.stringify({ v: 1, ...fields });
const joined = (task, { last = 0, epoch = "aa" } = {}) =>
  line({ type: "joined", task, dir: "/repo", mode: "auto", first: 0, last, terminals: 1, epoch });

function feed(events, state = createState()) {
  let n = state.last;
  for (const event of events) {
    n += 1;
    apply(state, line({ type: "event", task: "t", n, at_ms: 0, ...event }));
  }
  return state;
}

const shown = (...events) => text(feed(events));
const note = (value) => ({ kind: "note", text: value });
const delta = (answer, value) => ({ kind: "text_delta", answer, text: value });
const whole = (answer, value) => ({ kind: "text", answer, text: value });
const ended = (status, value) => ({ kind: "turn_ended", turn: 1, status, text: value });
const question = (id, choices = ["allow", "deny"]) =>
  ({ kind: "question", id, ask: "Bash", summary: "rm -rf x", choices });

test("lines the Rust reader skips change nothing", () => {
  const state = createState();
  const before = structuredClone(state);
  for (const raw of [
    "",
    "not json",
    "null",
    "[]",
    "7",
    JSON.stringify({ v: 2, type: "bye", why: "idle" }),
    line({ type: "nope" }),
    line({ type: "ack", id: "c1", n: 1 }),
    line({ type: "web_link", id: "w", url: "u", code: "c" }),
    line({ type: "event", task: "t", n: 1, at_ms: 0, kind: "nope", text: "x" }),
    line({ type: "event", task: "t", n: 1, at_ms: 0, kind: "note" }),
    line({ type: "event", task: "t", n: "1", at_ms: 0, kind: "note", text: "x" }),
    line({ type: "event", task: "t", n: 1, at_ms: 0, kind: "sub_agent", agent_id: "a", state: "asleep" }),
    line({ type: "event", task: "t", n: 1, at_ms: 0, kind: "question", id: " ", ask: "", summary: "", choices: [] }),
    line({ type: "board", tasks: [{ task: "t" }] }),
  ]) {
    assert.equal(apply(state, raw), state);
    assert.deepEqual(state, before, raw);
  }
});

test("each event kind is drawn as a terminal without colour draws it", () => {
  const cases = [
    [{ kind: "user", text: "hi" }, "› hi\n"],
    [{ kind: "turn_started", turn: 1 }, ""],
    [{ kind: "terminals", count: 2 }, ""],
    [{ kind: "todos", items: [{ text: "a", state: "open" }] }, ""],
    [{ kind: "tool_result", ok: true, text: "fine" }, ""],
    [{ kind: "tool_result", ok: false, text: "no\nmore" }, "  ✗ no\n"],
    [{ kind: "status", status: "working" }, "  status: working\n"],
    [{ kind: "answered", id: "q1", choice: "allow", by: "terminal" }, "  answered [q1]: allow (terminal)\n"],
    [{ kind: "question_withdrawn", id: "q1" }, "  question withdrawn [q1]\n"],
    [{ kind: "route", text: "task: explain" }, "  task: explain\n"],
    [{ kind: "thinking", text: "why\nbecause" }, "  thinking: why\n"],
    [{ kind: "tool", text: "Bash ls" }, "  · Bash ls\n"],
    [{ kind: "edit", path: "a.rs", removed: ["a"], added: ["b", "c"] }, "  · edit a.rs (-1 +2)\n"],
    [{ kind: "hint", text: "denied" }, "  denied\n"],
    [note("next"), "  next\n"],
    [{ kind: "failover", text: "out", will_retry: true, discarded: false }, "  out\n"],
    [{ kind: "failover", text: "out", will_retry: true, discarded: true, answer: 2 }, "  out (the text above was taken back)\n"],
    [{ kind: "moved", text: "mode changed" }, "  → mode changed\n"],
    [{ kind: "sub_agent", agent_id: "t7", state: "spawned" }, "  · agent t7 spawned\n"],
    [{ kind: "sub_agent", agent_id: "t7", nickname: "scout", state: "done" }, "  · agent scout done\n"],
    [{ kind: "background_group", pgid: 42, command: "npm run dev" }, "  · left running: npm run dev\n"],
    [{ kind: "steered", text: "also this" }, "  (added to the turn: also this)\n"],
    [ended("answered", "Done."), ""],
    [ended("no_route", "none left\ndetail"), "  turn no route: none left\n"],
  ];
  for (const [event, expected] of cases) assert.equal(shown(event), expected, event.kind);
});

test("escapes and control characters are removed, newlines and tabs kept", () => {
  assert.equal(cleanKeepTabs("a\x1b]52;c;AAAA\x07b\x1b]8;;http://x\x1b\\c\x1b[2Jd\re\x08f\u009bg\th\nz"), "abcdefg\th\nz");
  for (const value of ["a\x1bPq#0\x1b\\b", "a\x1bXsos\x1b\\b", "a\x1b^pm\x07b", "a\x1b_apc\x1b\\b", "a\x1b7b"]) {
    assert.equal(cleanKeepTabs(value), "ab", JSON.stringify(value));
  }
  assert.equal(cleanKeepTabs("a\x1bP"), "a");
  assert.equal(cleanKeepTabs("a\x1b"), "a");
  assert.equal(cleanKeepTabs("a\x1b😀b"), "ab");
  assert.equal(cleanKeepTabs("\x1b[\t31m"), "\t31m");
  assert.equal(cleanKeepTabs("\x1b[1é"), "é");
  assert.equal(shown({ kind: "tool", text: "\x1b[31mred\x1b[0m\x7f" }), "  · red\n");
});

test("pieces of an answer join, and its whole text is not drawn twice", () => {
  assert.equal(shown(delta(1, "Hel"), delta(1, "lo"), whole(1, "Hello")), "Hello\n");
  assert.equal(shown(delta(1, "Hello\n"), whole(1, "Hello  ")), "Hello\n");
  assert.equal(shown(delta(1, "Hel"), whole(1, "Hello")), "Hello\n");
  assert.equal(shown(delta(1, "Hel"), whole(1, "Other")), "Hel\nOther\n");
  assert.equal(shown(delta(1, "Hel\n"), whole(1, "Other")), "Hel\n\nOther\n");
  assert.equal(shown(delta(1, "a"), delta(2, "b")), "a\nb");
  assert.equal(shown(delta(1, "a"), whole(2, "b")), "a\nb\n");
  assert.equal(shown(delta(1, "a"), note("n"), delta(1, "b"), whole(1, "ab")), "a\n  n\nb\n");
});

test("a turn's end does not repeat the note just shown", () => {
  assert.equal(shown(note("boom\nmore"), ended("failed", "boom")), "  boom\nmore\n  turn failed\n");
  assert.equal(
    shown(note("boom"), ended("failed", "boom"), ended("failed", "boom")),
    "  boom\n  turn failed\n  turn failed: boom\n",
  );
});

test("an event already seen is ignored", () => {
  const state = feed([note("once")]);
  apply(state, line({ type: "event", task: "t", n: 1, at_ms: 0, ...note("twice") }));
  assert.equal(text(state), "  once\n");
  assert.equal(state.last, 1);
});

test("questions are tracked, not written into the output", () => {
  const state = feed([delta(1, "asking"), question("q1"), question("q2"), question("q1", ["yes"])]);
  assert.equal(text(state), "asking\n");
  assert.deepEqual(state.openQuestions.map((q) => [q.id, q.choices]), [["q2", ["allow", "deny"]], ["q1", ["yes"]]]);
  feed([{ kind: "answered", id: "q2", choice: "deny", by: "terminal" }], state);
  feed([{ kind: "question_withdrawn", id: "q1" }], state);
  assert.deepEqual(state.openQuestions, []);
});

test("a rejoin keeps the output; a new task or a restarted daemon starts over", () => {
  const state = createState();
  apply(state, joined("t"));
  assert.equal(text(state), "");
  feed([delta(1, "a"), question("q1")], state);
  apply(state, joined("t", { last: 2 }));
  assert.deepEqual([text(state), state.last, state.openQuestions.length], ["a\n", 2, 1]);

  apply(state, joined("t", { last: 1 }));
  assert.deepEqual([text(state), state.last, state.openQuestions.length], ["", 0, 0]);

  feed([note("x")], state);
  apply(state, joined("t", { last: 9, epoch: "bb" }));
  assert.deepEqual([text(state), state.last, state.epoch], ["", 0, "bb"]);

  feed([note("y")], state);
  apply(state, joined("u", { last: 9, epoch: "bb" }));
  assert.deepEqual([text(state), state.last, state.currentTask], ["", 0, "u"]);

  apply(state, joined("", { epoch: "bb" }));
  assert.equal(state.currentTask, null);
});

test("a joined that rewinds clears the screen and replays from the first event", () => {
  const state = createState();
  apply(state, joined("t"));
  feed([note("a"), note("b")], state);
  apply(state, joined("t", { last: 1 }));
  assert.deepEqual([text(state), state.last], ["", 0]);
  feed([note("c")], state);
  assert.equal(text(state), "  c\n");
  assert.equal(state.last, 1);
});

test("the board and a goodbye are recorded but not written into the output", () => {
  const state = createState();
  const task = { task: "t", title: "T", dir: "/repo", status: "working", group: "important", updated_ms: 1 };
  apply(state, line({ type: "board", tasks: [task] }));
  apply(state, line({ type: "bye", why: "idle" }));
  assert.deepEqual(state.board, [{ ...task, prompt: null, summary: null, question: null, todos: [], workers: [], grill: null }]);
  assert.equal(state.bye, "idle");
  assert.equal(text(state), "");
});

test("mode, schedules, and control-char question ids are handled without zombie state", () => {
  const state = createState();
  apply(state, line({ type: "schedules", schedules: [{ id: "s1", title: "Daily", dir: "/repo", every: "1d", prompt: "check" }] }));
  assert.equal(state.schedules.length, 1);
  apply(state, line({ type: "event", task: "t", n: 1, at_ms: 1, kind: "mode", mode: "auto" }));
  assert.equal(state.last, 1);
  assert.match(text(state), /now in auto mode/);
  apply(state, line({ type: "event", task: "t", n: 2, at_ms: 2, kind: "question", id: "q\x1b[31m1", ask: "Bash", summary: "run", choices: ["allow"] }));
  assert.equal(state.openQuestions.length, 1);
  apply(state, line({ type: "event", task: "t", n: 3, at_ms: 3, kind: "answered", id: "q\x1b[31m1", choice: "allow", by: "terminal" }));
  assert.equal(state.openQuestions.length, 0);
});

// Just enough of a browser to drive page.js: it has no HTML parser, so text set on a node
// can only ever stay text.
const TOKEN = "a".repeat(64);

function fakeBrowser() {
  class Node {
    constructor() {
      Object.assign(this, { children: [], dataset: {}, listeners: {}, hidden: false, value: "", own: "" });
      Object.assign(this, { scrollTop: 0, scrollHeight: 0, clientHeight: 0 });
    }
    set textContent(value) {
      this.own = String(value);
      this.children = [];
    }
    get textContent() {
      return this.own + this.children.map((child) => child.textContent).join("");
    }
    append(...nodes) {
      this.children.push(...nodes);
    }
    replaceChildren(...nodes) {
      this.own = "";
      this.children = nodes;
    }
    addEventListener(type, listener) {
      this.listeners[type] = listener;
    }
    querySelectorAll() {
      return [];
    }
    focus() {}
  }

  const ids = new Map();
  const browser = { store: new Map(), sockets: [], timers: [], frames: [], posted: null };
  browser.$ = (id) => ids.get(id) ?? ids.set(id, new Node()).get(id);
  browser.socket = () => browser.sockets.at(-1);
  browser.send = (fields) => browser.socket().listeners.message({ data: line(fields) });
  browser.paint = () => browser.frames.splice(0).forEach((frame) => frame());
  browser.submit = async (code) => {
    browser.$("code").value = code;
    await browser.$("pair-form").listeners.submit({ preventDefault() {} });
  };

  class Socket {
    constructor(url, protocols) {
      Object.assign(this, { url, protocols, listeners: {} });
      browser.sockets.push(this);
    }
    addEventListener(type, listener) {
      this.listeners[type] = listener;
    }
    close() {}
  }

  const globals = {
    document: {
      title: "",
      activeElement: null,
      getElementById: browser.$,
      createElement: () => new Node(),
      createTextNode: (value) => {
        const node = new Node();
        node.textContent = value;
        return node;
      },
      querySelectorAll: () => [],
    },
    window: { addEventListener() {} },
    location: { host: "127.0.0.1:9" },
    sessionStorage: {
      getItem: (key) => browser.store.get(key) ?? null,
      setItem: (key, value) => browser.store.set(key, value),
      removeItem: (key) => browser.store.delete(key),
    },
    WebSocket: Socket,
    requestAnimationFrame: (frame) => browser.frames.push(frame),
    setTimeout: (run, ms) => browser.timers.push({ run, ms }),
    clearTimeout: () => {},
    fetch: async (path, init) => {
      browser.posted = { path, init };
      return { status: 200, json: async () => ({ token: TOKEN }) };
    },
  };
  const real = new Map(Object.keys(globals).map((name) => [name, Object.getOwnPropertyDescriptor(globalThis, name)]));
  for (const [name, value] of Object.entries(globals)) {
    Object.defineProperty(globalThis, name, { value, configurable: true, writable: true });
  }
  browser.restore = () => {
    for (const [name, descriptor] of real) {
      if (descriptor) Object.defineProperty(globalThis, name, descriptor);
      else delete globalThis[name];
    }
  };
  return browser;
}

test("the page pairs, watches, reconnects and stops", async (context) => {
  const browser = fakeBrowser();
  context.after(browser.restore);
  const { $, send, submit, paint, store } = browser;
  await import("./page.js");
  const title = () => globalThis.document.title;
  const banner = () => $("banner-text").textContent;
  const socket = () => browser.socket();
  const drop = (code = 1006) => socket().listeners.close({ code });
  const open = () => socket().listeners.open();
  const pairAgain = async () => {
    $("banner-pair").listeners.click();
    await submit("ABCDEFGH");
  };

  assert.equal($("pairing").hidden, false);
  await submit(" abcd efgh ");
  assert.equal(browser.posted.init.body, JSON.stringify({ code: "ABCDEFGH" }));
  assert.equal(socket().url, "ws://127.0.0.1:9/ws?after=0");
  assert.deepEqual(socket().protocols, ["kael", `kael.${TOKEN}`]);

  open();
  send({ type: "joined", task: "", dir: "/r", mode: "auto", first: 0, last: 0, terminals: 0, epoch: "ab12" });
  const row = (task, group, status, prompt) =>
    ({ task, title: `T ${task}`, dir: "/r", status, group, updated_ms: 1, prompt });
  send({
    type: "board",
    tasks: [
      row("s 1", "suggested", "suggested", "<i>do it</i>"),
      row("a/b", "important", "waiting for you"),
      row("z", "odd", "working"),
    ],
  });
  paint();
  assert.equal(title(), "(1 waiting) Kael Party");
  const sections = $("groups").children;
  assert.deepEqual(sections.map((s) => s.children[0].textContent), ["Important", "Suggested", "Other"]);
  assert.match($("groups").textContent, /<i>do it<\/i>/);

  sections[0].children[1].listeners.click();
  assert.equal(socket().url, "ws://127.0.0.1:9/ws?task=a%2Fb&after=0");
  assert.equal(title(), "(1 waiting) T a/b · Kael Party");
  open();
  send({ type: "joined", task: "a/b", dir: "/r", mode: "auto", first: 1, last: 2, terminals: 1, epoch: "ab12" });
  send({ type: "event", task: "a/b", n: 1, at_ms: 0, kind: "user", text: "<b>hi</b>" });
  send({ type: "event", task: "a/b", n: 2, at_ms: 0, ...question("q1") });
  paint();
  assert.equal($("output").textContent, "› <b>hi</b>\n");
  assert.equal($("questions").hidden, false);
  assert.equal($("answer-hint").textContent, "answer in a terminal: run kael party, then /open a/b");
  assert.match($("question-list").textContent, /\[q1\] Bash: rm -rf xallowdeny/);

  for (const ms of [500, 1000, 2000]) {
    drop();
    assert.equal(browser.timers.at(-1).ms, ms);
    browser.timers.at(-1).run();
    assert.equal(socket().url, "ws://127.0.0.1:9/ws?task=a%2Fb&after=2&epoch=ab12");
  }
  const sockets = browser.sockets.length;
  drop();
  assert.equal(browser.sockets.length, sockets);
  assert.equal(banner(), "Kael restarted: run kael party --web");
  assert.equal(store.size, 1);

  await pairAgain();
  open();
  const timers = browser.timers.length;
  send({ type: "bye", why: "idle" });
  drop(1000);
  assert.equal(banner(), "Kael stopped after 10 idle minutes");
  assert.equal(browser.timers.length, timers);

  await pairAgain();
  open();
  send({ type: "bye", why: "superseded" });
  assert.deepEqual([banner(), store.size], ["Kael restarted: run kael party --web", 0]);
  assert.equal($("banner-pair").hidden, true, "a superseded daemon has a new port: nothing to pair with here");

  await pairAgain();
  drop();
  assert.equal(store.size, 0, "closed before it opened: the token was refused");

  await pairAgain();
  open();
  drop(1008);
  assert.equal(store.size, 0);
  assert.equal(browser.timers.length, timers);
});

// Each page test loads page.js afresh: the query string bypasses the module cache.
let pageCase = 0;
const loadPage = () => import(`./page.js?case=${(pageCase += 1)}`);

const boardRow = (task, group, status) =>
  ({ task, title: `T ${task}`, dir: "/r", status, group, updated_ms: 1, prompt: null });

// Pair, then feed the board socket a joined line and a board with the given tasks.
async function reachBoard(browser, tasks) {
  await browser.submit("ABCDEFGH");
  browser.socket().listeners.open();
  browser.send({ type: "joined", task: "", dir: "/r", mode: "auto", first: 0, last: 0, terminals: 0, epoch: "ab12" });
  browser.send({ type: "board", tasks });
  browser.paint();
}

test("a question keeps the output pinned to the bottom", async (context) => {
  const browser = fakeBrowser();
  context.after(browser.restore);
  await loadPage();
  const { $, send, paint } = browser;
  await reachBoard(browser, [boardRow("a/b", "important", "working")]);
  $("groups").children[0].children[1].listeners.click();
  browser.socket().listeners.open();
  send({ type: "joined", task: "a/b", dir: "/r", mode: "auto", first: 0, last: 0, terminals: 1, epoch: "ab12" });

  // A crude box: ten pixels of scroll per character, and the question panel eats half
  // of the viewport once it shows.
  const output = $("output");
  Object.defineProperties(output, {
    scrollHeight: { get: () => output.own.length * 10, configurable: true },
    clientHeight: { get: () => ($("questions").hidden ? 100 : 50), configurable: true },
  });

  send({ type: "event", task: "a/b", n: 1, at_ms: 0, kind: "user", text: "x".repeat(27) });
  paint();
  assert.equal(output.scrollTop, output.scrollHeight, "pinned while output streams");

  output.scrollTop = 0; // the reader scrolled up
  send({ type: "event", task: "a/b", n: 2, at_ms: 0, kind: "user", text: "more" });
  paint();
  assert.equal(output.scrollTop, 0, "a reader who scrolled up stays there");

  output.scrollTop = output.scrollHeight - 100; // back to the bottom
  send({ type: "event", task: "a/b", n: 3, at_ms: 0, ...question("q1") });
  paint();
  assert.equal($("questions").hidden, false);
  assert.ok(
    output.scrollHeight - output.scrollTop - output.clientHeight < 40,
    "the shrunken box is still pinned to the bottom",
  );
  assert.equal(output.scrollTop, output.scrollHeight);
});

test("a transient loss right after opening a task retries instead of forgetting the token", async (context) => {
  const browser = fakeBrowser();
  context.after(browser.restore);
  await loadPage();
  const { $, store } = browser;
  await reachBoard(browser, [boardRow("a/b", "important", "working")]);
  $("groups").children[0].children[1].listeners.click(); // the watch request never opens

  const drop = () => browser.socket().listeners.close({ code: 1006 });
  for (const ms of [500, 1000, 2000]) {
    drop();
    assert.equal(browser.timers.at(-1).ms, ms);
    assert.match(browser.socket().url, /task=a%2Fb/, "the retry keeps watching the task");
    browser.timers.at(-1).run();
  }
  const timers = browser.timers.length;
  drop();
  assert.equal(browser.timers.length, timers, "gave up after three retries");
  assert.equal($("banner-text").textContent, "Kael restarted: run kael party --web");
  assert.equal($("banner-pair").hidden, false);
  assert.equal(store.get("kael_party_token"), TOKEN, "a token that had worked once is kept");
});

test("after a stop, rows are ignored and Back keeps the board; superseded hides the pair button", async (context) => {
  const browser = fakeBrowser();
  context.after(browser.restore);
  await loadPage();
  const { $, send, store } = browser;
  await reachBoard(browser, [boardRow("a/b", "important", "working")]);
  const clickRow = () => $("groups").children[0].children[1].listeners.click();
  clickRow();
  browser.socket().listeners.open();

  send({ type: "bye", why: "idle" });
  assert.equal($("banner-text").textContent, "Kael stopped after 10 idle minutes");
  const sockets = browser.sockets.length;
  $("back").listeners.click();
  assert.equal(browser.sockets.length, sockets, "Back after a stop does not reconnect");
  assert.equal($("board").hidden, false);
  assert.match($("groups").textContent, /T a\/b/, "the board survives a stop");
  clickRow();
  assert.equal(browser.sockets.length, sockets, "a stopped daemon takes no watch request");
  assert.equal($("task").hidden, true, "the dead task does not wipe the screen");

  $("banner-pair").listeners.click(); // as a reload would: pairing from scratch
  await browser.submit("ABCDEFGH");
  browser.socket().listeners.open();
  send({ type: "joined", task: "", dir: "/r", mode: "auto", first: 0, last: 0, terminals: 0, epoch: "cd34" });
  send({ type: "board", tasks: [boardRow("a/b", "important", "working")] });
  browser.paint();
  send({ type: "bye", why: "superseded" });
  assert.equal($("banner-text").textContent, "Kael restarted: run kael party --web");
  assert.equal($("banner-pair").hidden, true, "the replacement daemon listens on a new port");
  assert.equal(store.size, 0, "the old token is forgotten");
  clickRow();
  assert.equal(browser.sockets.length, sockets + 1, "rows stay ignored after the supersede");
});

test("a corrupted stored token falls back to pairing without throwing", async (context) => {
  const browser = fakeBrowser();
  context.after(browser.restore);
  browser.store.set("kael_party_token", "abc"); // the old short token: not 64 hex chars
  await loadPage();
  const { $, submit, store } = browser;
  assert.equal($("pairing").hidden, false, "pairing, not a dead board");
  assert.equal(store.size, 0, "the bad token was dropped");
  assert.equal(browser.sockets.length, 0);
  await submit("ABCDEFGH");
  assert.equal(browser.sockets.length, 1, "pairing works afterwards");
  assert.equal(store.get("kael_party_token"), TOKEN);
});

test("a watch answered with a board-only joined shows Task not found", async (context) => {
  const browser = fakeBrowser();
  context.after(browser.restore);
  await loadPage();
  const { $, send, paint } = browser;
  const task = "g\x1b[31mone";
  await reachBoard(browser, [boardRow(task, "important", "working")]);
  $("groups").children[0].children[1].listeners.click();
  browser.socket().listeners.open();
  send({ type: "joined", task: "", dir: "/r", mode: "auto", first: 0, last: 0, terminals: 1, epoch: "ab12" });
  paint();
  assert.equal($("output").textContent, "Task not found.");
  assert.equal($("task-title").textContent, "T gone");
  assert.equal($("answer-hint").textContent, "answer in a terminal: run kael party, then /open gone");
});

describe("golden files", () => {
  const names = readdirSync(GOLDEN).filter((name) => name.endsWith(".jsonl")).sort();

  test("there is at least one fixture", () => {
    assert.ok(names.length > 0, `no *.jsonl in ${GOLDEN}`);
  });

  for (const name of names) {
    test(name, () => {
      const state = createState();
      for (const raw of readFileSync(join(GOLDEN, name), "utf8").split("\n")) apply(state, raw);
      assert.equal(text(state), readFileSync(join(GOLDEN, name.replace(/\.jsonl$/, ".txt")), "utf8"));
    });
  }
});
