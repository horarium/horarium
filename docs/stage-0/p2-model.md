# Stage 0, check P2: model

Question: can a small local model assign the maintainer's tracked time to the right project? Criterion ([roadmap](../roadmap.md#stage-0-feasibility-checks)): at least 80% of time correct; analyzing a day takes minutes, not tens of minutes. Task T1 of [architecture §9](../architecture.md#9-local-model).

Status: **done** for the model alone (runs on 2026-12-10) and with few-shot examples (runs on 2026-12-14 and 15, [below](#few-shot-examples)). The cascade of rules and model is not measured yet; see [Next](#next).

This repository is public. The dataset is the maintainer's real history and stays on the maintainer's machines ([§9 "Quality measurement"](../architecture.md#quality-measurement)). This page holds aggregate numbers only; projects are masked as P1…P9 in the order the importer numbers them: by labeled time of the individual records. P9 has almost no labeled time (its share rounds to 0.0%), so the per-project tables stop at P8. The shares in the tables are the time of groups whose gold label is that project, which differs slightly in mixed groups, so P6–P8 (within 0.1 h of each other) are not in strict order there.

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
| Share of labeled time per project (by gold label) | P1 49.6%, P2 31.4%, P3 5.8%, P4 4.8%, P5 2.9%, P6–P8 1.7–1.9% each |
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

| Project (share of time, by gold label) | Qwen3.5-4B | Phi-4-mini | Gemma 4 E4B |
|---|---|---|---|
| P1 (49.6%) | 97.9% | 94.8% | 98.2% |
| P2 (31.4%) | 50.9% | 7.7% | 48.0% |
| P3 (5.8%) | 73.6% | 13.0% | 98.8% |
| P4 (4.8%) | 16.4% | 24.7% | 25.5% |
| P5–P8 (8.4% together) | 98–100% | 24–100% | 100% |

Where the wrong time went: Gemma answered `none` for 3.3 h of labeled time and gave 1.3 h to a wrong project; Qwen answered `none` for 2.6 h and gave 2.1 h to P1, the largest project; Phi gave 5.0 h to P1 and answered `none` for 3.7 h. Most of the miss is P2 and P4: about 4.3 h of their 7.9 h. For both Qwen and Gemma, 3.1 h of that is chats in one messenger, whose window title is a person's or a group's name and says nothing about the project; most of the rest is web pages in a browser. On such groups the model either guesses the largest project or answers `none`.

Memory was not measured by the harness. The weight files (2.5–5.0 GB) fit a 16 GB Mac together with the rest of the system; measure the server's resident memory when the default model is chosen.

## Few-shot examples

Runs on 2026-12-14 and 15 with the harness's `--few-shot` option ([#81](https://github.com/horarium/horarium/pull/81), prompt `t1-v2`), Gemma 4 E4B and Qwen3.5-4B only, on the same dataset and Mac as above. `--few-shot 3` adds to each request up to 3 groups per project from **earlier days**, labeled with their gold project, each with at most its 3 longest activities ([eval README](../../eval/README.md#few-shot-examples)). 1023 of 1032 requests carried examples, 22 on average; the 9 without are the first day. Every earlier day counts as correctly labeled, which is the best case: a user who confirms each day.

`--few-shot 0` sends the same request as `t1-v1`. It was run again as a control: both models gave the same answer as on 2026-12-10 for all 1032 groups. Its latencies differ slightly from the table above because the tunnel and the Mac's load differ between days.

| Metric | Gemma, 0 examples | Gemma, 3 examples | Qwen, 0 examples | Qwen, 3 examples |
|---|---|---|---|---|
| **Time assigned correctly** | 79.1% | **86.7%** | 78.0% | 80.4% |
| Same, groups of 1 min or longer | 76.7% | 87.1% | 75.6% | 80.8% |
| Groups assigned correctly (by count) | 91.7% | 84.0% | 91.1% | 73.3% |
| Auto-assignment precision at 0.8 | 93.0% | 87.5% | 88.6% | 80.8% |
| Share of time auto-assigned at 0.8 | 85.1% | 99.1% | 88.0% | 99.5% |
| Answered `none` (share of time / groups) | 14.9% / 56 | 0.9% / 6 | 12.0% / 56 | 0.5% / 16 |
| Answered `new` | 0 | 0 | 0 | 0 |
| Invalid answers or failed requests | 0 | 0 | 0 | 0 |
| Latency per request, median / p95 | 1.8 s / 3.4 s | 8.3 s / 9.8 s | 1.5 s / 2.6 s | 10.8 s / 12.6 s |
| **Latency per day**, mean / max | 91 s / 204 s | **307 s / 794 s** | 74 s / 157 s | **392 s / 1035 s** |
| Whole run (1032 requests) | 37 min | 123 min | 30 min | 157 min |

"Whole run" is the time spent waiting for the server, summed over all requests ([eval README](../../eval/README.md#report)), which equals the per-day mean times the 24 days. With examples that makes a mean of about 7.1 s per request for Gemma and 9.1 s for Qwen, below the medians of 8.3 s and 10.8 s: the distribution has a tail of short requests. The most likely source is the first days, which have few earlier groups to draw examples from and therefore shorter prompts (the first day's 9 requests carry none). Without examples the mean is above the median, as usual.

The heaviest day has 85–90 requests, twice the average; with examples it takes 13 minutes on Gemma and 17 minutes on Qwen. With examples a request is 4.6 times slower for Gemma and 7.2 times for Qwen by the median per request (3.4 and 5.3 times by the mean per day), because the prompt is several times longer and prompt processing dominates on the M1 Pro.

**Known and new entities.** 15.5 h of the labeled time is in entities that already appeared on an earlier day, 6.3 h in entities seen for the first time.

| Time assigned correctly | Gemma, 0 | Gemma, 3 | Qwen, 0 | Qwen, 3 |
|---|---|---|---|---|
| Entity seen on an earlier day (15.5 h) | 75.0% | **90.7%** | 73.2% | 85.5% |
| New entity (6.3 h) | **89.2%** | 76.9% | **89.6%** | 68.1% |

Examples help where the same entity was labeled before (they act like a similarity step) and hurt on new entities: the model leans towards a project it has just seen an example of, and no longer answers `none` when it is unsure. The wrong time moves from `none` to wrong projects.

**Per project**, time assigned correctly:

| Project (share of time, by gold label) | Gemma, 0 | Gemma, 3 | Qwen, 0 | Qwen, 3 |
|---|---|---|---|---|
| P1 (49.6%) | 98.2% | 89.0% | 97.9% | 97.2% |
| P2 (31.4%) | 48.0% | 86.7% | 50.9% | 63.9% |
| P3 (5.8%) | 98.8% | 99.3% | 73.6% | 92.2% |
| P4 (4.8%) | 25.5% | 47.8% | 16.4% | 47.7% |
| P5 (2.9%) | 100% | 84.3% | 98.2% | 71.4% |
| P6 (1.7%) | 100% | 84.5% | 100% | 41.5% |
| P7 (1.9%) | 100% | 83.5% | 100% | 28.1% |
| P8 (1.9%) | 100% | 97.8% | 100% | 63.2% |

For Gemma, the two projects whose chats were missed without examples, P2 and P4, gain the most, and every other project except P3 loses, the largest one included (P1 98.2% → 89.0%); for Qwen, P4 and P3 gain the most, P2 less, and P5–P8 lose most. With examples almost nothing is answered `none` (0.9% and 0.5% of time), so the time lost goes to other projects: examples of every project are in every request, and the model picks one of them where it used to be correct or unsure.

**The threshold no longer separates.** With examples almost every answer is confident, so the 0.8 threshold auto-assigns 99% of the time and precision falls to the overall accuracy. Gemma's confidence still carries some signal: without examples, a threshold of 0.95 gives 98.5% precision on 62% of the time; with examples, 0.95 gives 86.8% on 82%, and 0.99 is reached on 0.5% of the time only. Qwen answers 0.95 for 1024 to 1029 of the 1032 groups in both runs, so its confidence says nothing and no threshold helps.

**A combination, estimated from these runs.** For each of the 1032 groups, take the answer and the latency from the run with examples if its entity appeared on an earlier day, and from the run without examples otherwise; then add up time correct over all groups and latency per day. No share of requests is assumed: the choice is made group by group from the per-group records of the four reports above. This gives 90.3% of time correct for Gemma (86.6% for Qwen), at 3.7 minutes per day on average and 7.7 minutes for the heaviest day (Gemma). It is computed, not measured as a run; the run itself is the first next step.

## Result

- **At least 80% of time correct: met with few-shot examples, not without them.** Without examples the best model, Gemma 4 E4B, reaches 79.1%, Qwen3.5-4B 78.0%, Phi-4-mini 57.6%. With 3 examples per project from earlier days, Gemma reaches **86.7%** and Qwen 80.4%, on the best case of fully labeled earlier days. The dataset allows 99.4%.
- **A day in minutes, not tens of minutes: met without examples, borderline with them.** Without examples a day takes about 1.5 minutes on average (74–91 s) and at most about 3.5 minutes. With examples Gemma takes 5.1 minutes on average and 13 minutes on the heaviest day; Qwen 6.5 and 17 minutes. On an M1 Pro, including the tunnel.
- **Auto-assignment needs a recalibrated threshold.** Without examples, at confidence 0.8, Gemma's auto-assigned time is 93.0% correct and covers 85% of the time; Qwen's is 88.6% correct. With examples nearly everything passes 0.8, and precision drops to 87.5% (Gemma) and 80.8% (Qwen). Qwen's confidence is constant and cannot drive auto-assignment at all.
- Phi-4-mini is not a candidate. Gemma 4 E4B is ahead of Qwen3.5-4B with examples (86.7% against 80.4%), on small projects, and in having a confidence that means something; Qwen has the smaller download (2.7 GB against 5.0 GB).
- **What this run measures.** In the baseline runs (2026-12-10), each group was sent to the model alone, on labeled time only, with no rules, no similarity step and no examples: the hardest form of task T1. The few-shot runs add examples from earlier days but still use no rules and no cascade. In the product the model is the last step of the cascade ([§9](../architecture.md#cascade)): rules take most of the time first, and the model sees only the remainder. The baseline and few-shot figures are therefore a reference point, not the product's expected accuracy. The cascade is expected to do better, on the assumption that rules are conservative and precise, but that is not guaranteed: wrong rules, or a remainder harder than the whole set, can make it worse. The product figure comes from measuring the cascade.
- **Conclusion:** the accuracy criterion is met by **Gemma 4 E4B with 3 few-shot examples per project**: 86.7% of time correct, in the best case where every earlier day is labeled correctly. The latency criterion is borderline in that configuration: a day takes about 5 minutes on average, but the heaviest day takes 13 minutes, close to "tens of minutes"; and auto-assignment needs a new threshold. Qwen3.5-4B with examples meets the accuracy criterion only just (80.4%) and is slower. P2 therefore passes conditionally, and the roadmap's "If P2 fails" branch is not taken; the first next step below is expected to keep the accuracy while bringing the heaviest day under 8 minutes. Gemma 4 E4B is the candidate for the default model; its license is confirmed (Apache-2.0, PR #55), so what remains is to confirm it with the measurements below and the December held-out set.

## Next

1. **Examples only for entities seen before.** Send examples when the entity, or a similar one, was assigned on an earlier day, and the plain prompt for new entities. Estimated above at 90.3% for Gemma with the heaviest day at 7.7 minutes; measure it as a run.
2. **Fewer and shorter examples.** 1–2 examples per project, or examples only for the projects most similar to the entity, to cut the prompt and the latency; measure accuracy against `--few-shot 3`.
3. **Recalibrate the threshold.** Choose the auto-assignment threshold per model and prompt from the confidence distribution, for a target precision (for example 95%); for Gemma with examples that is above 0.95. A model whose confidence is constant, as Qwen's here, gets no auto-assignment.
4. **Measure the cascade.** Apply rules first (Timing's own rules or rules derived from the labeled history), send only the rest to the model, and measure time correct for the whole cascade. This is the number the criterion is about in the product.

The December export (one week, 4.3 h labeled) is imported as a held-out set for checking whichever change wins on November. The few-shot runs used November only; December has not been run with any configuration yet.
