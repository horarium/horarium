# ADR-0008: Apache-2.0 for code and catalog

- Status: Accepted
- Date: 2026-12-08

## Context

Horarium is an open-source desktop application with two kinds of content: program code and the catalog of app and site profiles. We want individuals and companies to use, package and extend it without legal friction, and we want contributors to be protected from patent claims by other contributors.

## Decision

Code and catalog are licensed under the Apache License 2.0. Contributions are accepted under the same license (section 5 of the license). There is no separate contributor license agreement.

## Consequences

- Anyone may build proprietary products on Horarium. We accept that in exchange for wide adoption.
- The license includes an explicit patent grant.
- Third-party dependencies must have licenses compatible with Apache-2.0. CI will check this once dependencies exist.
- Model weights are not part of the repository. Each model keeps its own license, and the app shows it before download.

## Alternatives considered

- **GPL-3.0:** keeps derivatives open, but discourages companies from packaging the app and from contributing.
- **MIT:** simpler, but has no patent grant.
