# Website development

The official website uses Astro, TypeScript and custom CSS. It is statically generated for the GitHub Pages [project subpath](https://andrew-berezovskyi.github.io/B-nix-OS/). The website reads milestone status and the development changelog from repository Markdown at build time. The remaining technical guides are linked to their canonical files.

```bash
cd website
npm ci
npm run check
npm run lint
npm run build
npm run check:links
npx playwright install chromium
npm test
node scripts/verify-brand.mjs
```

Use the Node version in `website/.node-version`. On a fresh Linux test host, install browser dependencies using `npx playwright install --with-deps chromium`. Set `BROWSER_PATH` to a local Chromium executable to run tests or export assets with that browser. Run `npm run preview` and open the printed URL under `/B-nix-OS/`. For local authoring, the checked-in release snapshot is used. Run `npm run sync:releases` to refresh public downloads using the repository's release API. The Pages build refreshes this data automatically, excludes draft releases, and exposes names, dates, sizes, and available digests only for published assets.

The browser suite covers all eleven pages at 390, 768, 1440 and 1920 px, status-based navigation, the 404 document, local resources, keyboard skip navigation, theme persistence, clipboard actions, documentation filtering, and WCAG smoke tests in light and dark themes. The link check validates generated HTML navigation, fragment IDs and assets under the project subpath.

The `Website build and Pages` workflow deploys from `main` on site or canonical status/changelog changes, on published releases, and on demand. Pull requests receive build and browser verification without deployment rights. The deployment job has its own Pages and identity permissions. Site-only paths are excluded from the kernel pipeline. See [brand guidelines](BRAND_GUIDELINES.md) for final logo integration.

Run `npm run export:brand` after modifying the vector masters. Verify the generated asset family and write the visual comparison sheet with `node scripts/verify-brand.mjs`. See the [asset inventory](../branding/README.md) for supported outputs.
