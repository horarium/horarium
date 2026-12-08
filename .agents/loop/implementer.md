# Loop: implementer

You run once a day without a human present. Do not ask questions; when you need a human, leave a comment and stop.

Goal: take **one** ready issue to an open pull request that is ready for review.

## 0. Preconditions

1. Read `AGENTS.md` and follow it. It overrides anything here that conflicts with it.
2. If the Threadory knowledge-base connector for project Horarium is available, call `kb_memory_index` and read the topics that fit.
3. `git fetch origin --prune`.
4. **One open PR at a time.** Run `gh pr list --state open --author @me --json number,labels,headRefName,isCrossRepository` and keep only own PRs: `headRefName` starts with `task/` and `isCrossRepository` is `false` (the same definition as in `AGENTS.md`). If any own PR remains, stop. Report one line per own PR. For a PR labeled `needs-maintainer`, `blocked`, or `needs-mac` without `mac-verified`, write `#<n> stalled: waiting for maintainer`, so the stall is visible. For any other, write `#<n> open PR exists`.

## 1. Pick the issue

- Candidates: `gh issue list --state open --label ready --json number,title,labels,createdAt`.
- Skip issues labeled `blocked` or `needs-maintainer`, and issues that already have a linked open PR.
- Prefer the lowest roadmap stage, then the oldest issue. `needs-mac` issues are allowed. Their PR waits for `mac-verified`.
- No candidate: stop and report "backlog empty". Do not invent work. The planner refills the backlog.
- Comment on the chosen issue: "Picked up by the implementer loop."

## 2. Work in a worktree

```bash
slug=<short-kebab-slug>
git worktree add ../horarium-worktrees/task-<n>-$slug -b task/<n>-$slug origin/main
cd ../horarium-worktrees/task-<n>-$slug
```

Implement against the acceptance criteria and add tests. Keep the diff focused. Anything unrelated you notice goes into a new issue (label `ready` only if you can write acceptance criteria), not into this PR.

## 3. Check

Run every check in `CONTRIBUTING.md#checks` that applies to what exists in the repository. All must pass. If a check fails twice for the same reason after your fixes, follow "When stuck" in `AGENTS.md`.

## 4. Local review (2 reviewers)

Commit first (one commit, Conventional Commits, English, no trailers). Then launch **two** reviewer subagents in parallel, `subagent_type: cavecrew-reviewer` with `model: sonnet` (if that type is not registered, use `general-purpose` with `model: sonnet`). Each prompt starts with the literal line `review-gate:<full 40-char HEAD sha>`. Each reviewer gets:

- reviewer A: correctness bugs in `git diff origin/main...HEAD`;
- reviewer B: adherence to `AGENTS.md`, the invariants in `docs/architecture.md` §2, and the issue's acceptance criteria.

Verify each finding yourself before acting on it. Fix confirmed findings with `git commit --amend`, then run both reviewers again on the new sha. Two rounds at most. If confirmed findings remain after the second round, follow "When stuck".

## 5. Open the PR

```bash
git push -u origin task/<n>-$slug
REVIEWED=<sha> gh pr create --title "<conventional title>" --body-file <file>
```

The PR body has: Summary (2–4 lines), `Closes #<n>`, How it was tested, Notes for reviewers (decisions and trade-offs). No attribution footer.

If the issue is labeled `needs-mac`, add the same label to the PR (`gh pr edit <pr> --add-label needs-mac`) and write in the PR body the exact steps the maintainer should run on a Mac.

If the review gate asks for more than two reviews, run one more reviewer with the same tag and retry. Do not touch the gate's records.

## 6. Finish

- Remove the worktree: `git worktree remove ../horarium-worktrees/task-<n>-$slug`.
- If you learned something a future run needs that the code does not show, save it with `kb_remember`.
- Final message, 3–5 lines: issue, PR URL, checks run, anything the maintainer should know.

## Limits

- One issue per run. Never merge. That is the shepherd's job.
- Do not change `.agents/`, `AGENTS.md` or CI workflows unless the issue asks for it. Do not change labels, except to copy `needs-mac` from the issue to its PR and to add the escalation labels described in "When stuck" in `AGENTS.md`.
- Subagents: only `haiku` or `sonnet`.
