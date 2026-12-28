# Synthetic dataset: product manager

Invented data, in the format described in [`eval/README.md`](../../README.md#dataset-format). It has one working week (2–6 March 2026) of Tobias Hale, a product manager at Lumora Labs, an invented company of 40 people. Every company, person, address, ticket and file name in it is made up. It contains no real data of any kind.

## Persona

Tobias covers several product areas of one product, and the same Slack channels, Jira boards and recurring meetings serve all of them:

| Project id | What it is |
|---|---|
| `onboarding-flow` | Redesign of signup and the first-run checklist |
| `billing-v2` | Plan changes, proration, invoices and failed payments |
| `mobile-release` | Planning, review and store submission of the mobile app releases |
| `analytics-dash` | Customer usage dashboard: charts, filters, exports |
| `partner-api` | Public API, sandbox and partner onboarding |
| `hiring-pm-design` | Interviews, feedback and offers for product and design roles |
| `company-planning` | OKRs, quarterly planning, all-hands, leadership meetings, board updates |

His tools are Jira Cloud and Confluence on the invented organization `lumora-labs.atlassian.net`, Slack, Zoom and Google Meet calls, Google Docs and Sheets, Figma (reviews, no editing), GitHub (release issues and pull requests) and email.

Other labels:

- `none`: news, a train timetable, a piano video, a desk lamp and race results, a few minutes per day.
- `new`: an assistant pilot proposed by the invented vendor Orchard Labs, which is not in the project list yet (an intro email on 3 March, a follow-up on 5 March, a brief on 6 March).

## Deliberately ambiguous cases

Five entities are used for more than one project. The entity key and the window title are the same each time; the gold label is the project Tobias was working on that day, which the title never shows. Together they are about 33% of all activity time (43,372 of 130,852 seconds).

The harness sends one group per request, without the rest of the day, so any shared group can be missed: a miss there is not by itself a fault of the prompt or the model. In the data, other activity of the same day belongs to the same project for most of these groups, which a method that reads the whole day could use (it is a hint, not proof: the day usually has other projects too). For five groups (10,190 seconds, on 2, 5 and 6 March) no unshared entity of that day belongs to it, so even such a method has nothing to settle the label with.

| Entity | Used for | Seconds |
|---|---|---|
| `us.zoom.xos:meeting:weekly-product-review` | The weekly product review call, held for onboarding, billing and mobile on different days | 10,047 |
| `com.tinyspeck.slackmacgap:channel:product` | The shared `#product` channel, followed for a different area each day | 11,050 |
| `docs.google.com:spreadsheet:roadmap-2026` | One roadmap spreadsheet, opened for company planning, billing and mobile | 8,370 |
| `lumora-labs.atlassian.net:issue:PROD-50` | A cross-area Jira epic, "Q1 platform readiness", worked on for billing, partner API, analytics and onboarding | 8,670 |
| `lumora-labs.atlassian.net:page:product-meeting-notes` | One Confluence page of meeting notes, kept for onboarding, billing, mobile and company planning | 5,235 |

`eval/tests/contract.rs` pins this table: the five shared entities, their seconds, and the totals above. A change to the dataset that alters any of them fails CI until the README and the test are updated together. The test also requires the shared entities to cover at least 20% of the time.

## Notes for use

- Each entity appears once per day, as the harness requires. A shared entity therefore has one label per day.
- The week is short: with `--history-rules`, no entity with one consistent label reaches three earlier days (the entities seen on most days are the ambiguous ones), and `--few-shot` has nothing to show on the first day.
- Do not tune a prompt on this dataset alone. Compare the report with the `week1` and `consultant` datasets, so that a gain on one profession is not a loss on another.
