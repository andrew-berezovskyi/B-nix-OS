import { copyFile, mkdir } from "node:fs/promises";

const destination = new URL("../public/brand/", import.meta.url);
await mkdir(destination, { recursive: true });
for (const [source, name] of [
  ["logos/wordmark.svg", "wordmark.svg"],
  ["icons/favicon.svg", "favicon.svg"],
  ["icons/favicon.png", "favicon.png"],
  ["social/preview.png", "preview.png"],
]) {
  await copyFile(new URL("../../branding/" + source, import.meta.url), new URL(name, destination));
}
