const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const test = require("node:test");
const vm = require("node:vm");

test("viewer keeps text input separate from explicit submission", async () => {
  const viewer = path.resolve(__dirname, "../../xtask/src/desktop_preview/live/viewer.js");
  const elements = new Map();
  const events = [];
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
      return { ok: true, blob: async () => new Blob() };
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
});
