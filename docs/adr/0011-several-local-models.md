# ADR-0011: Several local models with a measured default

- Status: Proposed
- Date: 2026-12-10

Touches these invariants ([architecture §2](../architecture.md#2-principles)):

- I1: the network is used only to download a model, visibly; an executor the person supplies stays on the same computer.
- I3: an assignment made by the model records which model and prompt version made it.
- I4: everything but the model's part works with no model.
- I8: window text is untrusted, so every executor's answer is checked.

## Context

[Architecture §9](../architecture.md#model-management) describes one registry file for model weights, but not how several models coexist, which one a person gets, or what switching does to past decisions. The maintainer decided on 2026-12-10, after Stage 0 check P2, that Horarium ships with several models.

Check P2 ([#51](https://github.com/horarium/horarium/pull/51)) measured task T1 on one user's labeled history (24 days, 21.9 labeled hours), each model alone, without rules or examples, on an M1 Pro with 16 GB. All files were `Q4_K_M` GGUF.

| Model | File size | Time assigned correctly | Auto-assignment precision at 0.8 | Latency per day, mean / max |
|---|---|---|---|---|
| Gemma 4 E4B | 4.98 GB | 79.1% | 93.0% | 86 s / 180 s |
| Qwen3.5-4B | 2.74 GB | 78.0% | 88.6% | 82 s / 188 s |
| Phi-4-mini | 2.49 GB | 57.6% | 64.0% | 51 s / 108 s |

Latency includes a network tunnel hop. No model reached the 80% criterion alone; the cascade is not measured yet. No candidate has been run on the public synthetic sets yet. Memory use was not measured. Gemma 4 is released under Apache 2.0: the model card metadata says so, and the license page it links is the Apache 2.0 text (confirmed on 2026-12-10, [PR #55](https://github.com/horarium/horarium/pull/55#issuecomment-7586685483)).

## Decision

**Registry.** The registry is a file in the repository that lists several models and ships with the app; it is not fetched on its own. Each entry has: id, display name, source (Hugging Face repository and quantization in `-hf` notation, plus the revision and file name the sha256 belongs to), sha256, size, license with a link to its text, minimum memory, prompt version, measured metrics, and a `default` flag. Exactly one entry has `default: true`. The app downloads the named file itself; `llama-server` is started on a local path and fetches nothing. An id names one file: a new revision or quantization gets a new id, and ids are never reused. A withdrawn entry is marked retired and kept, so history can still name it; it is no longer offered for download. No entry is added with an unconfirmed license. The metrics come from our evaluation: share of time assigned correctly, auto-assignment precision with its threshold, and latency per day on a named reference Mac. Each metric names its evaluation set, prompt version, server settings and whether it measured the model alone or the cascade. A number measured on private data is published only as an aggregate; the maintainer runs those measurements and the reference-Mac ones before an entry merges.

**Default.** The default is the best model by measured quality on the maintainer's private set and the public synthetic sets, even if it is the heaviest. Size does not decide it. The current candidates are Gemma 4 E4B and Qwen3.5-4B. This ADR does not pick one.

**First run.** The app shows the default with its size. If the machine has less memory or disk than the default needs, the app also offers the lighter alternative: an entry that fits. If none fits, it says so, and the tracker works without a model. Nothing is downloaded until the person asks.

**Switching.** Settings → Model lists the registry entries with size, license, measured quality and whether each is downloaded. Choosing a model that is not downloaded downloads it on demand. Before the download starts, the app checks that the disk has room for the new model next to the one in use; if not, it says how much space is missing and downloads nothing. The download resumes after interruption and is checked against the sha256. The previous model stays in use until the new one passes a health check (the server starts and returns a valid answer to a built-in synthetic request), and stays on disk until the person deletes it. The two are never loaded at once. The person can delete models they no longer use; deleting the selected one leaves no model selected. A new default in an app update does not download or switch anything by itself.

**History.** Every applied model assignment and every `model_run` row records the model id and the prompt version (I3). Switching never rewrites past decisions: a new model does not replace an applied assignment, and a rebuild uses the stored decisions without asking any model. The response cache is keyed by model id and prompt version as well as the input hash.

Switching does not start an analysis. The newly selected model is asked only about time that no source in [§8](../architecture.md#decision-order) decides, so time with an applied model assignment is not sent again. A rejection is not tied to a model: no model proposes or applies a rejected project. Pending suggestions stay in the queue.

**Unmeasured models.** A GGUF file supplied by the person, or their own server with an OpenAI-compatible API on the same computer, is allowed. It is labeled "unmeasured" wherever it is selected or named, and shows no quality figures. Its assignments and runs record an id with a reserved prefix that registry ids cannot use: for a GGUF file it includes the file's sha256; for a server, its address and the model name it reports. A server's answers are not cached, because the weights behind a name can change. A server is accepted only on a loopback address or a Unix socket, and requests to it ignore proxy settings and follow no redirects, so window text cannot be forwarded off the machine by Horarium (I1). The app validates every answer against the JSON schema itself, whatever the executor, and drops an invalid one (I8).

## Consequences

- A person can trade quality for disk space and memory, and see what the trade costs.
- A better model can be added by a pull request that changes the registry, with measurements.
- Every registry entry has to be measured again when its prompt template or the evaluation sets change.
- During a switch both models are on disk, so a switch needs room for both.
- Licenses are checked per entry, not once.
- The model id and prompt version become stored data that must stay readable after a model is deleted or leaves the registry.
- The checksum protects registry downloads only. For an unmeasured model the person is trusting their own source.
- What a person's own server does with the text it receives is outside Horarium's control.
- Quality figures come from one person's history and synthetic data; another person's quality can differ.
- The tracker still works with no model downloaded (I4).

## Still open

- Which model is the default (the Stage 0 exit).
- Minimum memory of each entry, and the smaller variant for 8 GB machines.
- Which metric ranks the entries when the metrics or the evaluation sets disagree.
- Whether an unmeasured model may be used at the "assign confident" level, since its precision at the threshold is unknown.
- Whether the "assign confident" level carries over on a switch, and whether the confidence threshold is set per entry.
- Whether `suggestion` rows record the model id, and whether a suggestion declined under one model may be queued again by another.

## Alternatives considered

- **A single bundled model.** One download path, one prompt, one set of measurements. Rejected: memory use is not measured yet, and §9 expects 8 GB machines to need a smaller variant; a person could not trade quality for size; and an app update would replace the model for everyone. Weights are not shipped in the installer either ([§9](../architecture.md#model-management)).
- **Always the smallest model.** Fast download and the least memory. Rejected: size does not predict quality enough to choose by it. Phi-4-mini, the smallest, was far behind, and Gemma, the largest, was the most precise when confident.
- **Only registry models.** Every figure the app shows would be measured. Rejected: people who already run a local server or have their own GGUF file would be shut out, and a label tells them what they give up.
