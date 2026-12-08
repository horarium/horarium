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
| ADR-0001 | Rust core, Tauri shell, web UI | Proposed; settled in Stage 0 |
| ADR-0002 | Collect metadata, never record the screen | Proposed; settled in Stage 0 |
| ADR-0003 | Immutable raw spans, stored primary decisions, recomputable derived layers | Proposed; settled in Stage 0 |
| ADR-0004 | Model in a separate `llama-server` process | Proposed; settled in Stage 0 |
| ADR-0005 | App catalog as data with mandatory examples | Proposed; settled in Stage 0 |
| ADR-0006 | MCP over a stdio bridge and a Unix socket, three access levels | Proposed; settled in Stage 0 |
| ADR-0007 | Rules decide, the model suggests; decision order person → import → agent → rule → model | Proposed; settled in Stage 0 |
| [ADR-0008](0008-license.md) | Apache-2.0 for code and catalog | Accepted |

The proposed decisions are summarized in [architecture §16](../architecture.md#16-decision-registry). Each gets its own file when Stage 0 settles it.
