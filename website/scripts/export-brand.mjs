import { mkdir, readFile, writeFile } from "node:fs/promises";
import { chromium } from "@playwright/test";

const brand = new URL("../../branding/", import.meta.url);
const master = await readFile(new URL("logos/birch-leaf.svg", brand), "utf8");
const outlined = await readFile(new URL("source/wordmark-outlines.svg", brand), "utf8");
const leafPath = master.match(/<path[^>]+\bd="([^"]+)"/)?.[1];
const wordPath = outlined.match(/<path[^>]+\bd="([^"]+)"/)?.[1];
if (!leafPath || !wordPath) throw new Error("Missing logo or wordmark outline");

const palette = {
  black: "#0E1013",
  white: "#FFFFFF",
  "birch-sage": "#AAB4A0",
  "birch-mist": "#C7D0C2",
};
const sizes = [16, 24, 32, 48, 64, 128, 256, 512, 1024, 2048];
const title = "B-nix OS";
const svg = (w, h, body, name = title) =>
  `<svg xmlns="http://www.w3.org/2000/svg" width="${w}" height="${h}" viewBox="0 0 ${w} ${h}" role="img" aria-labelledby="title">\n  <title id="title">${name}</title>\n${body}\n</svg>\n`;
const mark = (x, y, scale) =>
  `  <path fill-rule="evenodd" d="${leafPath}" transform="translate(${x} ${y}) scale(${scale}) translate(-30 -11)"/>`;
const letters = (x, y, scale) =>
  `  <path d="${wordPath}" transform="translate(${x} ${y}) scale(${scale})"/>`;
const paint = (color, contents) =>
  color ? `  <g fill="${color}">\n${contents}\n  </g>`
    : `  <style>.art{fill:${palette.black}}@media(prefers-color-scheme:dark){.art{fill:${palette.white}}}</style>\n  <g class="art">\n${contents}\n  </g>`;

const standalone = (color) => svg(88, 128, paint(color, mark(0, 0, 1)));
const square = (color) => svg(128, 128, paint(color, mark(21.76, 2.56, 0.96)));
const horizontal = (color) =>
  svg(264, 88, paint(color, [mark(2, 2, 0.65625), letters(75, 27, 1.0625)].join("\n")));
const stacked = (color) =>
  svg(192, 190, paint(color, [mark(52, 3, 1), letters(10.5, 146, 1)].join("\n")));
const banner = svg(1280, 320, `  <rect width="1280" height="320" fill="#121316"/>
  <path d="M64 64H1216M64 256H1216" stroke="#2B2F36" fill="none"/>
${paint(palette.white, [mark(112, 91, 1.08), letters(237, 120, 2.48)].join("\n"))}`);
const social = svg(1280, 640, `  <rect width="1280" height="640" fill="#121316"/>
  <path d="M64 64H1216M64 576H1216M929 64V576" stroke="#2B2F36" fill="none"/>
${paint(palette.white, letters(112, 234, 3.1))}
${paint(palette["birch-mist"], mark(1005, 229, 1.42))}
  <text x="116" y="389" fill="#C7D0C2" font-family="Arial, sans-serif" font-size="32">Independent x86-64 operating system</text>`);

async function save(path, content) {
  const file = new URL(path, brand);
  await mkdir(new URL(".", file), { recursive: true });
  await writeFile(file, content);
}

const browser = await chromium.launch({ executablePath: process.env.BROWSER_PATH || undefined });
try {
  const tab = await browser.newPage();
  async function raster(art, width, height = width) {
    const encoded = Buffer.from(art).toString("base64");
    const png = await tab.evaluate(async ({ encoded, width, height }) => {
      const picture = new Image();
      picture.src = "data:image/svg+xml;base64," + encoded;
      await picture.decode();
      const canvas = document.createElement("canvas");
      canvas.width = width;
      canvas.height = height;
      canvas.getContext("2d").drawImage(picture, 0, 0, width, height);
      return canvas.toDataURL("image/png").split(",")[1];
    }, { encoded, width, height });
    return Buffer.from(png, "base64");
  }

  for (const [name, color] of Object.entries(palette)) {
    await save(`logos/birch-leaf-${name}.svg`, standalone(color));
    await save(`logos/horizontal-${name}.svg`, horizontal(color));
    await save(`logos/stacked-${name}.svg`, stacked(color));
    for (const pixels of sizes) {
      await save(`exports/png/${name}/${pixels}.png`, await raster(square(color), pixels));
    }
    await save(`exports/lockups/horizontal-${name}.png`, await raster(horizontal(color), 528, 176));
    await save(`exports/lockups/stacked-${name}.png`, await raster(stacked(color), 384, 380));
  }

  await save("logos/horizontal.svg", horizontal());
  await save("logos/stacked.svg", stacked());
  await save("icons/favicon.svg", square());
  const entries = [];
  for (const pixels of [16, 24, 32, 48, 64, 128, 256]) {
    entries.push({ pixels, png: await raster(square(palette["birch-sage"]), pixels) });
  }
  await save("icons/favicon.png", entries.find(({ pixels }) => pixels === 32).png);
  const header = Buffer.alloc(6 + 16 * entries.length);
  header.writeUInt16LE(1, 2);
  header.writeUInt16LE(entries.length, 4);
  let offset = header.length;
  entries.forEach(({ pixels, png }, i) => {
    const start = 6 + i * 16;
    header[start] = header[start + 1] = pixels % 256;
    header.writeUInt16LE(1, start + 4);
    header.writeUInt16LE(32, start + 6);
    header.writeUInt32LE(png.length, start + 8);
    header.writeUInt32LE(offset, start + 12);
    offset += png.length;
  });
  await save("icons/favicon.ico", Buffer.concat([header, ...entries.map(({ png }) => png)]));

  for (const [name, pixels] of [["boot", 512], ["system-menu", 24], ["taskbar", 32], ["dock", 128], ["installer", 256]]) {
    for (const [theme, color] of [["light", palette.black], ["dark", palette.white]]) {
      const art = square(color);
      await save(`system/${name}-${theme}.svg`, art);
      await save(`system/${name}-${theme}.png`, await raster(art, pixels));
    }
  }

  await save("banners/github.svg", banner);
  await save("banners/github.png", await raster(banner, 1280, 320));
  await save("social/preview.svg", social);
  await save("social/preview.png", await raster(social, 1280, 640));
} finally {
  await browser.close();
}
