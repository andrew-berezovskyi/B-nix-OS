"use strict";

const view = document.querySelector("#desktop");
const status = document.querySelector("#status");
let queue = Promise.resolve();
let activeUrl;
let dragging = false;
let nextMove = 0;
let settle;

async function frame() {
  const response = await fetch("/frame.png");
  if (!response.ok) throw new Error("The host renderer could not produce a frame.");
  const next = URL.createObjectURL(await response.blob());
  if (activeUrl) URL.revokeObjectURL(activeUrl);
  activeUrl = next;
  view.src = next;
}

function action(body) {
  queue = queue.then(async () => {
    const response = await fetch("/event", { method: "POST", body });
    if (!response.ok) throw new Error("The host preview declined input.");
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
  view.focus();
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
view.addEventListener("keydown", (event) => {
  const shortcuts = {
    F2: "launcher", F4: "controls", Enter: "enter", Escape: "escape",
    Backspace: "backspace", ArrowUp: "previous", ArrowDown: "next",
  };
  const input = shortcuts[event.key] || (Array.from(event.key).length === 1 ? "text " + event.key : "");
  if (!input || event.ctrlKey || event.metaKey || event.altKey || event.isComposing) return;
  event.preventDefault();
  action(input);
});
for (const name of ["launcher", "controls"]) {
  document.querySelector("#" + name).addEventListener("click", () => {
    view.focus();
    action(name);
  });
}
queue = frame().catch((error) => { status.textContent = error.message; });
