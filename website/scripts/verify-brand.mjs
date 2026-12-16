import assert from "node:assert/strict";
import { mkdir, readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";
import { chromium } from "@playwright/test";

const brand = new URL("../../branding/", import.meta.url);
const report = new URL("../test-results/brand/", import.meta.url);
const read = (name) => readFile(new URL(name, brand));
const data = (type, bytes) => `data:${type};base64,${Buffer.from(bytes).toString("base64")}`;
const master = (await read("logos/birch-leaf.svg")).toString();
const nativeCanvas = master.replace('width="88" height="128" viewBox="30 11 88 128"', 'width="141" height="147" viewBox="0 0 141 147"');
assert.notEqual(nativeCanvas, master);
const source = data("image/png", await read("source/approved-logo.png"));
const vector = data("image/svg+xml", nativeCanvas);

const browser = await chromium.launch({ executablePath: process.env.BROWSER_PATH || undefined });
try {
  const page = await browser.newPage({ viewport: { width: 980, height: 715 } });
  const comparison = await page.evaluate(async ([source, vector]) => {
    async function pixels(url) {
      const image = new Image();
      image.src = url;
      await image.decode();
      const canvas = document.createElement("canvas");
      canvas.width = 141;
      canvas.height = 147;
      const context = canvas.getContext("2d");
      context.drawImage(image, 0, 0);
      return context.getImageData(0, 0, 141, 147).data;
    }
    const [original, trace] = await Promise.all([pixels(source), pixels(vector)]);
    let intersection = 0;
    let union = 0;
    for (let i = 0; i < trace.length; i += 4) {
      const dark = original[i] * 0.2126 + original[i + 1] * 0.7152 + original[i + 2] * 0.0722 < 130;
      const drawn = trace[i + 3] >= 128;
      if (dark && drawn) intersection += 1;
      if (dark || drawn) union += 1;
    }
    const vein = [[62, 82, 86], [75, 72, 78], [90, 62, 68]].map(([y, first, last]) =>
      Math.min(...Array.from({ length: last - first + 1 }, (_, i) => trace[(y * 141 + first + i) * 4 + 3]))
    );
    return { intersection, union, background: trace[3], vein };
  }, [source, vector]);
  const similarity = comparison.intersection / comparison.union;
  assert.ok(similarity >= 0.96, `Silhouette intersection over union: ${similarity}`);
  assert.equal(comparison.background, 0);
  assert.ok(comparison.vein.every((alpha) => alpha < 64), `The central vein must be transparent: ${comparison.vein.join(", ")}`);

  const colors = ["black", "white", "birch-sage", "birch-mist"];
  for (const color of colors) {
    for (const size of [16, 24, 32, 48, 64, 128, 256, 512, 1024, 2048]) {
      const png = await read(`exports/png/${color}/${size}.png`);
      assert.equal(png.toString("ascii", 12, 16), "IHDR");
      assert.deepEqual([png.readUInt32BE(16), png.readUInt32BE(20)], [size, size]);
      assert.ok([4, 6].includes(png[25]), "PNG contains an alpha channel");
    }
  }
  const ico = await read("icons/favicon.ico");
  assert.equal(ico.readUInt16LE(2), 1);
  assert.equal(ico.readUInt16LE(4), 7);
  const small = await Promise.all([16, 24, 32, 48, 64].map(async (size) => {
    const light = data("image/png", await read(`exports/png/black/${size}.png`));
    const dark = data("image/png", await read(`exports/png/white/${size}.png`));
    return `<div><span>${size}px</span><p><img src="${light}" width="${size}" height="${size}"></p><p class="dark"><img src="${dark}" width="${size}" height="${size}"></p></div>`;
  }));
  await mkdir(report, { recursive: true });
  await page.setContent(`<style>body{background:#f6f7f9;color:#0e1013;font:16px Arial;margin:35px} h1{font-size:25px} section,aside{display:flex;gap:18px} figure{margin:0;background:#fff;padding:16px} figure img{width:220px;height:229px;display:block}figcaption{margin-top:12px}.dark{background:#121316;color:white}aside div{width:115px}aside p{display:grid;place-items:center;background:white;height:74px;margin:8px 0}aside p.dark{background:#121316}</style>
  <h1>B-nix OS approved logo verification</h1><section><figure><img src="${source}"><figcaption>Original supplied PNG</figcaption></figure><figure><img src="${vector}"><figcaption>Vector at matching registration</figcaption></figure><figure class="dark"><img src="${data("image/svg+xml", nativeCanvas.replace("#0E1013", "#FFFFFF"))}"><figcaption>White vector on graphite</figcaption></figure></section>
  <h2>Actual display sizes</h2><aside>${small.join("")}</aside>`);
  await page.screenshot({ path: fileURLToPath(new URL("comparison.png", report)), fullPage: true });
  console.log(`Verified 40 transparent PNGs, 7 ICO sizes, and ${(similarity * 100).toFixed(2)}% silhouette overlap with the approved source.`);
} finally {
  await browser.close();
}
