# Replay format, version 3

A replay file is a recorded collector stream. `ReplayCollector` in `crates/collector-api` reads it, and the core tests are built on it ([architecture §5](../architecture.md#collector-interface), [ADR-0010](../adr/0010-snapshot-stream-and-replay.md)).

Files under `fixtures/` are synthetic. Never commit a recording of real activity.

## File

UTF-8 [JSON Lines](https://jsonlines.org/): one JSON object per line, no blank lines. The first line is the header:

```json
{"format":"horarium-replay","version":3}
```

Every other line is a record. Records are in the order they happened.

## Version

`version` is a single integer, the major version. A reader accepts only the versions it knows and rejects any other with an error that names the version found and the version supported. It reads nothing else from such a file.

Version 3 added `method_field` ([ADR-0019](../adr/0019-ax-field-method.md)); the fixtures were migrated in the same commit, and version 2 is no longer read. Version 2 added `private` and lets `url` carry a query string ([ADR-0012](../adr/0012-privacy-filter.md)); the fixtures were migrated in the same commit, and version 1 is no longer read. A later version either keeps reading the previous one or migrates the fixtures in the commit that drops it. A reader never guesses at a version.

Within a version, unknown fields and unknown record types are errors, so that a typing mistake cannot silently change what a fixture means. Any change to the format, including a new optional field, therefore takes a new version. The first new signal (for example a microphone flag, [architecture §5](../architecture.md#signals)) forces version 4.

## Records

### Common fields

| Field | Type | Required | Meaning |
|---|---|---|---|
| `type` | string | yes | `snapshot` or `gap` |
| `at` | string | yes | System time, RFC 3339 in UTC, ending in `Z` |
| `zone` | string | one of the two | IANA time zone in effect, such as `Europe/Madrid` |
| `offset_seconds` | integer | one of the two | Offset east of UTC, when no zone name is known |
| `mono_ms` | integer | yes | Monotonic clock, milliseconds since an origin fixed for the file |
| `idle_ms` | integer | yes | Time since the last input from a person |

### `snapshot`

One observation of the system.

| Field | Type | Required | Meaning |
|---|---|---|---|
| `state` | string | yes | `active`, `locked` or `asleep`. Idle is not written: it is derived from `idle_ms` and `signals` |
| `app` | object | yes | `bundle_id` and `name`, both strings |
| `window_title` | string | no | Title of the focused window |
| `document` | string | no | Path of the document in the window |
| `url` | string | no | Absolute URL of the page as read. The reader keeps it whole; the privacy filter removes what must not be stored |
| `signals` | object | no | `call` and `fullscreen_video`, booleans, `false` when absent |
| `private` | boolean | no | The window is a private browsing window; `false` when absent |
| `method_field` | string | no | The text an extraction method read from the window, such as `ax_field`. Untrusted like the title; the privacy filter scrubs it the same way |

### `gap`

Nothing is recorded from this moment until the next snapshot: a private window, an excluded application, a pause, or the collector stopping. It has only the common fields.

```json
{"type":"snapshot","at":"2027-03-01T08:00:00Z","zone":"Europe/Madrid","mono_ms":0,"idle_ms":0,"state":"active","app":{"bundle_id":"com.example.editor","name":"Example Editor"},"window_title":"cart.rs — shop"}
{"type":"gap","at":"2027-03-01T08:00:20Z","zone":"Europe/Madrid","mono_ms":20000,"idle_ms":0}
```

## How a stream is read

The rules below belong to the coalescer, not to the file, but a recording has to be written with them in mind.

- An observation holds until the next record. The last snapshot of a file adds no time, so end a recording with a closing snapshot or a gap.
- While `active`, records are at most 30 seconds apart. After a longer silence the time in between is not recorded. While `locked` or `asleep`, silence is expected.

## Fixtures

Each recording `fixtures/replay/<name>.jsonl` has the expected spans next to it in `<name>.spans.tsv`, compared by the snapshot test. After an intended change in behavior, regenerate them and review the diff:

```bash
UPDATE_FIXTURES=1 cargo test -p horarium-collector-api --test replay
```
