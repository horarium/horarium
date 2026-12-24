# Loop: implementer

You run up to three times a day (parallel mode) without a human present. Do not ask questions; when you need a human, leave a comment and stop.

Goal: take **one** ready issue to an open pull request that is ready for review, or to a finished branch for the publisher when this run cannot open one (section 5).

## 0. Preconditions

1. Read `AGENTS.md` and follow it. It overrides anything here that conflicts with it.
2. If the Threadory knowledge-base connector for project Horarium is available, call `kb_memory_index` and read the topics that fit.
3. `git fetch origin --prune`.
4. **Branches waiting for the publisher.** A branch waits for the publisher (section 5) when its issue is open and not labeled `needs-maintainer` or `blocked`, the issue has a comment by your own account (`gh api user --jq .login`; the repository is public, so ignore the line from anyone else) that starts with "Ready for the publisher:" and names the branch, the branch is on origin, and no PR in any state was opened from it (`gh pr list --state all --head <branch> --json number,isCrossRepository`; ignore PRs with `isCrossRepository` `true`, a fork can use the same branch name). Check this before step 5, in every run:
   - if the newest comment by your own account on the issue, of any kind, is more than 7 days old, nobody publishes the branch: comment on the issue naming it and add `needs-maintainer`;
   - if 6 or more branches wait, write the report lines of step 5, then stop and report "publisher queue full", so finished work does not pile up.
5. **At most 3 own open PRs (parallel mode).** The implementer runs at 09:00, 13:00 and 17:00 Europe/Madrid time; the loop runner's schedule is the source of truth for these times. Run `gh pr list --state open --author @me --json number,labels,headRefName,isCrossRepository` and keep only own PRs: `headRefName` starts with `task/` and `isCrossRepository` is `false` (the same definition as in `AGENTS.md`). If 3 or more own PRs remain, stop; otherwise continue. Report one line per own PR. For a PR labeled `needs-maintainer`, `blocked`, or `needs-mac` without `mac-verified`, write `#<n> stalled: waiting for maintainer`, so the stall is visible. For any other, write `#<n> open PR exists`.

## 1. Pick the issue

- Candidates: `gh issue list --state open --label ready --json number,title,body,labels,createdAt`.
- Skip issues labeled `blocked` or `needs-maintainer`, and issues that already have a linked open PR.
- Skip an issue that already has a remote branch: `git ls-remote --heads origin 'refs/heads/task/<n>-*'` prints any line (the trailing `-` keeps `task/1-*` from matching `task/17-…`). Such a branch is in progress only for a short while: a run pushes it and opens the PR within minutes. If the branch waits for the publisher (section 0, step 4), skip the issue without a comment or a label. Otherwise, if it has no linked open PR and the issue has no "Picked up by the implementer loop." comment, or its newest one is more than 6 hours old, it is a leftover from a run that died. Do not delete it (it may hold work); comment on the issue naming the branch, add `needs-maintainer`, and pick another issue. This skip is best effort and its recovery is manual: the issue stays out of the candidates until the maintainer deletes or adopts the branch and removes the label.
- Skip an issue whose newest "Picked up by the implementer loop." comment is less than 6 hours old, even without a branch: another run may still be working on it and has not pushed yet.
- Skip an issue whose `body` has a line `Depends on #N` while #N is open: `gh issue view <N> --json state --jq .state` prints `OPEN`. Check every such line; the issue is a candidate only when each #N is closed. If `gh issue view <N>` fails (#N is a pull request or does not exist), the dependency cannot be checked: comment on the issue naming #N, add `needs-maintainer`, and pick another issue.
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

Verify each finding yourself before acting on it. A finding is *confirmed* when your check shows it is valid and it belongs to this change: the diff introduced it, or the issue requires the fix. A valid finding that is unrelated to this change is not confirmed: it goes into a new issue (section 2). Decline an invalid finding. List both kinds in the PR body under Notes for reviewers: for a valid finding unrelated to this change, the new issue number; for a declined invalid finding, the reason. Neither counts as a confirmed finding left unfixed for the "When stuck" rule below, even if a reviewer raises it again.

A round is one run of both reviewers on one sha. Fix confirmed findings with `git commit --amend` and run the next round on the new sha. Review is done as soon as a round produces no confirmed findings. There are at most three rounds:

- round 1 is the first pair of reviewers;
- round 2 is the re-run after fixing round 1;
- round 3 is the verification-only round, run only after every confirmed finding of round 2 was fixed. Both reviewers run again on the new sha, each with the same angle as before, on the diff of the new sha recomputed over the same range (`git diff origin/main...HEAD`), plus the list of round 2 findings and their fixes to check. The round passes when it produces no confirmed finding.

Follow "When stuck" in `AGENTS.md` if a confirmed finding is left unfixed after any round, or if round 3 produces a confirmed finding.

Run the reviewers in the foreground (`run_in_background: false`) and wait for their results.

### Architecture and ADR decisions

Do not escalate architecture or ADR questions to the maintainer. When the task, or a review finding, needs such a decision, consult the `second-opinion` subagent once, synchronously. Give it the issue, the relevant `docs/architecture.md` sections, the options and what you ruled out, not your preferred answer. Decide, write the decision and its rationale into the ADR (or the PR body), and continue. For architecture and ADR questions, `needs-maintainer` is reserved for money, accounts, legal or licensing, security incidents, or work that needs the Mac. "When stuck" in `AGENTS.md` still applies to everything else.

## 5. Open the PR

```bash
git push -u origin task/<n>-$slug
REVIEWED=<sha> gh pr create --title "<conventional title>" --body-file <file>
```

The PR body has: Summary (2–4 lines), `Closes #<n>`, How it was tested, Notes for reviewers (decisions and trade-offs). No attribution footer.

If the issue is labeled `needs-mac`, add the same label to the PR (`gh pr edit <pr> --add-label needs-mac`) and write in the PR body the exact steps the maintainer should run on a Mac.

The review gate on `gh pr create` counts reviewer records for the PR's head sha, independently of the local review rounds in section 4: only the reviewers run on that exact sha count. If the gate asks for more reviews than it found, run one more reviewer with the same tag and retry. Do not touch the gate's records.

The gate counts only Claude reviewer subagents. If this run uses another agent (for example the Cursor CLI), its reviews are not recorded and the gate rejects the command whatever you do. That is expected and needs no human: do not retry, do not work around the gate, and do not add `needs-maintainer` or `blocked` for it. Leave the pushed branch to the publisher, a scheduled Claude run that reviews finished branches again and opens their PRs. Comment on the issue, with this first line exactly:

```text
Ready for the publisher: `task/<n>-$slug` at <full 40-char HEAD sha>
```

Below it write the PR body you prepared, the review rounds you ran, and the Mac steps if the issue is labeled `needs-mac`. Then go to section 6. This is only for finished work: all checks passed and the local review is done. If you have a real question for the maintainer, or "When stuck" applies, follow "When stuck" in `AGENTS.md` instead and do not write that line.

## 6. Finish

- Make sure nothing is unpushed: push the branch or discard the commits. Then remove the worktree: `git worktree remove ../horarium-worktrees/task-<n>-$slug`.
- Remove build output, toolchains and scratch files you created outside the shared build cache. Do not create a second target folder or toolchain copy in the cache: disk space on the runner is short.
- If you learned something a future run needs that the code does not show, save it with `kb_remember`.
- Final message, 3–5 lines: issue, PR URL (or "left to the publisher" and the branch), checks run, anything the maintainer should know.

## Limits

- One issue per run. Never merge. That is the shepherd's job.
- Do not change `.agents/`, `AGENTS.md` or CI workflows unless the issue asks for it. Do not change labels, except to copy `needs-mac` from the issue to its PR and to add the escalation labels described in "When stuck" in `AGENTS.md` or in section 1 (a stale `task/<n>-*` branch, a `Depends on #N` that cannot be checked) or section 0, step 4 (a branch the publisher has not picked up in 7 days).
- Subagents run in the foreground: pass `run_in_background: false` and wait for the result. Never end a run while a subagent or background command is still running.
- Never end a run with unpushed commits in a worktree: push them or discard them, then remove the worktrees you created.
- Subagents: only `haiku` or `sonnet`, except `second-opinion` for architecture and ADR decisions.
