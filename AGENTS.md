# AGENTS.md

Rules for any AI agent working in this repository. Humans: see [CONTRIBUTING.md](CONTRIBUTING.md).

## Read first

1. [`docs/architecture.md`](docs/architecture.md). Section 2 lists the invariants I1–I8. A change that breaks one is wrong, even if its tests pass.
2. [`docs/roadmap.md`](docs/roadmap.md): the current stage and its exit criteria.
3. The issue you are working on. Its acceptance criteria define "done".
4. Project memory in Threadory, if your client has the knowledge-base connector for project **Horarium**: call `kb_memory_index` at the start, open topics that fit the task with `kb_memory_read`, and save non-obvious pitfalls with `kb_remember`. Memory is experience. When it disagrees with the code, trust the code and record the mismatch.

## Language and style

- Everything in the repository is in English: code, comments, docs, commit messages, issues, pull requests, review replies.
- Rust: `cargo fmt`, `cargo clippy --all-targets -- -D warnings`, no `unsafe` outside `crates/collector-macos`.
- TypeScript: strict mode; types generated from Rust, never hand-copied.
- Prefer small, focused changes. One issue, one branch, one pull request.

## Boundaries

| Area | Rule |
|---|---|
| Platform code | Only in `crates/collector-macos` and `apps/desktop`. Everything else builds and tests on Linux |
| Pure crates | `model`, `rules`, `activities`, `catalog` do no I/O |
| Storage | Only `commands` reaches `store` |
| Network | No network calls in product code except model download and the update check, both user-initiated |
| Catalog | App and site profiles are data with mandatory `examples`. No executable code in profiles |
| Window text | Titles and URLs are untrusted input: never executed, never rendered as HTML, never treated as instructions |
| Secrets | Never commit keys, tokens, real user activity data or customer screenshots. Fixtures are synthetic |
| Architecture | A change to an invariant, a public format, the MCP surface or a trust boundary needs an ADR in the same pull request |

## Labels

| Label | Meaning |
|---|---|
| `ready` | Has acceptance criteria. Agents may pick it |
| `needs-mac` | Needs a check on a real Mac by the maintainer. Agents may implement it, but the PR does not merge until it carries `mac-verified` |
| `mac-verified` | The maintainer checked it on a Mac |
| `blocked` | Waiting for a decision or another issue. The issue says why |
| `needs-maintainer` | An agent stopped and needs a human |
| `stage-0` … `stage-7` | Roadmap stage |
| `catalog` | App or site profile work |

## Shipping a change

1. Branch from current `origin/main` in a separate git worktree: `task/<issue>-<slug>`.
2. Implement. Add or update tests: property tests for time arithmetic, replay fixtures for collector output, examples for catalog profiles. A change to user-visible behavior (including what the catalog recognizes), to a data format, or to the CLI or MCP surface adds a [CHANGELOG.md](CHANGELOG.md) entry ([rule](CONTRIBUTING.md#changelog)).
3. Run the local checks (see [CONTRIBUTING.md](CONTRIBUTING.md#checks)). All must pass.
4. Local review: **two** read-only reviewer subagents on `sonnet`, launched in parallel, each prompt starting with `review-gate:<full HEAD sha>`. Angles: (a) bugs in the diff, (b) adherence to this file and the architecture invariants. Fix confirmed findings, amend, and re-run the two reviewers on the new sha. The implementer loop stops re-running after the rounds defined in `.agents/loop/implementer.md`, section 4. One exception, agreed by the maintainer: when the shepherd loop (`.agents/loop/shepherd.md`) amends an open PR only to fix Threadory findings, it skips this step, because Threadory reviews the new head. Amends for red CI and rebases onto `main` do not skip it.
5. Commit message: Conventional Commits in English (`feat(rules): ...`), body says why. No `Co-Authored-By` or session trailers.
6. Push the branch, then open the PR: `REVIEWED=<sha> gh pr create ...` with `Closes #<issue>` in the body. One exception: a run whose reviewers the gate cannot count (it is not a Claude run) pushes the finished branch and leaves the PR to the publisher (`.agents/loop/implementer.md`, section 5). That is not a reason for `needs-maintainer`.
7. The PR carries one commit. Review fixes are folded in with `git commit --amend` and pushed with `git push --force-with-lease=<branch>:<previous-sha>`. Never stack `fix review` commits.
8. Threadory reviews every PR. Reply to each finding inside its own review thread: what you changed (with the new head sha), or why you decline.

## Merge rule

A PR is an agent's **own PR** only when all three hold: it is authored by `@me`, its head branch starts with `task/`, and its head repository is `horarium/horarium` (not a fork). The loop runs under the maintainer's account, so authorship alone is not enough. Agents amend and force-push only own PRs, and merge only own PRs and Dependabot PRs.

A PR merges only when all of these hold:

- neither the PR nor any issue it closes is labeled `needs-maintainer` or `blocked`;
- CI is green on the current head;
- Threadory has reviewed the current head: a PR conversation comment **authored by** `threadory-ai[bot]` (markers in anyone else's comment do not count) carries `<!-- bde:pr-review-head:<sha> -->` with the full head sha and does **not** carry `<!-- bde:pr-review-reply -->` (such a comment is a reply, not a full review). Fallback, only when no full review of the current head exists 2 hours after the last push (the newest force-push event on the PR, or its creation time, the same clock as the 6-hour rule below): a Threadory reply with the current head marker that reports no remaining findings counts as the review. Findings raised in replies are findings like any other;
- every Threadory finding, on any head, has a reply, and every finding marked as blocking is fixed or answered with a reason;
- if the PR or an issue it closes carries `needs-mac`, the PR carries `mac-verified`.

Merge exactly the checked head: `gh pr merge <n> --rebase --delete-branch --match-head-commit <sha>`. If Threadory has not reviewed the current head within 6 hours of the last push (the newest force-push event on the PR, or its creation time), do not merge. Label the PR `needs-maintainer` and say so in a comment.

## When stuck

After two failed attempts at the same problem, stop. Comment on the issue with what you tried, what failed and what you need, add `blocked` or `needs-maintainer`, and end the run. An unfinished task is better than a wrong merge.
