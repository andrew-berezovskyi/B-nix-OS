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
        headers: { get: (name) => findTab && name === "X-Bnix-Find-Tab" ? "1" : null },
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

  const text = "a".repeat(63) + "\u{1f342}";
  input.value = text;
  input.handlers.get("input")({ isComposing: false });
  await settle();
  assert.deepEqual(events, ["text " + "a".repeat(63), "text \u{1f342}"]);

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
});
