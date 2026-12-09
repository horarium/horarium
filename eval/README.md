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
| `--threshold <0..1>` | `0.8` | Confidence from which an answer counts as an auto-assignment |
| `--timeout-secs <n>` | `120` | Limit for one request |
| `--out <file>` | standard output | Where to write the report |

Exit code: `0` when the run finished and at least one answer was valid, `1` when none was (the report is still written), `2` for wrong arguments, an unreadable dataset, a report that cannot be written, or a server that gave no response to 3 requests in a row (the run stops and writes no report).

## What is sent

One request per entity per day, one at a time, with `temperature` 0 and a response constrained by a JSON schema: `project` is a project id, `none` or `new`; `confidence` is a number from 0 to 1. At most the 20 longest activities of a group are sent. Window text goes in as JSON strings, and the system prompt says it is data.

The harness validates every answer against the same schema, whether or not the server enforced it. An answer that fails, a response body that is not UTF-8 or larger than 1 MiB, an HTTP status other than 200, a timeout or a lost connection is an **error**. An error is never read as `none`.

The endpoint must be `127.0.0.1`, `[::1]` or `localhost`; proxy variables are ignored and redirects are not followed, so a private dataset stays on your machine ([invariant I1](../docs/architecture.md#2-principles)).

## Report

| Field | Meaning |
|---|---|
| `prompt_version` | Version of the prompt template, from `eval/src/prompt.rs` |
| `time_correct.share` | Time whose answer equals the gold label (including `none` and `new`), divided by all time. Errors count in the divisor |
| `auto_assignments.precision` | Of the time given to a project with confidence at or above the threshold, the share given to the right one. `null` when there is none |
| `errors` | Number of failed requests and the time they covered |
| `latency` | Time spent waiting for the server, summed per dataset day, with the mean and the maximum over days |
| `decisions` | Every request: entity, gold label, answer or error, latency |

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

- `entity` is an [entity key](../docs/architecture.md#catalog-rules) and appears once per day.
- `gold` is a project id, `none` (belongs to no project) or `new` (work for a project that is not listed). `none` and `new` cannot be project ids.
- An activity has `app`, `title`, `seconds` and optionally `url` or `path`. Unknown fields are rejected.

## Datasets

[`synthetic/week1`](synthetic/week1) is invented data: two working weeks (2–13 March 2026) of a freelancer, covering development, design, meetings, email and personal browsing. Every company, person and address in it is made up. Its results show that the harness works and allow comparing models and prompts; they do not answer P2, which needs real history.

[`synthetic/consultant`](synthetic/consultant) is invented data for a different profession: two working weeks (2–13 March 2026) of an independent management consultant with four clients who use the same tools, heavy email, calls, spreadsheets and decks. About a third of its time is in six deliberately ambiguous entities, such as one workbook or one weekly call used for several clients; its [README](synthetic/consultant/README.md) lists them. Run it with `--dataset eval/synthetic/consultant`.

**Real data goes to `eval/private/`**, which git ignores. Write reports about it there too (`--out eval/private/report.json`): they contain entity keys.

## Changing the prompt

Add a new template in [`prompts/`](prompts), point `eval/src/prompt.rs` at it, bump `VERSION` and record a new golden request in `tests/golden/`. `tests/contract.rs` fails when the golden request or the activity limit changes under an unchanged version. Compare reports of the old and the new version before merging.

## Tests

`cargo test -p eval` runs the binary against a mock server in the test process. No model is needed, so it runs in CI with the rest of the workspace.
