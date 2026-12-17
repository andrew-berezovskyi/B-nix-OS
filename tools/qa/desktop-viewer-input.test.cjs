const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const test = require("node:test");
const vm = require("node:vm");

test("viewer keeps text input separate from explicit submission", async () => {
  const viewer = path.resolve(__dirname, "../../xtask/src/desktop_preview/live/viewer.js");
  const elements = new Map();
  const events = [];
  let findTab = false;
  let editorNavigation = false;
  let terminalPaging = false;
  let filesPaneTab = false;
  const context = vm.createContext({
    document: {
      querySelector(selector) {
        if (!elements.has(selector)) {
          const handlers = new Map();
          elements.set(selector, {
            value: "",
            handlers,
            addEventListener: (name, handler) => handlers.set(name, handler),
          });
        }
        return elements.get(selector);
      },
    },
    TextEncoder,
    URL,
    fetch: async (url, request) => {
      if (url === "/event") events.push(request.body);
      return {
        ok: true, blob: async () => new Blob(),
        headers: {
          get(name) {
            if (findTab && name === "X-Bnix-Find-Tab") return "1";
            if (editorNavigation && name === "X-Bnix-Editor-Navigation") return "1";
            if (terminalPaging && name === "X-Bnix-Terminal-Paging") return "1";
            if (filesPaneTab && name === "X-Bnix-Files-Pane-Tab") return "1";
            return null;
          },
        },
      };
    },
  });
  vm.runInContext(fs.readFileSync(viewer, "utf8"), context);
  const input = elements.get("#desktop-input");
  const settle = () => vm.runInContext("queue", context);

  input.value = "echo one\necho two";
  input.handlers.get("input")({ isComposing: false });
  await settle();
  assert.equal(input.value, "");
  assert.deepEqual(events, []);

  const text = "a".repeat(60) + "\u{1f1fa}!";
  input.value = text;
  input.handlers.get("input")({ isComposing: false });
  await settle();
  assert.deepEqual(events, ["text " + text]);

  input.value = "\u{1f342}".repeat(256);
  input.handlers.get("input")({ isComposing: false });
  await settle();
  assert.equal(events.at(-1), "text " + "\u{1f342}".repeat(256));
  input.value = "x".repeat(257);
  input.handlers.get("input")({ isComposing: false });
  await settle();
  assert.equal(events.length, 2);

  input.handlers.get("keydown")({ key: "Enter", preventDefault() {} });
  await settle();
  assert.equal(events.at(-1), "enter");

  function press(key, modifiers = {}) {
    let prevented = false;
    input.handlers.get("keydown")({ key, ...modifiers, preventDefault() { prevented = true; } });
    return prevented;
  }

  assert.equal(press("Tab"), false);
  assert.equal(press("Tab", { shiftKey: true }), false);
  await settle();
  assert.equal(events.at(-1), "enter");

  findTab = true;
  press("Enter");
  await settle();
  assert.equal(press("Tab"), true);
  assert.equal(press("Tab", { shiftKey: true }), true);
  assert.equal(press("Tab", { ctrlKey: true }), false);
  assert.equal(press("Tab", { isComposing: true }), false);
  await settle();
  assert.deepEqual(events.slice(-2), ["tab", "shift-tab"]);

  findTab = false;
  press("Escape");
  await settle();
  assert.equal(press("Tab"), false);
  assert.equal(events.at(-1), "escape");
  assert.equal(press("Home"), false);
  assert.equal(press("ArrowLeft"), false);
  assert.equal(press("ArrowLeft", { ctrlKey: true }), false);
  assert.equal(press("z", { ctrlKey: true }), false);

  editorNavigation = true;
  press("Enter");
  await settle();
  assert.equal(press("ArrowUp"), true);
  assert.equal(press("ArrowDown", { shiftKey: true }), true);
  assert.equal(press("ArrowUp", { ctrlKey: true }), false);
  assert.equal(press("ArrowDown", { isComposing: true }), false);
  await settle();
  assert.deepEqual(events.slice(-2), ["editor-up", "editor-down extend"]);
  assert.equal(press("Home"), true);
  assert.equal(press("End", { shiftKey: true }), true);
  assert.equal(press("ArrowLeft"), true);
  assert.equal(press("ArrowRight", { shiftKey: true }), true);
  assert.equal(press("ArrowLeft", { ctrlKey: true }), true);
  assert.equal(press("ArrowRight", { ctrlKey: true, shiftKey: true }), true);
  assert.equal(press("Home", { ctrlKey: true }), false);
  assert.equal(press("End", { isComposing: true }), false);
  assert.equal(press("ArrowLeft", { ctrlKey: true, altKey: true }), true);
  await settle();
  assert.deepEqual(events.slice(-7), [
    "editor-home", "editor-end extend", "editor-left", "editor-right extend",
    "editor-word-left", "editor-word-right extend", "workspace-previous",
  ]);

  assert.equal(press("z", { ctrlKey: true }), true);
  assert.equal(press("Z", { ctrlKey: true, shiftKey: true }), true);
  assert.equal(press("y", { ctrlKey: true }), true);
  assert.equal(press("\u{44f}", { code: "KeyZ", ctrlKey: true }), true);
  assert.equal(press("z", { ctrlKey: true, altKey: true }), false);
  assert.equal(press("z", { metaKey: true }), false);
  await settle();
  assert.deepEqual(events.slice(-4), ["editor-undo", "editor-redo", "editor-redo", "editor-undo"]);

  editorNavigation = false;
  findTab = true;
  press("Enter");
  await settle();
  assert.equal(press("Home"), false);
  assert.equal(press("ArrowRight"), true);
  assert.equal(press("ArrowLeft", { shiftKey: true }), false);
  assert.equal(press("ArrowRight", { ctrlKey: true }), false);
  assert.equal(press("z", { ctrlKey: true }), false);
  await settle();
  assert.equal(events.at(-1), "editor-right");
  assert.equal(press("ArrowDown"), true);
  assert.equal(press("ArrowUp"), true);
  await settle();
  assert.deepEqual(events.slice(-2), ["next", "previous"]);
  assert.equal(press("PageUp"), false);
  assert.equal(press("PageDown"), false);
  findTab = false;
  terminalPaging = true;
  press("Enter");
  await settle();
  assert.equal(press("PageUp"), true);
  assert.equal(press("PageDown"), true);
  for (const modifiers of [
    { ctrlKey: true }, { altKey: true }, { metaKey: true },
    { shiftKey: true }, { isComposing: true },
  ]) {
    assert.equal(press("PageUp", modifiers), false);
  }
  await settle();
  assert.deepEqual(events.slice(-2), ["terminal-page-up", "terminal-page-down"]);

  terminalPaging = false;
  editorNavigation = true;
  press("Enter");
  await settle();
  assert.equal(press("PageUp"), false);
  assert.equal(press("PageDown"), false);
  assert.equal(events.at(-1), "enter");
  editorNavigation = false;
  filesPaneTab = true;
  press("Enter");
  await settle();
  assert.equal(press("Tab"), true);
  assert.equal(press("Tab", { shiftKey: true }), true);
  for (const modifiers of [
    { ctrlKey: true }, { altKey: true }, { metaKey: true }, { isComposing: true },
  ]) {
    assert.equal(press("Tab", modifiers), false);
  }
  assert.equal(press("ArrowLeft"), false);
  assert.equal(press("ArrowRight"), false);
  assert.equal(press("PageUp"), false);
  await settle();
  assert.deepEqual(events.slice(-2), ["tab", "shift-tab"]);

  filesPaneTab = false;
  press("Enter");
  await settle();
  assert.equal(press("Tab"), false);
  assert.equal(press("Tab", { shiftKey: true }), false);
  assert.equal(events.at(-1), "enter");
});
