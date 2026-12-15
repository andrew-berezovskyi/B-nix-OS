import astro from "eslint-plugin-astro";

export default [
  { ignores: ["dist/**", ".astro/**", "playwright-report/**", "test-results/**"] },
  ...(astro.configs["flat/recommended"] ?? astro.configs.recommended),
  {
    files: ["**/*.mjs", "**/*.astro", "**/*.ts"],
    rules: { "no-debugger": "error", "no-unreachable": "error", "no-duplicate-case": "error" },
  },
];
