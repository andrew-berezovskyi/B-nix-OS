import astro from "eslint-plugin-astro";
import typescriptParser from "@typescript-eslint/parser";

export default [
  { ignores: ["dist/**", ".astro/**", "playwright-report/**", "test-results/**"] },
  ...(astro.configs["flat/recommended"] ?? astro.configs.recommended),
  { files: ["**/*.ts", "**/*.astro/*.ts"], languageOptions: { parser: typescriptParser } },
  {
    files: ["**/*.astro"],
    languageOptions: { parserOptions: { parser: typescriptParser } },
  },
  {
    files: ["**/*.mjs", "**/*.astro", "**/*.ts"],
    rules: { "no-debugger": "error", "no-unreachable": "error", "no-duplicate-case": "error" },
  },
];
