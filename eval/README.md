# Evaluation harness

Measures how well a local model assigns time to projects: task T1 of [architecture §9](../docs/architecture.md#9-local-model), check P2 of [roadmap Stage 0](../docs/roadmap.md#stage-0-feasibility-checks). It is a development tool, not part of the app.

## Run

Start a server with an OpenAI-compatible `/v1/chat/completions` endpoint, for example `llama-server -m model.gguf --port 8080` from llama.cpp. The harness does not download models. Then, from the repository root:

```bash
cargo run -p eval -- --dataset eval/synthetic/week1 --endpoint http://127.0.0.1:8080
```

The JSON report goes to standard output and a one-line summary to standard error.

| Option | Default | Meaning |
|---|---|---|
| `--dataset <dir>` | required | Labeled dataset, see below |
| `--endpoint <url>` | required | Base URL of the server. Plain HTTP on this machine only |
| `--model <name>` | `default` | Sent as `model` and recorded in the report. `llama-server` serves the model it was started with, so name it here |
| `--few-shot <k>` | `0` | Examples per project from earlier days, see [Few-shot examples](#few-shot-examples) |
| `--few-shot-scope all\|seen` | `all` | With `--few-shot`, send examples for every request (`all`) or only for an entity that an earlier day labeled (`seen`), see [Few-shot examples](#few-shot-examples) |
| `--history-rules <min_days>` | off | Simulate the history step before the model, see [History step](#history-step) |
| `--threshold <0..1>` | `0.8` | Confidence from which an answer counts as an auto-assignment |
| `--timeout-secs <n>` | `120` | Limit for one request |
| `--out <file>` | standard output | Where to write the report |

Exit code: `0` when the run finished and at least one answer was valid, `1` when none was (the report is still written), `2` for wrong arguments, an unreadable dataset, a report that cannot be written, or a server that gave no response to 3 requests in a row (the run stops and writes no report).

## What is sent

One request per entity per day, one at a time, with `temperature` 0 and a response constrained by a JSON schema: `project` is a project id, `none` or `new`; `confidence` is a number from 0 to 1. At most the 20 longest activities of a group are sent, and with `--few-shot` also [examples](#few-shot-examples). Window text goes in as JSON strings, and the system prompt says it is data.

The harness validates every answer against the same schema, whether or not the server enforced it. An answer that fails, a response body that is not UTF-8 or larger than 1 MiB, an HTTP status other than 200, a timeout or a lost connection is an **error**. An error is never read as `none`.

The endpoint must be `127.0.0.1`, `[::1]` or `localhost`; proxy variables are ignored and redirects are not followed, so a private dataset stays on your machine ([invariant I1](../docs/architecture.md#2-principles)).

## Few-shot examples

`--few-shot K` adds up to K examples per project to each request: groups of **earlier days** of the same dataset, with their gold label as the project. They stand for time the user has already assigned.

```bash
cargo run -p eval -- --dataset eval/synthetic/consultant --endpoint http://127.0.0.1:8080 --few-shot 3
```

- Only days before the scored one are used, never the scored day itself or a later one.
- For each project, an earlier group with the same entity as the scored one comes first, then the most recent days, then the longest groups. An entity appears once per project, with its most recent day.
- Groups labeled `none` or `new` belong to no project and are never examples.
- An example carries its entity key and at most its 3 longest activities.

On the synthetic datasets, `--few-shot 2` adds examples to 109 of 120 requests of `week1`, 80 of 91 of `consultant` and 61 of 76 of `product-manager`; the rest are the first day, which has nothing earlier. This shows that the option works, not that it helps: whether accuracy changes needs a run with a model. Compare reports with the same dataset and model, one with `--few-shot 0`.

Read the numbers with two limits in mind. Every earlier day counts as correctly labeled, which is the best case for a user who corrects each day. The first days have few or no examples and are scored like the others, so a short dataset understates the effect.

`--few-shot-scope seen` sends the examples only with a request for an entity that an earlier day labeled, with any label. A request for an entity not seen before carries none, because the P2 few-shot report found that examples made the model worse on new entities and slower. Everything else is unchanged, so compare a `seen` report with an `all` report of the same dataset, model and K. The report records the scope as `few_shot_scope`.

The prompt grows with K and the number of projects. Give the server a large enough context: a request it rejects or cuts is an error or a worse answer.

## History step

In the product the model is the last step of the [cascade](../docs/architecture.md#cascade): rules and similarity take what they can, and the model sees only the rest. Check P2 is about that product figure. The `rules` crate does not exist yet, so `--history-rules <min_days>` simulates one conservative step from the dataset itself:

```bash
cargo run -p eval -- --dataset eval/synthetic/consultant --endpoint http://127.0.0.1:8080 --history-rules 2
```

A group is assigned **without a request** when its entity key was labeled on at least `min_days` earlier days of the dataset, and every one of those days gave it the same project. The model gets the rest, as without the option; `--few-shot` works together with it and `prompt_version` is unchanged.

- Only earlier days count, never the scored day or a later one (the rule of few-shot examples).
- `none` and `new` are no project and create no rule. An entity with any earlier day labeled otherwise, `none` and `new` included, has no rule: the step errs towards asking the model.
- A history decision carries confidence 1 and no latency, so `auto_assignments` counts it.

The report gets a `cascade` object and each decision a `source` (`history` or `model`); without the option neither is there.

| Field | Meaning |
|---|---|
| `cascade.history.coverage` | Share of all time the history step took |
| `cascade.history.precision` | Of that time, the share given the right project |
| `cascade.model.share` | Share of all time left to the model |
| `cascade.model.time_correct_share` | Share of all time the model got right |
| `cascade.time_correct` | History step's correct time plus the model's, over all time. It equals `time_correct` of the report, and is the figure to compare with the P2 criterion |

Without a model, `eval::history::coverage` replays the step over a dataset. On the synthetic datasets it takes:

| Dataset | `min_days` | Requests taken | Share of time | Precision |
|---|---|---|---|---|
| `week1` (120 requests, 36.6 h) | 1 | 67 | 62.6 % | 100 % |
| | 2 | 38 | 35.2 % | 100 % |
| | 3 | 16 | 15.1 % | 100 % |
| `consultant` (91 requests, 33.1 h) | 1 | 24 | 28.2 % | 75.2 % |
| | 2 | 5 | 3.5 % | 100 % |
| | 3 | 1 | 0.5 % | 100 % |
| `product-manager` (76 requests, 36.3 h) | 1 | 14 | 20.4 % | 58.5 % |
| | 2 | 2 | 3.1 % | 48.6 % |
| | 3 | 0 | 0.0 % | n/a |

`consultant` and `product-manager` have entities that serve several projects, so the step is wrong where an entity keeps one label for a few days and then changes it; in `product-manager` no entity with one consistent label reaches three earlier days. `tests/contract.rs` pins these figures.

Read the numbers with the limit of few-shot: every earlier day counts as correctly labeled, which is the best case for a user who corrects each day. Not simulated: similarity on shared path prefixes or organizations (architecture §9 step 2) and a real rule engine.

## Threshold sweep

`auto_assignments` reports one threshold. `threshold_sweep` reports 21, from 0 to 1 in steps of 0.05, to pick the one that reaches the P2 target of 95% precision:

| Field | Meaning |
|---|---|
| `points[].threshold` | The confidence from which an answer counts as an auto-assignment |
| `points[].count`, `seconds` | Answers and time auto-assigned |
| `points[].coverage` | Share of all time auto-assigned; `null` when the dataset has no labeled time |
| `points[].correct_seconds` | Of the time auto-assigned, the time given the right project |
| `points[].precision` | `correct_seconds` divided by `seconds`; `null` when nothing was assigned |
| `target_precision` | 0.95 |
| `threshold_for_target` | The lowest threshold of the sweep with at least 95% precision; `null` when none reaches it or the model is not eligible. It holds the threshold only: its `count`, `seconds` and `precision` are in the `points` entry with the same `threshold` |
| `eligible` | `false` when the model's confidence takes fewer than 2 distinct values, like Qwen, which always answers 0.95: no threshold can tell its right answers from its wrong ones, so it is not eligible for auto-assignment |

Eligibility looks at the model's answers only; with `--history-rules` the history step's confidence of 1 is left out, but its decisions still count in the points. The lowest threshold is picked by time, as the other metrics are, and on a short dataset the precision at one threshold rests on few answers: read `count` next to it.

## Report

| Field | Meaning |
|---|---|
| `prompt_version` | Version of the prompt template, from `eval/src/prompt.rs` |
| `few_shot` | The value of `--few-shot` |
| `cascade` | Only with `--history-rules`, see [History step](#history-step) |
| `requests` | Number of evaluated groups, the length of `decisions`. With `--history-rules` it includes groups the history step resolved without an HTTP request. For the number of requests actually sent, read `cascade.model.count` |
| `time_correct.share` | Time whose answer equals the gold label (including `none` and `new`), divided by all time. Errors count in the divisor |
| `auto_assignments.precision` | Of the time given to a project with confidence at or above the threshold, the share given to the right one. `null` when there is none. With `--history-rules` it includes the history decisions (confidence 1), so compare it only between runs with the same option |
| `threshold_sweep` | Auto-assignment at thresholds 0, 0.05, … 1, see [Threshold sweep](#threshold-sweep) |
| `errors` | Number of failed requests and the time they covered |
| `latency` | Time spent waiting for the server, summed per dataset day, with the mean and the maximum over days |
| `decisions` | Every evaluated group, including history-step decisions that needed no HTTP request (they carry no latency): entity, gold label, answer or error, latency, number of examples sent |

Memory use, also part of check P2, is not measured here: watch the server process.

## Dataset format

```
<dataset>/
  dataset.json         name and candidate projects
  days/YYYY-MM-DD.json activities of one day, grouped by entity
```

`dataset.json`:

```json
{
  "format_version": 1,
  "name": "example",
  "projects": [
    { "id": "shop", "name": "Acme shop", "description": "Online shop for Acme" }
  ]
}
```

A day file. The file name equals `date`:

```json
{
  "date": "2026-03-02",
  "groups": [
    {
      "entity": "github.com:repo:acme/shop",
      "gold": "shop",
      "activities": [
        {
          "app": "Safari",
          "title": "Fix cart totals · Pull Request #42 · acme/shop",
          "url": "https://github.com/acme/shop/pull/42",
          "seconds": 900
        }
      ]
    }
  ]
}
```

- `entity` is an [entity key](../docs/architecture.md#catalog-rules) and appears once per day. The evaluation treats it as an opaque string: the datasets do not follow the stored form of [ADR-0022](../docs/adr/0022-entity-key.md).
- `gold` is a project id, `none` (belongs to no project) or `new` (work for a project that is not listed). `none` and `new` cannot be project ids.
- An activity has `app`, `title`, `seconds` and optionally `url` or `path`. Unknown fields are rejected.

## Datasets

[`synthetic/week1`](synthetic/week1) is invented data: two working weeks (2–13 March 2026) of a freelancer, covering development, design, meetings, email and personal browsing. Every company, person and address in it is made up. Its results show that the harness works and allow comparing models and prompts; they do not answer P2, which needs real history.

[`synthetic/consultant`](synthetic/consultant) is invented data for a different profession: two working weeks (2–13 March 2026) of an independent management consultant with four clients who use the same tools, heavy email, calls, spreadsheets and decks. About a third of its time is in six deliberately ambiguous entities, such as one workbook or one weekly call used for several clients; its [README](synthetic/consultant/README.md) lists them. Run it with `--dataset eval/synthetic/consultant`.

[`synthetic/product-manager`](synthetic/product-manager) is invented data for a third profession: one working week (2–6 March 2026) of a product manager at an invented 40-person software company, with seven projects (product areas, hiring, company planning), Jira and Confluence on an invented `*.atlassian.net` organization, Slack, Zoom and Google Meet calls, Google Docs and Sheets, Figma reviews, GitHub and email. About a third of its time is in five deliberately ambiguous entities, such as the weekly product review call and the shared `#product` channel; its [README](synthetic/product-manager/README.md) lists them. Run it with `--dataset eval/synthetic/product-manager`.

**Real data goes outside the repository**, or at least to `eval/private/`, which git ignores; [Importing a Timing export](#importing-a-timing-export) builds such a dataset. Write reports about it next to it (`--out <dir>/report.json`): they contain entity keys.

## Importing a Timing export

Real history for check P2 comes from [Timing](https://timingapp.com): Reports → Raw App Usage → JSON. The export holds window titles, URLs, paths and client project names. **Keep it outside the repository** (for example in a private directory of your home folder, readable by you only) and write the dataset next to it, not into the working tree. Only aggregate metrics (shares, hours, latency, with projects masked) may be shared from it: no titles, URLs, paths, entity keys or project names, and no reports, which contain entity keys.

```bash
cargo run -p eval --bin import-timing -- --input ~/private/timing-export.json --out ~/private/p2/dataset --utc-offset +01:00
```

| Option | Default | Meaning |
|---|---|---|
| `--input <file>` | required | The Timing JSON export: an array of records with `activityTitle`, `application`, `path`, `project`, `startDate`, `duration` and fields the importer ignores |
| `--out <dir>` | required | Where to write the dataset. It must not exist or must be empty; on Unix it is created readable by its owner only |
| `--unlabeled skip\|none` | `skip` | Time without a Timing project is left out of scoring (`skip`), or kept as context with the gold label `none` (`none`) |
| `--utc-offset <±HH:MM>` | `+00:00` | Where days start. Use your time zone's offset for the exported period; time that crosses midnight is split |
| `--name <name>` | `timing-import` | The dataset name in `dataset.json` and the reports |

How records become groups:

- **Entity.** A URL gives the application, the host without `www.`, and the first two path segments longer than two characters (`Safari:url:github.com/acme/shop`). A file path gives the application and the document's directory (`Microsoft Word:dir:/Users/me/Clients/Acme`). The export does not say whether a path is a file or a directory: a last component with an extension of up to eight characters, at least one of them a letter, is taken for a file (`plan.docx`, `budget.numbers`), anything else for a directory (`shop`, `v2.1`). A directory named like a file (`acme.co`) is therefore grouped under its parent. Another location that some applications report instead of a path (a chat, a mailbox) gives the application and that location, cleaned. Anything else gives the application and the cleaned title. Cleaning removes invisible and bidirectional marks, counters such as `(3)` (up to three digits, so a year such as `(2024)` stays), leading unread markers, and a trailing ` - <application>` with any browser profile after it.
- **Day.** One group per entity per day, as the runner expects. Identical activities within a group are merged and their time summed.
- **Gold.** The Timing project with the most time in the group. On a tie a project wins over time without a project, and between projects the first by name. Projects become ids `p1`, `p2`, … in order of labeled time; their names stay in `dataset.json` for the model.
- **Purity.** `import-summary.json`, next to the dataset, records for each group the share of its time that carries the gold label, a distribution of that share, and `purity_ceiling`: the highest `time_correct.share` a model can reach on this dataset. The runner does not read this file; it is private like the dataset.

The import stops, before writing anything, on a record whose date or duration cannot be read, on a record longer than a day, and on a day whose records add up to more than the runner accepts (25 hours), which means they overlap: export one device at a time. Error messages name a bad record by its position in the export and a day by its date, never by any text.

If writing the dataset fails, the importer removes the files and directories it created, so the same command can be run again. An `--out` that existed before stays, empty. Anything that cannot be removed is named in the error message. A run that is killed (Ctrl-C, for example) cleans up nothing: delete what is left in `--out` before the next one.

## Changing the prompt

A request without examples uses `prompts/<version>.txt`, one with examples `prompts/<version>-examples.txt`. In `t1-v2`, a request without examples is the same as `t1-v1` sent, so `--few-shot 0` compares with `t1-v1` reports.

Add new templates in [`prompts/`](prompts), point `eval/src/prompt.rs` at it, bump `VERSION` and record new golden requests in `tests/golden/`. `tests/contract.rs` fails when the golden request or the activity limit changes under an unchanged version. Compare reports of the old and the new version before merging.

## Tests

`cargo test -p eval` runs the binary against a mock server in the test process. No model is needed, so it runs in CI with the rest of the workspace.
