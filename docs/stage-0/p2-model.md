# Stage 0, check P2: model

Question: can a small local model assign the maintainer's tracked time to the right project? Criterion ([roadmap](../roadmap.md#stage-0-feasibility-checks)): at least 80% of time correct; analyzing a day takes minutes, not tens of minutes. Task T1 of [architecture §9](../architecture.md#9-local-model).

Status: **done** (runs on 2026-12-10), for the model alone. The cascade of rules and model is not measured yet; see [Next](#next).

This repository is public. The dataset is the maintainer's real history and stays on the maintainer's machines ([§9 "Quality measurement"](../architecture.md#quality-measurement)). This page holds aggregate numbers only; projects are masked as P1…P9 in order of labeled time.

## Setup

| | |
|---|---|
| Date | 2026-12-10 |
| Model host | MacBook Pro, M1 Pro, 16 GB; llama.cpp `llama-server` b13141 with Metal; context 8192; one model at a time, bound to 127.0.0.1 |
| Runner host | Linux; the [evaluation harness](../../eval/README.md) reached the Mac through an SSH tunnel to `127.0.0.1:18080`, so nothing was exposed on the network. **Latency includes the tunnel hop** and is slightly pessimistic for an on-device run |
| Prompt | `t1-v1`, temperature 0, answer constrained by a JSON schema (project id, `none` or `new`, confidence) |
| Threshold for auto-assignment | 0.8 |
| Importer | `import-timing` at `465512c` ([#48](https://github.com/horarium/horarium/pull/48)), `--unlabeled skip`, `--utc-offset +01:00` |

## Models

All three are 4-bit `Q4_K_M` GGUF files from Hugging Face, the candidates named in §9.

| Model | `-hf` identifier | File size | License (model card) |
|---|---|---|---|
| Qwen3.5-4B | `unsloth/Qwen3.5-4B-GGUF:Q4_K_M` | 2.74 GB | Apache 2.0 |
| Phi-4-mini-instruct | `bartowski/microsoft_Phi-4-mini-instruct-GGUF:Q4_K_M` | 2.49 GB | MIT |
| Gemma 4 E4B-it | `unsloth/gemma-4-E4B-it-GGUF:Q4_K_M` | 4.98 GB | Apache 2.0 in the card metadata; the card also links Google's Gemma 4 license page. Confirm before the model enters the registry |

Qwen3.5 and Gemma 4 ran with `--reasoning-budget 0`: thinking is off, the answer is the JSON object only. Vision projectors were not loaded (`--no-mmproj`).

## Dataset

The maintainer's Timing export for November 2026 (Reports → Raw App Usage → JSON), converted with `import-timing`. Only time with a Timing project is scored, so every gold label is a project: an answer `none` or `new` always counts as wrong here. Hours in the table are rounded row by row, so a column of hours may not add up to the total exactly (the entity kinds add up to 22.0 h against 21.9 h).

| | |
|---|---|
| Days | 24 |
| Labeled time | 21.9 h (of 137 h tracked) |
| Projects | 9 (P9 has almost no time) |
| Groups (entity × day, one request each) | 1032, about 43 per day |
| Group size | 730 under 1 min (3.1 h); 285 from 1 to 10 min (14.5 h); 17 from 10 to 60 min (4.3 h); none longer |
| Entity kinds, by time | URL 11.4 h (692 groups); application location such as a chat 4.5 h (130); window title 5.8 h (186); document directory 0.3 h (24) |
| Share of labeled time per project | P1 49.6%, P2 31.4%, P3 5.8%, P4 4.8%, P5 2.9%, P6–P8 1.7–1.9% each |
| Purity (time carrying the group's majority label) | 1020 groups fully pure (21.3 h); 12 mixed (0.5 h, of which 0.14 h carries a minority label). One answer per group can at best get the majority label right, so the **ceiling is 99.4%** of time correct: (21.85 h − 0.14 h) / 21.85 h, where 21.85 h is the labeled time before rounding |

## Results

| Metric | Qwen3.5-4B | Phi-4-mini | Gemma 4 E4B |
|---|---|---|---|
| **Time assigned correctly** | 78.0% | 57.6% | **79.1%** |
| Same, groups of 1 min or longer | 75.6% | 56.9% | 76.7% |
| Groups assigned correctly (by count) | 91.1% | 56.7% | 91.7% |
| Auto-assignment precision at 0.8 | 88.6% | 64.0% | **93.0%** |
| Share of time auto-assigned at 0.8 | 88.0% | 68.7% | 85.1% |
| Answered `none` (share of time / groups) | 12.0% / 56 | 16.9% / 164 | 14.9% / 56 |
| Answered `new` (share of time / groups) | 0% / 0 | 0.6% / 17 | 0% / 0 |
| Invalid answers or failed requests | 0 | 0 | 0 |
| Latency per request, median / p95 | 1.6 s / 3.2 s | 1.0 s / 2.0 s | 1.8 s / 2.9 s |
| **Latency per day**, mean / max | 82 s / 188 s | 51 s / 108 s | 86 s / 180 s |
| Whole run (1032 requests) | 33 min | 20 min | 35 min |

Time assigned correctly per project:

| Project (share of time) | Qwen3.5-4B | Phi-4-mini | Gemma 4 E4B |
|---|---|---|---|
| P1 (49.6%) | 97.9% | 94.8% | 98.2% |
| P2 (31.4%) | 50.9% | 7.7% | 48.0% |
| P3 (5.8%) | 73.6% | 13.0% | 98.8% |
| P4 (4.8%) | 16.4% | 24.7% | 25.5% |
| P5–P8 (8.4% together) | 98–100% | 24–100% | 100% |

Where the wrong time went: Gemma answered `none` for 3.3 h of labeled time and gave 1.3 h to a wrong project; Qwen answered `none` for 2.6 h and gave 2.1 h to P1, the largest project; Phi gave 5.0 h to P1 and answered `none` for 3.7 h. Most of the miss is P2 and P4: about 4.3 h of their 7.9 h. For both Qwen and Gemma, 3.1 h of that is chats in one messenger, whose window title is a person's or a group's name and says nothing about the project; most of the rest is web pages in a browser. On such groups the model either guesses the largest project or answers `none`.

Memory was not measured by the harness. The weight files (2.5–5.0 GB) fit a 16 GB Mac together with the rest of the system; measure the server's resident memory when the default model is chosen.

## Result

- **At least 80% of time correct: not met by the model alone.** The best model, Gemma 4 E4B, reaches 79.1%, Qwen3.5-4B 78.0%; Phi-4-mini is far behind at 57.6%. The dataset allows 99.4%.
- **A day in minutes, not tens of minutes: met.** Under 1.5 minutes per day on average and at most about 3 minutes for 43 requests, on an M1 Pro, including the tunnel.
- **Auto-assignment is usable already.** At confidence 0.8, Gemma's auto-assigned time is 93.0% correct and covers 85% of the time; Qwen's is 88.6% correct.
- Phi-4-mini is not a candidate. Gemma 4 E4B and Qwen3.5-4B are close; Gemma is more precise when confident, Qwen has the smaller download (2.7 GB against 5.0 GB).
- **What this run measures.** Each group was sent to the model alone, on labeled time only, with no rules, no similarity step and no examples: the hardest form of task T1. In the product the model is the last step of the cascade ([§9](../architecture.md#cascade)): rules take most of the time first, and the model sees only the remainder. The figures here are therefore a reference point, not the product's expected accuracy. The cascade is expected to do better, on the assumption that rules are conservative and precise, but that is not guaranteed: wrong rules, or a remainder harder than the whole set, can make it worse. The product figure comes from measuring the cascade.
- **Conclusion:** the model alone falls just short of the criterion; it does not fail it by a wide margin, and the misses concentrate in two projects whose activity (mostly messenger chats) is not named in window text. The default model is not chosen yet. Run the two measurements below before taking the roadmap's "If P2 fails" branch.

## Next

1. **Few-shot examples per project.** Add to the prompt, for each project, a few activities already assigned to it (from rules or earlier confirmations), so the model learns what P2 and P4 look like for this user, for example which chats belong to them. A new prompt version, measured on the same dataset and compared with `t1-v1`.
2. **Measure the cascade.** Apply rules first (Timing's own rules or rules derived from the labeled history), send only the rest to the model, and measure time correct for the whole cascade. This is the number the criterion is about in the product.

The December export (one week, 4.3 h labeled) is imported as a held-out set for checking whichever change wins on November.
