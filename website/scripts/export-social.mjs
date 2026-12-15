import { chromium } from "@playwright/test";
import { readFile } from "node:fs/promises";
import { fileURLToPath } from "node:url";

const browser = await chromium.launch({ executablePath: process.env.BROWSER_PATH || undefined });
try {
  for (const [name, width, height] of [["social/preview", 1280, 640], ["icons/favicon", 32, 32]]) {
    const source = new URL("../../branding/" + name, import.meta.url);
    const svg = await readFile(new URL(source.href + ".svg"), "utf8");
    const page = await browser.newPage({ viewport: { width, height }, deviceScaleFactor: 1 });
    await page.setContent('<style>body{margin:0}svg{display:block;width:100%;height:auto}</style>' + svg);
    await page.screenshot({
      path: fileURLToPath(new URL(source.href + ".png")),
      omitBackground: name.startsWith("icons/"),
    });
    await page.close();
  }
} finally {
  await browser.close();
}
