# Architecture decision records

An ADR records one decision that is expensive to reverse: a trust boundary, a data format, the MCP surface, persistence, an architecture invariant, or the stack.

## Process

1. Copy [`template.md`](template.md) to `NNNN-short-title.md` with the next free number.
2. Open it as `Proposed` in the same pull request as the change it governs.
3. It becomes `Accepted` when the pull request merges.
4. Accepted ADRs are not rewritten. A material change is a new ADR, and the old one becomes `Superseded by ADR-NNNN`. Minor clarifications go into a dated `Amendments` section.

## Index

| ADR | Decision | Status |
|---|---|---|
| [ADR-0001](0001-rust-tauri-web-ui.md) | Rust core, Tauri shell, web UI | Accepted |
| [ADR-0002](0002-metadata-not-screen.md) | Collect metadata, never record the screen | Accepted |
| [ADR-0003](0003-immutable-raw-spans.md) | Immutable raw spans, stored primary decisions, recomputable derived layers | Proposed; accepted or rewritten at the Stage 0 exit |
| [ADR-0004](0004-model-in-llama-server.md) | Model in a separate `llama-server` process | Proposed; the signing and notarization check is deferred to Stage 7 |
| [ADR-0005](0005-catalog-as-data.md) | App catalog as data with mandatory examples | Proposed; accepted or rewritten at the Stage 0 exit, once entity keys are settled |
| ADR-0006 | MCP over a stdio bridge and a Unix socket, three access levels | Proposed; written in Stage 3 (no file yet) |
| [ADR-0007](0007-rules-decide-model-suggests.md) | Rules decide, the model suggests; decision order person → import → agent → rule → model | Proposed; accepted or rewritten at the Stage 0 exit |
| [ADR-0008](0008-license.md) | Apache-2.0 for code and catalog | Accepted |
| [ADR-0009](0009-catalog-profile-format.md) | Catalog profile format | Proposed |
| [ADR-0010](0010-snapshot-stream-and-replay.md) | Snapshot stream, span coalescing and the replay format | Proposed; accepted when merged |
| [ADR-0011](0011-several-local-models.md) | Several local models in a registry with a measured default, switched and downloaded in the app | Proposed; accepted when merged |
| [ADR-0012](0012-privacy-filter.md) | Privacy filter, private windows and the exclusion list | Proposed; accepted when merged |
| [ADR-0013](0013-pause-and-run-start.md) | Pause, and where a run starts | Proposed; accepted when merged |
| [ADR-0014](0014-browser-addresses-and-private-windows.md) | Browser addresses and private windows | Proposed; accepted when merged |
| [ADR-0015](0015-cli-reads-the-database.md) | The Stage 1 CLI reads the database and a status file, without a socket | Proposed; accepted when merged |
| [ADR-0016](0016-timelines.md) | Timelines, and a limit on how far a clock set ahead pins later runs | Proposed; accepted when merged |
| [ADR-0017](0017-read-only-mcp-over-stdio.md) | A read-only MCP server over stdio, before Stage 3 | Proposed; accepted when merged |
| [ADR-0018](0018-entity-fallback.md) | A constant entity id when a profile matches but its template cannot be filled | Proposed; accepted when merged |
| [ADR-0019](0019-ax-field-method.md) | The `ax_field` method: a text from the window's Accessibility tree, carried as `method_field`, on for one application at a time | Accepted |
| [ADR-0020](0020-app-names.md) | Application names next to bundle ids in app profiles | Proposed; accepted when merged |
| [ADR-0021](0021-browser-opt-in.md) | The per-browser opt-in to record where private windows cannot be detected | Proposed; accepted when merged |
| [ADR-0022](0022-entity-key.md) | The entity key and its stored string form | Proposed; accepted when merged |
| [ADR-0023](0023-rule-specificity.md) | Rule specificity, no priority, and conflicts | Proposed; accepted when merged |

The proposed decisions are summarized in [architecture §16](../architecture.md#16-decision-registry). ADR-0003, ADR-0005 and ADR-0007 do not depend on Stage 0 measurements and are already written as `Proposed`. As an exception to step 3, they stay `Proposed` after merging and are accepted or rewritten at the [Stage 0 exit](../roadmap.md#stage-0-feasibility-checks); ADR-0005 is accepted only once its open point on entity keys is settled. ADR-0001 and ADR-0002 were accepted when Stage 0 reported. ADR-0004 stays `Proposed` until Stage 7 settles the signing and notarization of the embedded executable. The others get their own files when their stage settles them.
