import { copyFile, mkdir } from "node:fs/promises";

const destination = new URL("../public/brand/", import.meta.url);
await mkdir(destination, { recursive: true });
for (const [source, name] of [
  ["logos/birch-leaf.svg", "birch-leaf.svg"],
  ["logos/horizontal.svg", "horizontal.svg"],
  ["icons/favicon.svg", "favicon.svg"],
  ["icons/favicon.png", "favicon.png"],
  ["icons/favicon.ico", "favicon.ico"],
  ["social/preview.png", "preview.png"],
  ["source/manrope-OFL.txt", "manrope-OFL.txt"],
]) {
  await copyFile(new URL("../../branding/" + source, import.meta.url), new URL(name, destination));
}
