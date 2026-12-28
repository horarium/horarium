# ADR-0007: Rules decide, the model suggests

- Status: Proposed
- Date: 2026-12-08

Protects invariants **I3** and **I7** ([architecture §2](../architecture.md#2-principles)):

- I3: rules decide and the model suggests, and every assignment records its source: person, import, agent (with the client's name), rule, or model.
- I7: no import, rule, model or agent changes a manual assignment; no rule, model or agent changes an imported one; no rule or model changes an agent's assignment. Nothing changes a closed period except a person reopening it, or a privacy action deleting the range.

## Context

The distribution of time ends up in reports and invoices, so a person must be able to explain and correct it. The local model is small and makes mistakes, may be absent (I4), and reads window titles, which are untrusted input (I8). Time can also be assigned by importing a file and by agents over MCP ([architecture §10](../architecture.md#10-interfaces)).

## Decision

Assignment is decided in the order person → import → agent → rule → model ([architecture §8](../architecture.md#decision-order)):

1. A manual assignment, otherwise an imported one. Where both cover the same time, the manual one wins and the imported one stays as history. A person starts an import from a file.
2. An agent assignment. An agent may replace its own or another agent's assignment, never a manual or imported one. A replaced agent assignment is not kept as a primary decision; `agent_audit` records the change.
3. A rule. The more specific one wins; rules of equal specificity and different projects are a conflict shown to the person ([ADR-0023](0023-rule-specificity.md)). A conflict is not a decision, and steps 4 and 5 do not apply to it.
4. An applied model assignment, only where none of the above decides. If a rule added later matches, the rule wins and the stored model assignment stays unchanged as history.
5. Otherwise, "unassigned".

Neither an import nor an agent writes inside a closed period or a compacted range, and rebuilds and new rules leave both untouched.

The rule engine is a pure function of the activity, the rule set, the catalog and the primary decisions. The model's output is constrained by a JSON schema and is a suggestion. A rule suggested by the model is checked against labeled history, rejected automatically if it captures time that a person, agent or import assigned to another project or if its precision is below the threshold, and does not take effect until someone other than the model approves it: a person, or an agent the person gave the Write level ([architecture §10](../architecture.md#mcp)). Granting that level is the person's agreement, given in advance, which [architecture §9](../architecture.md#suggest-and-verify) requires before a rule takes effect. The rule records who approved it (`approved_by`: `user` or `agent:<client>`). An agent with the Write level may also save a rule of its own; it takes effect at once, on past time too, with the same protected time. The automatic check applies to the model's suggestions only. It filters a small model's guesses and is not what protects labeled time: the decision order and I7 do that for every rule. A rule an agent writes is therefore treated like a rule a person writes: it is not checked automatically, and `rule_save` returns the impact preview a person would see. An agent cannot change or disable a rule a person approved; that request becomes a suggestion.

Only individual assignments can be applied automatically, at the "assign confident" level; they have the source model, are marked, and can be undone in one action. The default level is "suggest". Turning automatic assignments off stops new ones; existing ones stay until a person undoes them. An undo is stored as a rejection, keyed by time interval and entity key (or application): the model does not propose or apply that project for it again. Only a person writes rejections. A person or agent who declines a suggestion changes only its status; an agent overrides a model assignment with its own assignment. A rule assignment is undone with a manual assignment, possibly to "no project".

An accepted assignment suggestion is stored with the source of whoever accepted it, person or agent.

## Consequences

- "Why is this project here" always has an answer: a rule, with who approved it, or the author of the decision.
- A wrong or manipulated model answer yields a wrong suggestion, or at most a marked, undoable assignment.
- An agent with the Write level applies changes directly. I7 keeps it from changing manual and imported assignments and closed periods, and compacted ranges are protected the same way. Outside closed periods, I7 does not cover its other writes (time entries, projects, timer, and rules it creates or accepts), so a mistaken or manipulated agent can do harm there. A rule outlives the session that created it, and once a period is closed or a range compacted its effect there is stored. Its assignments and rules carry the client's name, all its calls are written to `agent_audit`, and disabling an agent-approved rule returns the derived assignments to what the remaining rules give.
- The product works without the model. When a person confirms an "entity → project" pair, it becomes an exact-match rule, so apart from rejections there is no second memory mechanism.
- People have to review suggestions. At the default level, automation grows only as fast as rules are accepted.
- We need conflict display, rule preview that shows protected time as unaffected, explanation and a review queue.
- Every write path, including import and agent commands, must check the source of existing assignments, closed periods and compacted ranges. This belongs in the command layer.
- Applied model assignments and rejections are stored as primary decisions, so a rebuild reproduces them without asking the model again ([ADR-0003](0003-immutable-raw-spans.md)).

## What would make us supersede this

No Stage 0 result is expected to change it. A weak model only reduces how many suggestions are useful. We would write a new ADR if reviewing suggestions proved to be more work than assigning by hand, and a measured alternative could stay explainable and keep I7.

## Alternatives considered

- **The model assigns everything directly, people correct mistakes.** Least effort when the model is right. Rejected: results could not be explained, would depend on the model being present, and untrusted titles could steer the distribution of time.
- **Rules only, no model.** Fully predictable and simple. Rejected as the end state: people would write every rule themselves, which is what goal G3 aims to remove. It remains how the model's part behaves with the model off.
- **A learned classifier that adapts to corrections.** No rules to maintain. Rejected: its decisions cannot be read or edited by a person, and retraining can silently change how past time is assigned.
- **A weighted vote between rules and the model.** Can catch a stale rule. Rejected: the outcome of a rule would depend on a model score, so neither the preview nor the explanation would be exact.
- **Only a person activates rules; an agent's rule always goes to the review queue.** Every standing rule passes a person. Rejected: an agent with the Write level can already assign the same time directly, and those assignments outrank rules, are primary and are undone stretch by stretch, while a rule is one readable line undone by disabling it. A person who wants this grants the Suggest level.
- **Agent rules apply only to time after their creation.** Rejected: past time is open to the agent's `assign` anyway, the effect on future time, which nobody previews, would remain, and rules would need a start date that the format, the preview and rebuilds do not have.
- **Record agent writes as the person's own.** Fewer sources and a shorter order. Rejected: the explanation could not say who decided, and an agent could overwrite what a person assigned.
