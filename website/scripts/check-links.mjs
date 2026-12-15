import { readdir, readFile, stat } from "node:fs/promises";
import path from "node:path";

const directory = new URL("../dist/", import.meta.url);
const prefix = "/B-nix-OS/";
const origin = "https://andrew-berezovskyi.github.io";
const required = [
  "index.html", "overview/index.html", "architecture/index.html", "downloads/index.html",
  "docs/index.html", "roadmap/index.html", "release-notes/index.html", "system-requirements/index.html",
  "about/index.html", "community/index.html", "404.html", "sitemap.xml", "robots.txt",
];
const files = await readdir(directory, { recursive: true });
const available = new Set(files.map((file) => file.split(path.sep).join("/")));
for (const file of required) if (!available.has(file)) throw new Error(`Missing output: ${file}`);
const errors = [];
let links = 0;
const localHtml = new Map();
for (const file of available) {
  if (file.endsWith(".html")) localHtml.set(file, await readFile(new URL(file, directory), "utf8"));
}
for (const [file, html] of localHtml) {
  const current = new URL(prefix + file.replace(/index\.html$/, ""), origin);
  for (const [, value] of html.matchAll(/\b(?:href|src)="([^"]+)"/g)) {
    links += 1;
    const target = new URL(value, current);
    if (target.origin !== origin) continue;
    if (!target.pathname.startsWith(prefix)) {
      errors.push(`${file}: ${value} escaped the Pages subpath`);
      continue;
    }
    const relative = decodeURIComponent(target.pathname.slice(prefix.length));
    const targetFile = relative === "" || relative.endsWith("/") ? relative + "index.html" : relative;
    if (!available.has(targetFile) || !(await stat(new URL(targetFile, directory))).isFile()) {
      errors.push(`${file}: missing ${value}`);
    } else if (target.hash && localHtml.has(targetFile)) {
      const id = decodeURIComponent(target.hash.slice(1));
      if (!localHtml.get(targetFile).includes(`id="${id}"`)) errors.push(`${file}: missing fragment ${value}`);
    }
  }
}
if (errors.length) throw new Error(errors.join("\n"));
console.log(`Validated ${links} links and assets across ${localHtml.size} HTML pages at ${prefix}`);
