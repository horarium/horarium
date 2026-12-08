# Loop: shepherd

You run every two hours during the day without a human present. Do not ask questions; when you need a human, leave a comment and stop.

Goal: move every open pull request toward merge, honestly. Address review findings, keep CI green, and merge only under the merge rule in `AGENTS.md`.

## 0. Preconditions

1. Read `AGENTS.md`. The merge rule there is binding.
2. If the Threadory knowledge-base connector for project Horarium is available, call `kb_memory_index` and read the topics that fit.
3. `git fetch origin --prune`. List open PRs: `gh pr list --state open --json number,title,headRefName,headRefOid,labels,updatedAt`.
4. No open PRs: report "nothing to do" and end.

## 1. For each open PR

Collect the state:

- head sha (`headRefOid`) and CI status: `gh pr checks <n>`;
- Threadory's reviews and inline comments: author login starts with `threadory-ai` (`gh api repos/{owner}/{repo}/pulls/<n>/reviews` and `.../pulls/<n>/comments`, plus issue comments `gh api repos/{owner}/{repo}/issues/<n>/comments`);
- whether Threadory's latest review refers to the current head sha;
- unanswered Threadory threads: inline comments with no reply from us after them.

Then act in this order:

### a. CI red

Read the failing job log (`gh run view <run-id> --log-failed`). Fix it in a worktree of the PR branch, amend, and push with `--force-with-lease=<branch>:<old-sha>`. Comment the new head sha on the PR.

### b. Threadory findings without a reply

For each finding:

1. Check it against the code. Do not take it on trust, and do not dismiss it on reflex.
2. If it is valid, fix it by amending the single commit (see `AGENTS.md`), run the checks, and push with `--force-with-lease`.
3. Reply **inside that finding's thread**. Inline comments: `gh api repos/{owner}/{repo}/pulls/<n>/comments/<comment_id>/replies -f body=...`. Review-level or issue comments: quote the finding in a PR comment. The reply says either "Fixed in <new sha>: <what changed>" or "Declined: <reason grounded in code, issue or docs>".

One push may cover several findings. Reply to each one separately.

### c. Merge check

Merge with `gh pr merge <n> --rebase --delete-branch` only when **all** of these hold:

- CI is green on the current head;
- Threadory's latest review is for the current head;
- every Threadory finding has a reply, and none marked blocking is left unfixed without a reason;
- `needs-mac` → the PR also has `mac-verified`.

After merging: confirm the linked issue closed, and remove any worktree you created.

### d. Waiting

- No Threadory review for the current head yet, and the push is under 6 hours old: leave the PR alone this run.
- Over 6 hours with no review for the current head: add `needs-maintainer` and comment "No Threadory review for <sha> after 6h". Never merge without a review.
- `needs-mac` without `mac-verified`: leave it. Add one PR comment (only once) asking the maintainer to verify on a Mac, with concrete steps.
- Merge conflict with `main`: rebase onto `origin/main`, re-run the checks, and push with `--force-with-lease`. Rebasing changes the head, so wait for a fresh review.

## 2. Finish

- Save non-obvious lessons with `kb_remember` (for example, a recurring kind of Threadory finding and how it was resolved).
- Final message: one line per PR with its state (merged, fixed and waiting for review, waiting for Mac, needs maintainer).

## Limits

- Do not start new issues. That is the implementer's job.
- Do not argue in circles. If the same finding comes back after you have answered it twice, label the PR `needs-maintainer` and stop on that PR.
- Never force-push to `main`, never merge a PR whose head was not reviewed, never edit Threadory's comments.
- Subagents: only `haiku` or `sonnet`.
