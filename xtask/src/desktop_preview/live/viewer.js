"use strict";

const view = document.querySelector("#desktop");
const status = document.querySelector("#status");
const editor = document.querySelector("#desktop-input");
let queue = Promise.resolve();
let activeUrl;
let dragging = false;
let nextMove = 0;
let settle;
let findTab = false;
let editorNavigation = false;
let terminalPaging = false;
let filesPaneTab = false;

function updateKeyboardOwner(response) {
  findTab = response.headers.get("X-Bnix-Find-Tab") === "1";
  editorNavigation = response.headers.get("X-Bnix-Editor-Navigation") === "1";
  terminalPaging = response.headers.get("X-Bnix-Terminal-Paging") === "1";
  filesPaneTab = response.headers.get("X-Bnix-Files-Pane-Tab") === "1";
}

async function frame() {
  const response = await fetch("/frame.png");
  if (!response.ok) throw new Error("The host renderer could not produce a frame.");
  updateKeyboardOwner(response);
  const next = URL.createObjectURL(await response.blob());
  if (activeUrl) URL.revokeObjectURL(activeUrl);
  activeUrl = next;
  view.src = next;
}

function action(body) {
  queue = queue.then(async () => {
    const response = await fetch("/event", { method: "POST", body });
    if (!response.ok) throw new Error("The host preview declined input.");
    updateKeyboardOwner(response);
    if (body !== "up") await frame();
    if (body === "controls" || body === "launcher" || body.startsWith("down ")) {
      clearTimeout(settle);
      settle = setTimeout(() => {
        queue = queue.then(frame).catch((error) => { status.textContent = error.message; });
      }, 150);
    }
  }).catch((error) => {
    status.textContent = error.message;
  });
}

function mouse(event, kind) {
  const bounds = view.getBoundingClientRect();
  const x = Math.max(0, Math.min(1279, Math.floor((event.clientX - bounds.left) * 1280 / bounds.width)));
  const y = Math.max(0, Math.min(719, Math.floor((event.clientY - bounds.top) * 720 / bounds.height)));
  action(kind + " " + x + " " + y);
}

view.addEventListener("pointerdown", (event) => {
  if (event.button !== 0) return;
  editor.focus({ preventScroll: true });
  view.setPointerCapture(event.pointerId);
  dragging = true;
  mouse(event, "down");
});
view.addEventListener("pointermove", (event) => {
  if (!dragging || performance.now() < nextMove) return;
  nextMove = performance.now() + 65;
  mouse(event, "move");
});
for (const event of ["pointerup", "pointercancel", "lostpointercapture"]) {
  view.addEventListener(event, () => {
    if (!dragging) return;
    dragging = false;
    action("up");
  });
}
editor.addEventListener("input", (event) => {
  if (event.isComposing) return;
  const text = editor.value;
  editor.value = "";
  // Submission belongs to the Enter key handler, never to pasted text.
  if (/[\u0000-\u001f\u007f-\u009f]/u.test(text)) return;
  // A paste must reach Rust as one transaction so adjacent graphemes
  // cannot move the caret between fragments of that paste.
  let count = 0;
  for (const _scalar of text) {
    count += 1;
    if (count > 256) return;
  }
  if (text) action("text " + text);
});
view.addEventListener("focus", () => editor.focus({ preventScroll: true }));

editor.addEventListener("keydown", (event) => {
  if (terminalPaging && !event.shiftKey && !event.ctrlKey && !event.altKey &&
      !event.metaKey && !event.isComposing &&
      (event.key === "PageUp" || event.key === "PageDown")) {
    event.preventDefault();
    action(event.key === "PageUp" ? "terminal-page-up" : "terminal-page-down");
    return;
  }
  const graphemeMotion = { ArrowLeft: "editor-left", ArrowRight: "editor-right" }[event.key];
  if (event.key === "Tab" && (findTab || filesPaneTab) && !event.ctrlKey && !event.altKey &&
      !event.metaKey && !event.isComposing) {
    event.preventDefault();
    action(event.shiftKey ? "shift-tab" : "tab");
    return;
  }
  if (graphemeMotion && findTab && !event.shiftKey && !event.ctrlKey && !event.altKey &&
      !event.metaKey && !event.isComposing) {
    event.preventDefault();
    action(graphemeMotion);
    return;
  }
  if (editorNavigation && !event.altKey && !event.metaKey && !event.isComposing) {
    if (event.ctrlKey) {
      const key = event.code || ("Key" + event.key.toUpperCase());
      if (key === "KeyZ" || key === "KeyY") {
        event.preventDefault();
        action(key === "KeyY" || event.shiftKey ? "editor-redo" : "editor-undo");
        return;
      }
    }
    const motion = event.ctrlKey
      ? { ArrowLeft: "editor-word-left", ArrowRight: "editor-word-right" }[event.key]
      : graphemeMotion ?? {
        Home: "editor-home", End: "editor-end",
        ArrowUp: "editor-up", ArrowDown: "editor-down",
      }[event.key];
    if (motion) {
      event.preventDefault();
      action(event.shiftKey ? motion + " extend" : motion);
      return;
    }
  }
  const shortcuts = {
    F2: "launcher", F4: "controls", Enter: "enter", Escape: "escape",
    Backspace: "backspace", ArrowUp: "previous", ArrowDown: "next",
    F6: "snap-left", F7: "restore-window", F8: "snap-right",
  };
  if (!event.isComposing && event.ctrlKey && event.altKey && !event.metaKey &&
      (event.key === "ArrowLeft" || event.key === "ArrowRight")) {
    event.preventDefault();
    action(event.shiftKey ? "workspace-move-next" :
      (event.key === "ArrowLeft" ? "workspace-previous" : "workspace-next"));
    return;
  }
  const input = shortcuts[event.key];
  if (!input || event.ctrlKey || event.metaKey || event.altKey || event.isComposing) return;
  event.preventDefault();
  action(input);
});
for (const name of ["launcher", "controls"]) {
  document.querySelector("#" + name).addEventListener("click", () => {
    editor.focus({ preventScroll: true });
    action(name);
  });
}
queue = frame().catch((error) => { status.textContent = error.message; });
