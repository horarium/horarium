# ADR-0018: A constant entity id when a profile matches but its template cannot be filled

- Status: Proposed
- Date: 2026-12-15

## Context

A profile has one `entity.from` template ([ADR-0009](0009-catalog-profile-format.md)). Placeholders are filled from the named groups of whichever pattern matched. A pattern may match and capture none of those groups: ADR-0009 already allows a pattern without the groups a later pattern would capture, so that it wins and excludes the later one.

Telegram's window title has two shapes (issue #119). With a chat open, the entity is the chat name. With no chat open, the title is the account name plus a changing unread count, and the entity must be the constant `Telegram, chat unknown` so each new message is not a new entity. One template cannot both copy a captured chat name and, on the other shape, ignore the account name. Putting the constant in `from` is rejected: `from` needs a placeholder, and a placeholder copies text from the title. The constant is not in the title.

## Decision

`entity.fallback` is an optional string. When a pattern matched and `from` cannot be filled because a group it names was not captured, the entity id is `fallback` and the kind is unchanged. When `from` can be filled, `fallback` is ignored. When no pattern matched, there is still no entity: a title the profile does not recognize must not become the fallback. An empty or blank `fallback` is rejected. Examples keep comparing fields only; they do not check the entity id.

## Consequences

A profile can name one stable entity for a shape it recognizes but does not parse into the template's fields, without a second template and without code per application (I5). `fallback` is one id for the whole profile, not one per pattern. Adding the field is a format change, so older loaders reject profiles that set it. The schema and the loader both accept a `fallback` with a non-space character and reject an empty or blank one.

## Alternatives considered

- **A constant `from` with no placeholder.** It would also apply when nothing matched, so every unrecognized title would become that entity. `fallback` does not.
- **One entity template per pattern.** That expresses more than this case needs, and every profile would grow a second way to say the same thing.
- **Recording the account name as the no-chat entity.** The count would no longer split the span, but issue #119 asks for one fixed entity, not one per account.
