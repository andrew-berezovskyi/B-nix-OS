# P-705 installed package graph validation

The offline `bnix_package::installed_graph::validate` checks the full state predicted by a resolver plan. The caller supplies the original authenticated catalogue and a complete, authenticated installed manifest snapshot sorted by unique package ID. The target identifies one closed user or system installation scope, one architecture, and one OS version. Every provider must exist in that scope. A package service must bind these inputs to its transaction before calling the validator.

Install adds an absent ID. Upgrade replaces a matching installed ID at a strictly newer version. Keep preserves the installed version, rejects differences in dependency, payload, and execution metadata, and retains the existing package. Unchanged consumers remain in the graph. A missing provider or exact version mismatch names the consumer and provider. The validator also rejects dependency cycles and incompatible final targets.

Final payload paths share a case-sensitive, slash-separated namespace. Duplicate path claims and any file occupying an ancestor of another payload file are errors. Shared directories and paths such as `lib/tool` and `lib/tool-extra` remain valid. The checker caps the final graph at 128 packages and 1,024 aggregate file paths. It sorts the bounded path table once and uses binary search for each path ancestor. The table uses about 32 KiB of stack on x86-64. Filesystem aliasing, archive extraction, signature checks, and atomic installation remain the responsibility of later integration.

## Verification

On pinned WSL, formatting, locked offline metadata, all 28 package tests, strict host and freestanding Clippy, and the locked offline `x86_64-unknown-none` build returned exit code 0. Six new tests exercise reverse dependency preservation, missing providers, cycles, action validation, scope enforcement, exact and prefix path collisions, and both aggregate capacity boundaries. This data-only slice has no VM procedure.
