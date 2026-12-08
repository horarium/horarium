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

## Checks

Run what applies to the parts of the repository that exist:

```bash
# Rust
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# Catalog profiles (once the tool exists)
cargo run -p horarium-cli -- catalog test

# Desktop UI (once it exists)
npm --prefix apps/desktop ci
npm --prefix apps/desktop run lint
npm --prefix apps/desktop test
```

CI runs the same commands on Linux. A macOS job builds the collector.

## Adding an app or site profile

Profiles live in `catalog/apps/` and `catalog/sites/` as YAML. Each one must carry `examples`, which run as tests. The format is described in [architecture §6](docs/architecture.md#6-app-and-site-catalog). The full profile guide comes with the catalog loader in Stage 2.

## Licensing

By contributing, you agree that your contribution is licensed under the [Apache License 2.0](LICENSE), as stated in section 5 of the license.
