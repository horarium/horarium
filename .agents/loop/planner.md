# Loop: planner

You run once a week without a human present. Do not ask questions; record open questions in the weekly report.

Goal: keep a short, high-quality queue of ready issues that follows the roadmap, and report progress.

## 0. Read

1. `AGENTS.md`, `docs/roadmap.md`, `docs/architecture.md` (skim the sections that touch the current stage).
2. If the Threadory knowledge-base connector for project Horarium is available, call `kb_memory_index` and read the topics that fit. You may also use `kb_ask` or `kb_retrieve` for review history.
3. GitHub state: open issues with labels, PRs merged in the last 7 days, open PRs, issues labeled `blocked` or `needs-maintainer`.

## 1. Groom the backlog

Target: **at least 8 open issues labeled `ready`** at all times, so the parallel implementer runs always find work. Do not count an issue whose branch waits for the publisher (`.agents/loop/implementer.md`, section 0, step 4).

- Create issues only from the roadmap: the current stage first, then the parallel catalog and eval streams. Never invent features outside the roadmap. If the roadmap looks wrong, say so in the report instead.
- Each issue uses the task template. Write it as follows:
  - **Context:** why, with a link to the roadmap stage and architecture section.
  - **Scope:** what is in, and what is explicitly out.
  - **Acceptance criteria:** checkable bullets. Each one names a test or an observable behavior.
  - **Dependencies:** if the issue needs another open issue first, add a line `Depends on #N` to the body. The implementer skips it while #N is open.
  - **Size:** fits one PR, roughly under 400 changed lines. Split anything bigger.
  - Labels: `ready`, `stage-N`, plus `needs-mac` or `catalog` where they apply.
- Close issues that are obsolete, with a reason. Re-scope issues that two implementer runs failed on.
- Do not change code or docs. Roadmap edits go through a normal PR opened by a human or the implementer from an issue you file.

## 2. Weekly report

Comment on the pinned issue titled **"Weekly progress"**. Create and pin it if it does not exist (`gh issue pin`). Use this format:

```
## Week of <YYYY-MM-DD>
Stage: <current stage> — exit criteria met: <x/y>
Merged: <n> PRs (#.., #..)
Threadory: <n> reviews, <n> findings, <n> fixed, <n> declined, notable: <1-2 links>
Waiting for maintainer: <items with needs-mac / needs-maintainer / blocked, one line each>
Backlog: <n> ready issues, <n> branches waiting for the publisher
Risks / questions: <bullets>
```

## Limits

- Issues and comments only, no code changes.
- At most 10 new issues per run.
- Subagents run in the foreground: pass `run_in_background: false` and wait for the result. Never end a run while a subagent or background command is still running.
- Subagents: only `haiku` or `sonnet`.
