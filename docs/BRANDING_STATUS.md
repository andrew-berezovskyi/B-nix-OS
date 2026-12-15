# Branding and publication status

Use [BRANDING_SPEC.md](BRANDING_SPEC.md) for approved presentation requirements and [STATUS.md](STATUS.md) for kernel acceptance evidence. Branding work is separated from the kernel on `codex/branding-site`, based on paging commit `dad03f6`. The kernel changes were merged and verified before website integration.

| Area | Status |
| --- | --- |
| Repository audit and coordination | Complete. The default branch is `main`, existing kernel CI was retained, and no public releases were present at the initial audit. |
| Guidelines and temporary assets | Sources and PNG exports exist. The Silver Birch palette, temporary wordmark, favicon, and social artwork are documented. The repository's Social Preview has not been uploaded. |
| README and public infrastructure | Draft files are in the checkpoint branch. GitHub description, topics and Discussions were configured. Categories and private vulnerability reporting still need verification. |
| Website | Eleven Astro pages are authored. Type checking passed. ESLint is blocked on TypeScript parser configuration and the production build has not run. |
| Deployment | The GitHub Pages source is set to GitHub Actions. The website workflow is unverified, and the site has not been deployed. |
| Approved logo | Pending owner artwork. The site references working temporary assets and does not reference missing final exports. |
| Public binaries | The GitHub API returned zero published releases. The draft release workflow is authored and has not run against a real draft. |

## Checkpoint verification

| Check | Observed result |
| --- | --- |
| `npm install --save-dev --save-exact @types/node@24 --no-fund --cache ../npm-cache` | Exit 0. npm reported zero vulnerabilities after the pinned `css-what` override. |
| `npm run sync:releases` | Exit 0. Recorded zero published releases. |
| `npm run export:social` with local headless Chrome | Exit 0. Generated the 1280 × 640 preview PNG and 32 × 32 favicon PNG. |
| `npm run check` | Exit 0. 26 files, zero errors, warnings, and hints. |
| `npm run lint` | Exit 1. The active ESLint configuration treated TypeScript and Astro frontmatter as plain JavaScript, resulting in seven parse errors. |
| `npm run build`, `npm run check:links`, `npm test`, and Lighthouse | Not run. The chained local verification stopped at lint. |
| Website publication | Not performed. The checkpoint is for the development branch only. |

## Resume

Start with [RESUME.md](RESUME.md). Read [WEBSITE.md](WEBSITE.md) for the intended commands and [BRAND_GUIDELINES.md](BRAND_GUIDELINES.md) for the asset inventory and replacement process.
