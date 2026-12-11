# Contributing to Horarium

Thanks for your interest. Horarium is early, so the most useful contributions right now are:

- **App and site profiles** for the catalog. They need no Rust knowledge.
- **Bug reports and design feedback** on the [architecture](docs/architecture.md) and the [roadmap](docs/roadmap.md).
- **Code** for issues labeled `ready`.

## Ground rules

- English everywhere: code, docs, commits, issues.
- Read [`docs/architecture.md`](docs/architecture.md) §2. The invariants I1–I8 are not up for casual change. Changing one needs an [ADR](docs/adr/).
- Never include real activity data, real customer names or screenshots in issues, fixtures or examples. Make synthetic ones.
- Be kind. See the [Code of Conduct](CODE_OF_CONDUCT.md).

## Workflow

1. Find or open an issue. For anything non-trivial, agree on the approach in the issue first.
2. Branch from `main`: `task/<issue>-<slug>`.
3. Keep the pull request to **one commit** and one concern. Fold review fixes into that commit (`git commit --amend`) and push with `--force-with-lease`.
4. Commit messages follow [Conventional Commits](https://www.conventionalcommits.org/): `feat(catalog): add Zed profile`.
5. Open the PR with `Closes #<issue>`. CI and an automated review by Threadory run on every PR. Reply to each review finding in its thread.

Changes that touch macOS permissions, the collector or real-app behavior get the `needs-mac` label. A maintainer verifies them on a Mac before merge.

## Changelog

A change needs an entry in [`CHANGELOG.md`](CHANGELOG.md) when it alters user-visible behavior (including what the catalog recognizes), a data format, or the CLI or MCP surface. Internal refactors, CI changes and docs-only changes need none. Add the entry under `Unreleased`, in the same pull request, below one of the Keep a Changelog headings (`Added`, `Changed`, `Deprecated`, `Removed`, `Fixed`, `Security`), creating the heading if it is missing. Say what changes for the user, not how the code changed. For example:

```markdown
### Added

- `horarium status` shows whether recording is on or paused.
```

## Checks

These are the checks CI runs. Run them before opening a pull request:

```bash
# Rust: CI runs these on Linux and on macOS
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --package horarium-catalog --test catalog_examples
cargo test --locked --workspace

# Desktop app: its own workspace, needs macOS (CI runs these only there)
cargo fmt --manifest-path apps/desktop/src-tauri/Cargo.toml --check
cargo clippy --locked --manifest-path apps/desktop/src-tauri/Cargo.toml --all-targets -- -D warnings
cargo build --locked --manifest-path apps/desktop/src-tauri/Cargo.toml
cargo test --locked --manifest-path apps/desktop/src-tauri/Cargo.toml

# Dependency policy (deny.toml)
cargo deny check
cargo deny --manifest-path apps/desktop/src-tauri/Cargo.toml --target aarch64-apple-darwin --config deny.toml check

# UI: Node.js at the version in apps/desktop/ui/.nvmrc
(cd apps/desktop/ui && npm ci && npm run lint && npm run typecheck && npm test && npm run build)

# Markdown links
lychee --offline --no-progress --include-fragments --exclude-path node_modules '**/*.md'
```

`rustup` picks up the toolchain pinned in `rust-toolchain.toml`. Install the other two tools with `cargo install --locked cargo-deny@0.22.3` and as described in the [lychee README](https://github.com/lycheeverse/lychee#installation). A change that adds a new kind of check adds it to CI and to this list together.

## Adding an app or site profile

Profiles live in `catalog/apps/` and `catalog/sites/` as YAML. Each one must carry `examples`, which run as tests. The format is introduced in [architecture §6](docs/architecture.md#6-app-and-site-catalog) and defined in [ADR-0009](docs/adr/0009-catalog-profile-format.md). Editors can validate against [`catalog/schema.json`](catalog/schema.json). To run the examples of every profile:

```bash
cargo test --locked --package horarium-catalog --test catalog_examples
```

## Licensing

By contributing, you agree that your contribution is licensed under the [Apache License 2.0](LICENSE), as stated in section 5 of the license.
