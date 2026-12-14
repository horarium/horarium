# ADR-0004: The model runs in a separate llama-server process

- Status: Proposed
- Date: 2026-12-14

Touches these invariants ([architecture §2](../architecture.md#2-principles)):

- I1: the network is used only to download a model, visibly; the server listens on a local channel only.
- I4: everything but the model's part works with no model.
- I8: window text is untrusted, so the model's answer is checked.

## Context

[Architecture §9](../architecture.md#9-local-model) has a small local model assign unrecognized activity to projects and suggest rules. The model must not endanger recording: if it crashes or runs out of memory, the tracker has to keep recording, and the memory has to come back when the model is not needed.

Check P2 ([`docs/stage-0/p2-model.md`](../stage-0/p2-model.md)) used `llama-server` from llama.cpp (build b13141, with Metal), one model at a time, bound to 127.0.0.1, over its HTTP API, with answers constrained by a JSON schema. Over its 1032 requests per model, none of the three models returned an invalid answer or a failed request. A day (about 43 requests) took 82 to 86 seconds on average for the two best models on an M1 Pro, tunnel included, and at most about 3 minutes. Weight files were 2.5 to 5.0 GB. Memory of the server was not measured.

## Decision

The model runs as a separate `llama-server` process of a pinned llama.cpp version, started by the app only for an analysis run and exited after a few minutes of idle time. The app reaches it over a local channel (loopback or a Unix socket) with a one-time key, and validates every answer against the JSON schema itself. The server is started on a local file path and fetches nothing. Which model is loaded is described by [ADR-0011](0011-several-local-models.md).

## Consequences

- A crash or out-of-memory kill of the model does not stop recording (§3, Processes). The memory is freed when the process exits.
- The GGUF format and the JSON-schema-constrained answers are used as P2 measured them.
- The `llama-server` version is pinned. The app carries the executable, and so it has to be signed and notarized with the app.
- Another executor, a user's own server on the same computer, fits the same interface ([architecture §9](../architecture.md#other-executors)).
- The answer is untrusted input and is always validated; the model has no access to the database or any action.

## Open point: signing and notarization of the embedded executable

[Architecture §17](../architecture.md#17-risks-and-open-questions) lists "the embedded `llama-server` passes signing and notarization" as an assumption, and the registry named a failure of it as the condition that would reopen this ADR. Stage 0 check P3 asked for it, and it has **not** been checked: the P3 shell runs without it. On 2026-12-10 the maintainer decided that signing and notarization are not needed until signed builds for other people exist, in Stage 7 ([comment](https://github.com/horarium/horarium/issues/30#issuecomment-7588961261)). So this ADR stays `Proposed` until Stage 7 settles the check: the signed, notarized app with the embedded executable installs and launches on a clean Mac with no system warning.

If the check fails, this ADR is reopened. The fallbacks to weigh then are launching the executable from a separately signed helper, or downloading it on the first use the way the weights are downloaded.

## Alternatives considered

- **llama.cpp linked into the app process (a Rust binding):** one process and no signing of a second executable, but a crash or out-of-memory in the model takes recording down with it, and the memory is not returned until the app exits. Violates the reason for the separation.
- **MLX:** Apple only, and not what P2 measured.
- **Ollama:** needs a separate installation by the person.
- **A cloud model:** contradicts I1.
