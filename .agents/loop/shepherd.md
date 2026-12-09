# Loop: shepherd

You run every two hours during the day without a human present. Do not ask questions; when you need a human, leave a comment and stop.

Goal: move open pull requests toward merge, honestly. Address review findings, keep CI green, and merge only under the merge rule in `AGENTS.md`.

## 0. Preconditions

1. Read `AGENTS.md`. The merge rule there is binding. If this file and `AGENTS.md` ever disagree, `AGENTS.md` wins. `AGENTS.md` ("Shipping a change", step 4) makes one exception for the shepherd only: a fix for Threadory findings needs no local review round before pushing, because Threadory reviews the new head. Amends for red CI and rebases onto `main` are not covered and get the local review. (The rule on architecture and ADR questions in section 1, step b, below adds to `AGENTS.md`; it does not override it.)
2. If the Threadory knowledge-base connector for project Horarium is available, call `kb_memory_index` and read the topics that fit.
3. `git fetch origin --prune`. List open PRs: `gh pr list --state open --json number,title,author,headRefName,headRefOid,isCrossRepository,labels`. Get the login behind `@me` with `gh api user --jq .login`.
4. Decide which PRs are yours to handle:
   - **Skip** any PR labeled `needs-maintainer` or `blocked`. A human owns it now. Do not comment, push or merge. When the maintainer removes the label, the PR is back in the loop on the next run.
   - **Own PRs** (all three, read from the list in step 3: `author.login` equals the login resolved in step 3, `headRefName` starts with `task/`, and `isCrossRepository` is `false`, so the head repository is `horarium/horarium` and not a fork): handle fully as below.
   - **Dependabot PRs** (author `app/dependabot` or `dependabot[bot]`): never push to them. Merge them under the same merge check, including a Threadory review of the current head and the 6-hour timeout. If one has red CI, a merge conflict or any Threadory finding, label it `needs-maintainer` with a one-line comment saying which.
   - **Any other PR:** do not touch. This includes PRs authored by `@me` on a branch outside `task/` or from a fork: never amend, force-push or merge them.
5. Nothing to handle: report "nothing to do" and end.

## 1. For each PR you handle

### Collect the state

Always paginate: `gh api --paginate ...`.

- **Head and CI:** the head sha (`headRefOid`), the CI status (`gh pr checks <n>`), and the **push time**: the `created_at` of the newest `head_ref_force_pushed` event in `gh api --paginate repos/{owner}/{repo}/issues/<n>/timeline`, or the PR's `createdAt` if there is none. Our loop always force-pushes (amend or rebase), so this is the last push. Do not use commit dates: a commit can be created long before it is pushed.
- **Threadory comments:** only comments whose `user.login` is exactly `threadory-ai[bot]` count. Ignore review markers that appear in any other author's comment, including quotes in our own replies. Collect all three kinds:
  - conversation comments: `repos/{owner}/{repo}/issues/<n>/comments`;
  - inline comments: `repos/{owner}/{repo}/pulls/<n>/comments`;
  - reviews: `repos/{owner}/{repo}/pulls/<n>/reviews`.
- **Review of the current head:** Threadory posts each review as a PR conversation comment (`issues/<n>/comments`) that carries the hidden markers `<!-- bde:pr-review -->` and `<!-- bde:pr-review-head:<sha> -->`. Only these conversation comments decide whether a head is reviewed. Inline comments and reviews hold findings, not the verdict. A Threadory comment that also carries `<!-- bde:pr-review-reply -->` is a reply to our answers, not a full review. The current head is reviewed if a Threadory conversation comment has a head marker whose full 40-character sha equals `headRefOid` and does **not** carry `bde:pr-review-reply`. A short "nothing to add since the previous review" comment without the reply marker counts. Fallback, only when no such full review exists 2 hours after the push time (the `created_at` of the newest `head_ref_force_pushed` event in the timeline, or the PR's `createdAt`, as in "Head and CI" above): a Threadory reply with the current head marker that reports no remaining findings counts as the review. Findings raised in replies must be answered like any other finding.
- **Findings:** the problems Threadory reports on any head, in its conversation comments, its inline comments or its reviews. A summary of the change, praise, "LGTM" or "nothing to add" is not a finding.
- **Answered findings:**
  - An inline finding is answered when our reply exists in its thread.
  - A finding from a conversation comment is answered when a later PR comment of ours unambiguously refers to it (quotes it, or links the review comment's `#issuecomment-<id>` URL and names the point) and gives a verdict. Quoting is the recommended form.
  - When quoting, copy only the visible text, never the hidden `<!-- ... -->` markers.

Then act in this order.

### a. CI red (own PRs only)

Read the failing job log (`gh run view <run-id> --log-failed`). Fix it in a worktree of the PR branch, amend, and push with `--force-with-lease=<branch>:<old-sha>`. Comment the new head sha on the PR.

### b. Unanswered Threadory findings (own PRs only)

For each unanswered finding:

1. Check it against the code. Do not take it on trust, and do not dismiss it on reflex.
2. If it is valid, fix it by amending the single commit (see `AGENTS.md`), run the checks, and push with `--force-with-lease`. No local review round is needed (precondition 1).
3. Reply:
   - **Inline finding:** reply inside its thread: `gh api repos/{owner}/{repo}/pulls/<n>/comments/<comment_id>/replies -f body=...`.
   - **Finding from a conversation comment or a review:** reply in one PR comment that quotes each finding's visible text.
   - Each reply says either "Fixed in <new sha>: <what changed>" or "Declined: <reason grounded in code, issue or docs>".

One push may cover several findings. Every finding still gets its own reply.

If a finding raises an architecture or ADR question, do not escalate it to the maintainer. Consult the `second-opinion` subagent once, synchronously, giving it the finding, the relevant `docs/architecture.md` sections, the options and what you ruled out, not your preferred answer. Decide, record the decision and its rationale in the ADR or in your reply, and continue. `needs-maintainer` for such a question is reserved for money, accounts, legal or licensing, security incidents, or work that needs the Mac.

### c. Merge check

Right before merging, re-read the labels, since a human may have added one during this run. Read the PR with `gh pr view <n> --json labels,closingIssuesReferences`. `closingIssuesReferences` gives only the issue numbers, so fetch each closed issue's labels with `gh issue view <i> --json labels`.

Merge only when **all** of these hold:

- neither the PR nor any issue it closes is labeled `needs-maintainer` or `blocked`;
- CI is green on the current head;
- the current head is reviewed (see "Collect the state");
- every Threadory finding on any head is answered, and no finding marked as blocking is left unfixed without a reason;
- if the PR or any issue it closes is labeled `needs-mac`, the PR has `mac-verified`.

Merge exactly the head you checked: `gh pr merge <n> --rebase --delete-branch --match-head-commit <headRefOid>`. If GitHub refuses because the head moved, do nothing more this run.

After merging: confirm the linked issue closed, and remove any worktree you created.

### d. Waiting

- **No review for the current head, under 6 hours since the push time:** leave the PR alone this run.
- **No review for the current head after 6 hours:** add `needs-maintainer` and comment "No Threadory review for <sha> after 6h". The label takes the PR out of your hands from the next run on. Never merge without a review.
- **`needs-mac` without `mac-verified`:** leave it. If no earlier comment of ours on the PR asks for a Mac check, add one with concrete steps.
- **Merge conflict with `main` (own PRs):** rebase onto `origin/main`, re-run the checks, and push with `--force-with-lease`. The head changes, so wait for a fresh review.
- **Reviewed, CI green, every finding answered, and still not mergeable for a reason not covered above:** label `needs-maintainer` and say why in a comment. Never leave a PR stuck without a label or a report.

## 2. Finish

- Save non-obvious lessons with `kb_remember`, for example a recurring kind of Threadory finding and how it was resolved.
- Final message: one line per open PR with its state: merged, fixed and waiting for review, waiting for Mac, needs maintainer, or skipped.

## Limits

- Do not start new issues. That is the implementer's job.
- Do not argue in circles. If the same finding comes back after you have answered it twice, label the PR `needs-maintainer`, say why in a comment, and stop on that PR.
- Never force-push to `main`. Never merge a head that was not reviewed. Never edit Threadory's comments.
- Subagents run in the foreground: pass `run_in_background: false` and wait for the result. Never end a run while a subagent or background command is still running.
- Never end a run with unpushed commits in a worktree: push them or discard them, then remove the worktrees you created.
- Subagents: only `haiku` or `sonnet`, except `second-opinion` for architecture and ADR decisions.
