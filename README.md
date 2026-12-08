# Horarium

**Automatic time tracking for macOS with an on-device language model.**

Horarium records which apps, documents and websites you work in, sorts that time into projects, and turns your day into time entries and reports. A small language model running on your Mac files what the rules do not cover and proposes new rules. Nothing leaves your computer.

> **Status: pre-alpha.** Nothing to install yet. This repository holds the architecture, the plan, and the code as it is built. Follow along in [issues](https://github.com/horarium/horarium/issues) and [pull requests](https://github.com/horarium/horarium/pulls).

## Goals

- **Private by default.** Activity data stays on your machine. No account and no telemetry. A cloud model is never required.
- **Rules you can read.** Every minute is assigned by you, by a rule, or by the model, and the app shows which one.
- **A model that proposes, not decides.** The on-device model suggests projects and rules. A rule takes effect only after you accept it.
- **Broad app recognition.** An open catalog of app and site profiles extracts the repository, file, channel or ticket from a window title or URL, instead of reporting "Chrome, 3 hours". The catalog grows through contributions.
- **Built for AI agents too.** A local MCP server is part of the product, with permission levels and an audit log.

Out of scope for 1.0: screen recording, cloud sync, team features, invoicing, Windows and Linux. See the [roadmap](docs/roadmap.md).

## Documents

| Document | Contents |
|---|---|
| [Architecture](docs/architecture.md) | Principles, components, data model, rules, the local model, MCP, security |
| [Roadmap](docs/roadmap.md) | Stages, exit criteria, feature parity with Timing |
| [Decision records](docs/adr/) | Architectural decisions and their status |
| [Contributing](CONTRIBUTING.md) | How to propose changes and add app profiles |
| [Security](SECURITY.md) | How to report a vulnerability |

## Built in the open, with AI agents

Most changes are written by AI coding agents in a daily loop: pick a ready issue, implement it, open a pull request, address the review, merge. Every pull request is also reviewed by [Threadory](https://threadory.ai), which checks the change against the issue and the project's documented rules. The full history stays public: reviews with findings, reviews without findings, and findings that were declined with a reason.

The loop instructions live in [`.agents/loop/`](.agents/loop/). A maintainer verifies anything that touches macOS permissions or real apps on a Mac before it merges.

## License

[Apache License 2.0](LICENSE).

Horarium is an independent project. It is not affiliated with, endorsed by or derived from Timing or any other time-tracking product.
