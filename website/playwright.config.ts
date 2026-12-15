import { defineConfig } from "@playwright/test";

const origin = process.env.TEST_ORIGIN || "http://127.0.0.1:4327";
const projectPath = "/B-nix-OS/";
export default defineConfig({
  testDir: "./tests",
  fullyParallel: true,
  workers: 2,
  reporter: "list",
  use: {
    baseURL: origin + projectPath,
    browserName: "chromium",
    launchOptions: { executablePath: process.env.BROWSER_PATH || undefined },
  },
  webServer: process.env.TEST_ORIGIN ? undefined : {
    command: "npm run preview -- --host 127.0.0.1 --port 4327",
    url: origin + projectPath,
    timeout: 30_000,
  },
});
