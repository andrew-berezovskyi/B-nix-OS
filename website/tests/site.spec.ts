import { AxeBuilder } from "@axe-core/playwright";
import { expect, test } from "@playwright/test";

const routes = ["", "overview/", "architecture/", "downloads/", "docs/", "roadmap/", "release-notes/", "system-requirements/", "about/", "community/", "404.html"];

for (const width of [390, 768, 1440, 1920]) {
  test(`all eleven pages fit ${width}px and load assets at the Pages subpath`, async ({ page }, testInfo) => {
    await page.setViewportSize({ width, height: 900 });
    const failed: string[] = [];
    page.on("response", (response) => {
      if ([ "font", "image", "stylesheet", "script" ].includes(response.request().resourceType()) && !response.ok() && response.status() !== 304) {
        failed.push(`${response.status()} ${response.url()}`);
      }
    });
    for (const route of routes) {
      const response = await page.goto(route || "./");
      expect(response?.status(), route || "home").toBe(200);
      await expect(page.locator("main h1")).toBeVisible();
      expect(new URL(page.url()).pathname).toContain("/B-nix-OS/");
      expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth), route || "home").toBe(true);
      if (route === "") {
        await page.evaluate(() => document.fonts.ready);
        expect(await page.evaluate(() => [...document.fonts].some((font) =>
          font.family === "Manrope Variable" && font.status === "loaded"
        ))).toBe(true);
        await page.screenshot({ path: testInfo.outputPath(`home-${width}.png`), fullPage: true });
      }
    }
    expect(failed).toEqual([]);
  });
}

test("theme follows the system and preserves a manual override", async ({ page }) => {
  await page.emulateMedia({ colorScheme: "dark" });
  await page.goto("./");
  expect(await page.locator("html").evaluate((element) => getComputedStyle(element).colorScheme)).toBe("dark");
  const control = page.getByLabel("Color theme");
  await control.selectOption("light");
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  await page.getByRole("navigation", { name: "Main navigation" }).getByRole("link", { name: "Documentation" }).click();
  await expect(control).toHaveValue("light");
  await page.reload();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  await control.selectOption("system");
  await expect(page.locator("html")).not.toHaveAttribute("data-theme", "light");
  expect(await page.locator("html").evaluate((element) => getComputedStyle(element).colorScheme)).toBe("dark");
});

test("keyboard skip link, code copying, and download navigation work", async ({ browser, page }) => {
  await page.goto("./");
  await page.keyboard.press("Tab");
  const skip = page.getByRole("link", { name: "Skip to content" });
  await expect(skip).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page.locator("main")).toBeFocused();
  await page.getByRole("link", { name: "Build and run" }).click();
  await expect(page).toHaveURL(/\/B-nix-OS\/downloads\/$/);
  const listing = page.getByRole("heading", { name: "Published builds" });
  await expect(listing).toBeVisible();
  const destination = new URL(page.url());
  const isolated = await browser.newContext({ permissions: ["clipboard-read", "clipboard-write"] });
  try {
    const docs = await isolated.newPage();
    await docs.goto(new URL("../docs/#build", destination).href);
    await docs.getByRole("button", { name: "Copy code" }).last().click();
    await expect(docs.getByRole("status").last()).toHaveText("Code copied");
    expect(await docs.evaluate(() => navigator.clipboard.readText())).toContain("cargo xtask doctor");
  } finally {
    await isolated.close();
  }
});

test("documentation index filters and restores canonical links", async ({ page }) => {
  await page.goto("docs/");
  const input = page.getByLabel("Filter documentation links");
  await input.fill("architecture and virtual");
  await expect(page.getByRole("link", { name: "Architecture and virtual memory layout" })).toBeVisible();
  await expect(page.getByRole("link", { name: "Operating system specification" })).toBeHidden();
  await input.fill("");
  await expect(page.getByRole("link", { name: "Operating system specification" })).toBeVisible();
});

for (const theme of ["light", "dark"] as const) {
  test(`WCAG smoke checks in ${theme} mode`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: theme });
    await page.setViewportSize({ width: theme === "dark" ? 390 : 1440, height: 900 });
    for (const route of ["", "architecture/", "downloads/", "docs/", "roadmap/", "404.html"]) {
      await page.goto(route || "./");
      const { violations } = await new AxeBuilder({ page }).withTags(["wcag2a", "wcag2aa", "wcag21aa"]).analyze();
      expect(violations.map(({ id, nodes }) => ({ id, elements: nodes.map((node) => node.target) })), `${theme}/${route}`).toEqual([]);
    }
  });
}
