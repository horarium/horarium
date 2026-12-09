# Synthetic dataset: consultant

Invented data, in the format described in [`eval/README.md`](../../README.md#dataset-format). It has two working weeks (2–13 March 2026) of Imogen Vale, an independent management consultant who runs Vale Advisory alone. Every company, person, address and file name in it is made up. It contains no real data of any kind.

## Persona

Imogen works for four paying clients at once and on a few projects of her own:

| Project id | What it is |
|---|---|
| `tallis-supply` | Client Tallis Foods: warehouse and delivery network review |
| `brindle-cost` | Client Brindle Energy: cost reduction program and steering reports |
| `quillon-org` | Client Quillon Health: operating model and role redesign |
| `fenmoor-pricing` | Client Fenmoor Textiles: pricing strategy and discount rules |
| `heron-board` | Unpaid advice for the board of the charity Heron Trust |
| `vale-sales` | Proposals, intro calls and referrals |
| `vale-admin` | Invoices, expenses, tax and contracts |
| `vale-writing` | Her own newsletter, articles and talks |

The day is mostly email, calendar-style calls (Zoom and Microsoft Teams), spreadsheets, slide decks and Word documents, plus a few Google Docs and Sheets in the browser. The four clients use the same tools, so the app says little about the project: only the title, the document and the surrounding activity do.

Other labels:

- `none`: news, flight search, recipes, cycling routes and a piano video, a few minutes per day.
- `new`: work for Corvane Logistics, a prospect that is not in the project list (an intro call on 9 March, a proposal on 13 March).

## Deliberately ambiguous cases

Six entities are used for more than one project. The entity key and the window title are the same each time; the gold label is the project Imogen was working for that day, which only the rest of the day shows. Together they are about 32% of all activity time (38,458 of 119,159 seconds).

| Entity | Used for | Seconds |
|---|---|---|
| `us.zoom.xos:meeting:weekly-sync` | "Weekly sync" call with Brindle, Tallis or Quillon, a different client each time | 7,737 |
| `com.microsoft.Excel:document:hours-tracker` | One workbook of consulting hours, opened for every client | 6,031 |
| `docs.google.com:spreadsheet:industry-benchmarks-2026` | Benchmarks for Tallis and for Brindle | 6,653 |
| `com.microsoft.Powerpoint:document:workshop-master-deck` | A reused workshop deck for Quillon, Fenmoor and Brindle | 8,408 |
| `com.apple.mail:thread:procurement-intro` | An introduction thread that concerns two clients; the gold is the client whose work the day was about | 1,331 |
| `com.microsoft.Word:document:pricing-survey-results` | The same survey results for Fenmoor's pricing work and for Imogen's newsletter | 8,298 |

`eval/tests/contract.rs` pins this table: the six shared entities, their seconds, and the totals above. A change to the dataset that alters any of them fails CI until the README and the test are updated together. The test also requires the shared entities to cover at least 10% of the time.

## Notes for use

- Each entity appears once per day, as the harness requires. A shared entity therefore has one label per day.
- The mock-endpoint test in `eval/tests/mock_endpoint.rs` runs the harness over this dataset with an oracle server.
- Do not tune a prompt on this dataset alone. Compare the report with the `week1` developer dataset, so that a gain on one profession is not a loss on the other.
