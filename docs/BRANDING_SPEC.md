# B-nix OS — Brand Identity, GitHub Repository and Official Website

**Document:** Branding and public presentation master specification  
**Repository:** https://github.com/andrew-berezovskyi/B-nix-OS  
**Relationship to kernel development:** This specification supplements, but does not replace, the operating system master specification (`docs/SPEC.md`).

## 1. Role and objective

Act as a senior brand designer, UX/UI designer, frontend architect, technical writer, open-source maintainer and DevOps engineer.

Your objective is to transform the existing B-nix OS repository into a professionally presented, internationally recognizable operating system project.

B-nix OS is being fundamentally redesigned into an independent x86-64 operating system with a custom modular monolithic Rust kernel. The long-term goal is to create a modern desktop alternative to Windows and Linux.

The repository must look and operate like the official public repository of a serious technology product, while accurately reflecting its current experimental development status.

Do not limit your work to cosmetic README changes. Implement a coherent brand system, professional documentation, project infrastructure and a complete official website.

## 2. Coordination with operating system development

Before modifying files, inspect the current repository, active branches, recent commits, existing documentation, build configuration, ongoing development and GitHub Actions.

Read `AGENTS.md`, `docs/SPEC.md`, architecture documents and development status files if they exist. The operating system itself may be under active parallel development.

Preserve all existing kernel improvements, source files, build scripts, application code, architecture documents and development history. Keep presentation, website and infrastructure changes isolated from unnecessary kernel modifications. Do not interrupt or overwrite unrelated work. Resolve merge conflicts carefully, preserving the latest functional implementation and all valid contributions.

Record this specification in `docs/BRANDING_SPEC.md`, link it from `AGENTS.md`, and maintain a concise implementation status in `docs/BRANDING_STATUS.md` so future Codex sessions can resume work without relying on chat history. Update the branding status after each verified stage, including pending tasks, test results and relevant commits. Do not overwrite unrelated instructions or status updates from parallel development.

## 3. Approved brand identity

Official product name: **B-nix OS**. Use this exact spelling consistently.

Brand characteristics:

- Premium.
- Minimalist.
- Modern.
- Technological.
- Independent.
- Refined.
- Professional.
- Timeless.

Positioning: An independent next-generation desktop operating system.

Do not introduce an official slogan or tagline. Use clear descriptive product language instead of marketing exaggerations.

The primary and only public presentation language of the repository, website, documentation and navigation is English. This requirement applies to project presentation; it must not remove the operating system's planned multilingual support.

## 4. Logo identity

The approved logo direction combines the Latin letter B with a birch tree, birch leaf, birch bark or another carefully abstracted birch-related element. The name originates from the founder's surname Berezovskyi (Березовський).

The logo must communicate technological identity rather than environmental branding. The primary mark must be a coherent hybrid symbol, not a generic letter with a decorative leaf attached. It should be distinctive, flat, vector-friendly, monochromatic, optically balanced and recognizable at small sizes (including 16 × 16 pixels). A mascot may be explored later as a secondary identity element, not as a replacement for the approved primary mark.

The final approved logo may be provided separately by the project owner. If the final artwork is not yet available, use a clean typographic B-nix OS wordmark as a temporary visual identity. Create the integration structure for the final logo without blocking other work. Do not present a temporary generated symbol as the approved official logo.

Once the final artwork is available, integrate it consistently across all project surfaces.

Prepare the following brand assets:

- Primary logo SVG.
- Monochrome black SVG.
- Monochrome white SVG.
- Horizontal logo lockup.
- Stacked logo lockup.
- Standalone brand mark.
- PNG exports in multiple resolutions.
- Favicon SVG and PNG.
- Application icon assets.
- Boot logo asset.
- GitHub banner.
- GitHub Social Preview, 1280 × 640.
- Open Graph website preview.
- Light and dark theme logo variants.

Use scalable vector artwork wherever possible. Ensure the logo remains recognizable at small sizes. Document clear space, minimum size and incorrect logo usage. Do not create false final assets when approved artwork is unavailable; document the pending exports instead.

## 5. Approved color palette: Silver Birch

Use the following official palette as the foundation:

| Token | Color |
|---|---|
| Carbon Black | `#0E1013` |
| Midnight Graphite | `#121316` |
| Graphite | `#2B2F36` |
| Birch Sage | `#AAB4A0` |
| Birch Mist | `#C7D0C2` |
| Silver White | `#F6F7F9` |
| Pure White | `#FFFFFF` |

The brand should primarily use neutral black, graphite, silver and white surfaces. Birch Sage and Birch Mist are restrained secondary accents. Do not make green the dominant color. Do not introduce purple as the default brand accent.

Both light and dark themes must feel equally intentional and premium. Create semantic design tokens for backgrounds, elevated surfaces, borders, primary text, secondary text, interactive states, accents, errors, warnings and success indicators. Adjust semantic foreground colors where required to satisfy accessible contrast ratios. Document all additional functional colors.

## 6. Typography and visual language

Use a modern, refined sans-serif typeface with a geometric character. Consider an appropriately licensed typeface such as Manrope or Inter. Select the one that best complements the final wordmark. Do not redistribute Apple's proprietary fonts or other restricted assets.

Typography must feature:

- Clear visual hierarchy.
- Carefully considered letter spacing.
- Consistent line heights.
- Generous whitespace.
- Readable technical content.
- Restrained font weights.
- Responsive typography.
- Consistent monospace styling for code.

Visual inspiration may come from Apple, Zen Browser, Linear, Asterinas and other professionally designed technology projects. Do not copy their proprietary logos, designs, marketing text or distinctive illustrations.

Avoid:

- Generic AI-generated landing page aesthetics.
- Excessive gradients.
- Neon effects.
- Unnecessary glassmorphism.
- Excessive cards and rounded boxes.
- Decorative animations without purpose.
- Emoji-heavy technical documentation.
- Large collections of colorful badges.
- Stock illustrations unrelated to the operating system.

Prioritize exceptional typography, product imagery, visual balance and thoughtful details.

## 7. Brand asset organization

Create a logical brand asset structure compatible with the existing repository.

Suggested structure:

```text
branding/
  logos/
  icons/
  banners/
  social/
  wallpapers/
  guidelines/
docs/
  BRANDING_SPEC.md
  BRANDING_STATUS.md
  BRAND_GUIDELINES.md
  DESIGN_SYSTEM.md
website/
  src/
  public/
  package.json
```

Adapt this structure if the repository already contains an appropriate organization. Maintain a single authoritative source for brand assets. Avoid unnecessary duplication and large generated binary files. Create a documented asset generation or export workflow where practical.

## 8. Professional README

Completely redesign the primary `README.md` as a premium product presentation combined with useful technical documentation.

The README should contain, in a logical order:

### Hero section

- Approved logo or temporary wordmark.
- Official B-nix OS name.
- Concise and accurate product description.
- Restrained technology and build status badges.
- Navigation links to the website, documentation, roadmap and releases.

### Project overview

Explain what B-nix OS is, why it exists and how its architecture differs from a Linux distribution. Clearly distinguish long-term ambitions from currently implemented functionality.

### Screenshots and demonstrations

Use actual screenshots captured from working B-nix OS builds whenever available. If the graphical environment is not yet functional, either omit screenshots or clearly label approved visual assets as design concepts. Never present design mockups as working operating system screenshots.

### Architecture

Provide a concise architecture overview. Include a readable architecture diagram using Mermaid or properly maintained vector illustrations. The diagram must reflect the actual implementation and identify planned components.

### Feature status

Distinguish implemented, in-progress, planned and blocked features. Derive status information from the repository, tests and development documentation. Never claim that support for GPU acceleration, applications, networking, Linux ABI, Windows compatibility or other components exists unless verified.

### Quick start

Provide the shortest verified path to building and running B-nix OS. Include prerequisites and actual tested commands. Explain the supported host operating systems and QEMU requirements.

### Development roadmap

Present a concise overview of the current development stage and major milestones. Link to the complete technical roadmap.

### Documentation and contribution

Link to relevant technical documents, contribution instructions, issue reporting and security reporting. Keep the main README visually refined and easy to scan. Do not turn it into a copy of the complete operating system specification.

## 9. GitHub repository infrastructure

Review and improve the repository's public infrastructure. Configure or create, where appropriate:

- Repository description.
- Relevant GitHub topics.
- Website link.
- Social Preview.
- Issue templates.
- Bug report templates.
- Feature request templates.
- Pull request template.
- CONTRIBUTING.md.
- SECURITY.md.
- CODE_OF_CONDUCT.md.
- CHANGELOG.md.
- Release documentation.
- Dependency update configuration.
- GitHub Discussions categories.
- Repository navigation and documentation links.

Use repository settings automation or the GitHub API when available and authorized. Do not falsely claim that repository-level settings were updated if the environment does not provide the necessary permissions.

Inspect the existing project license. Preserve the owner's existing licensing decision. If no project license has been selected, document that decision as pending instead of silently imposing a license.

Maintain `THIRD_PARTY_NOTICES.md` or an equivalent attribution mechanism for third-party libraries, fonts, artwork and other licensed components.

## 10. Official B-nix OS website

Create a complete, production-quality, multi-page static website suitable for GitHub Pages.

Preferred technical foundation:

- Astro.
- TypeScript.
- Reusable frontend components.
- Custom CSS.
- CSS variables and semantic design tokens.
- Minimal client-side JavaScript.
- Static generation.
- Local, appropriately licensed font assets.

Alternative technologies are acceptable if they provide a demonstrably better result and remain compatible with GitHub Pages. The website should be independent of a proprietary hosting service and should not require paid infrastructure.

Support the repository's GitHub Pages project subpath correctly. Do not assume that the project is deployed at a root domain.

## 11. Website pages

Implement the following pages.

### Home

Create a premium product introduction with the approved brand identity, concise description, actual development status, visual product presentation and clear navigation.

### Overview

Explain the operating system concept, independence, goals, supported architecture and current capabilities.

### Architecture

Present kernel architecture, memory management, process isolation, driver model, userspace, system services and the desktop environment. Clearly distinguish implemented and planned architecture.

### Downloads

Show published releases and available bootable images. Include version, release date, file format, supported architecture, file size and checksum when available.

If no downloadable release exists, clearly explain the current status and provide verified build instructions. Do not create fake download buttons or nonexistent release links.

### Documentation

Create a professional documentation hub with categorized navigation, readable code blocks, installation instructions, build instructions, development guides and troubleshooting.

Avoid maintaining contradictory duplicate documentation. Use repository documentation as an authoritative source wherever practical.

### Roadmap

Display current milestones, completed work and future goals. Use verified development status. Separate confirmed delivery milestones from long-term research ambitions.

### Release notes

Present the project's version history and meaningful changes. Integrate GitHub Releases where practical.

### System requirements

Describe verified QEMU configurations and hardware requirements. Do not invent real-hardware compatibility.

### About

Explain the project, its purpose, technical philosophy and the origin of the name. Do not invent team members, users, sponsors, contributors or company information.

### Community

Provide valid links to the repository, issues, discussions and contribution instructions. Do not create links to nonexistent social media communities.

### 404 page

Create a branded, accessible error page with useful navigation.

## 12. Website design requirements

Use the Silver Birch design system across all pages. Provide:

- Responsive desktop, tablet and mobile layouts.
- Light and dark themes.
- Automatic theme selection based on system preferences.
- A manual theme switch.
- Consistent navigation.
- Accessible menus.
- Clear typography.
- Responsive technical diagrams.
- High-quality code blocks.
- Copy-code functionality where appropriate.
- Documentation search if feasible.
- Subtle animations only when useful.
- Reduced-motion support.
- Proper keyboard navigation.
- Visible focus indicators.
- Semantic HTML.
- Accessible contrast.
- Optimized images.
- Metadata and social previews.
- Sitemap and robots configuration appropriate to deployment.

The website must look like a coherent product experience, not a collection of unrelated templates. Avoid unnecessary dependencies, trackers, advertising and third-party analytics. Do not introduce external services that require secrets or paid subscriptions without explicit authorization.

## 13. Documentation system

Preserve and improve existing technical documentation rather than replacing useful information. Maintain documentation covering:

- Architecture.
- Getting started.
- Build and development environment.
- Testing.
- Roadmap.
- Current status.
- Security.
- Hardware compatibility.
- Performance.
- System ABI.
- Contribution.
- Brand guidelines.
- Design system.
- Website development.

Keep the existing master operating system specification authoritative. The presentation task must not silently change previously approved kernel architecture or functional requirements.

Ensure technical documents use consistent headings, readable tables, valid relative links and clear code examples.

## 14. GitHub Actions and deployment

Inspect all existing workflows before creating new ones. Preserve operating system CI workflows.

Add or improve separate workflows for:

- Website build validation.
- Type checking and linting.
- Link validation.
- Documentation validation where practical.
- GitHub Pages deployment.
- Release asset verification.
- Build artifact publication where supported by the existing operating system build process.

Use least-privilege workflow permissions. Avoid exposing secrets to untrusted pull requests. Do not replace working kernel build pipelines with website-only workflows.

Configure deployment through GitHub Pages when repository permissions permit. The official website should be deployable automatically after relevant changes reach the designated deployment branch. Ensure website-only changes do not unnecessarily trigger expensive kernel builds.

## 15. Release and download infrastructure

Integrate the website with the project's real release process. Where supported, automate:

- Building verified ISO or disk images.
- Publishing release assets.
- Generating SHA-256 checksums.
- Publishing build metadata.
- Generating release notes from actual changes.
- Linking published artifacts on the download page.

Do not publish an untested or broken build as a stable release. Use clear experimental, development, alpha, beta and stable labels when appropriate. Do not invent a released version merely to make the website appear complete.

## 16. Testing and quality assurance

Before considering the task complete, perform actual verification. Required checks:

- Production website build succeeds.
- Type checking succeeds.
- Linting succeeds.
- Internal navigation links work.
- Website works under the GitHub Pages repository subpath.
- All intended pages render correctly.
- No missing logo, font or image assets (except explicitly pending final logo exports, which must not be referenced as if present).
- No horizontal overflow at mobile widths.
- Light and dark themes are readable.
- Theme preference persists appropriately.
- Keyboard navigation works.
- Buttons and links perform their advertised actions.
- No nonexistent downloads.
- No false feature claims.
- No broken README badges or images.
- No exposed secrets.
- Existing operating system build infrastructure remains intact.

Test layouts at approximately 390 px, 768 px, 1440 px and 1920 px. Use browser automation and screenshots where available.

Aim for excellent Lighthouse accessibility, performance, best practices and SEO results, preferably scores of 90 or higher under a documented test configuration. Treat these as optimization goals, not fabricated results. If a test cannot be executed, report the exact limitation.

## 17. Development stages

Work autonomously through the following stages:

1. Repository audit and coordination with existing development.
2. Brand asset structure and design system.
3. README and GitHub public presentation.
4. Website architecture and shared components.
5. Implementation of all website pages.
6. Integration with documentation and actual project status.
7. CI/CD and GitHub Pages deployment.
8. Responsive design, accessibility and visual refinement.
9. Automated testing and final verification.
10. Publication and final documentation.

Do not stop after creating a plan. Implement the actual changes. If a dependency or design approach fails, diagnose the cause and select a suitable alternative.

Do not leave unnecessary placeholder pages, nonfunctional controls or unfinished templates. The only intentionally pending visual element may be the final logo artwork if it has not yet been supplied.

## 18. Autonomous permissions and Git workflow

The project owner explicitly authorizes autonomous operation within the B-nix OS repository. You are authorized to:

- Execute necessary terminal commands.
- Install relevant development dependencies.
- Create and modify project files.
- Create branches.
- Create commits.
- Push changes to GitHub.
- Create and update pull requests.
- Review and resolve merge conflicts.
- Merge validated changes.
- Configure GitHub Actions.
- Configure supported repository settings.
- Configure GitHub Pages.
- Publish verified project website updates.
- Continue through successive implementation stages without requesting routine approval.

This authorization supersedes earlier project instructions requiring separate approval for ordinary push and merge operations within this repository. No separate owner approval is required for ordinary commits, pushes, pull requests or merges. Actual tool permissions, branch protection and required checks still apply.

Use professional Git workflows and meaningful commits. Synchronize with the latest repository state before integrating changes. Respect branch protection, required checks and repository permissions. Do not overwrite unrelated active development or destroy existing project history.

Maintain independence from the operating system development workflow by avoiding unnecessary modifications to kernel files. When kernel development is occurring concurrently, use an isolated branch or worktree, avoid changing its active working directory, and integrate against the latest remote state after validation. Preserve both sets of changes.

## 19. Accuracy and integrity

Never invent:

- Test results.
- Completed milestones.
- Working operating system features.
- Performance benchmarks.
- Hardware compatibility.
- User statistics.
- Release downloads.
- Team members.
- Sponsors.
- Screenshots of functionality that does not exist.

Clearly identify concept imagery and experimental functionality. Respect third-party licenses and preserve required copyright notices. Never present copied designs as original B-nix OS assets. All public-facing content must remain accurate as the operating system evolves.

## 20. Final deliverables

The completed task must provide:

- A professionally redesigned GitHub README.
- A consistent Silver Birch design system.
- Organized logo and brand asset directories.
- Brand guidelines.
- An operational multi-page official website.
- Responsive light and dark themes.
- A professional documentation hub.
- Repository contribution and security infrastructure.
- Functional GitHub Actions workflows.
- A GitHub Pages deployment when permissions allow.
- Verified release and download integration where releases exist.
- A documented process for integrating the final approved logo.
- A comprehensive implementation and verification report.

The final report must include:

- Created and modified files.
- Main design decisions.
- Website technology stack.
- Actual test commands and results.
- Git branches and commits.
- Push and merge results.
- GitHub Pages deployment URL if successfully deployed.
- Verified working features.
- Remaining limitations.
- Instructions for replacing the temporary wordmark with the final approved logo.

The end result must establish B-nix OS as a coherent, premium and professionally maintained independent operating system project.

**Begin by inspecting the current repository, then proceed with implementation autonomously. Keep the specification and branding status available in the repository for future sessions.**
