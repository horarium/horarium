# Horarium

**Automatic time tracking for macOS with an on-device language model.**

Horarium records which apps, documents and websites you work in, sorts that time into projects, and turns your day into time entries and reports. A small language model running on your Mac files what the rules do not cover and proposes new rules. Nothing leaves your computer.

> **Status: pre-alpha.** No release to install yet; you can [build it for your own Mac](#run-horarium-on-your-mac-development-build). This repository holds the architecture, the plan, and the code as it is built. Follow along in [issues](https://github.com/horarium/horarium/issues) and [pull requests](https://github.com/horarium/horarium/pulls).

## Goals

- **Private by default.** Activity data stays on your machine. No account and no telemetry. A cloud model is never required.
- **Rules you can read.** Every minute is assigned by you, by a rule, or by the model, and the app shows which one.
- **A model that proposes, not decides.** The on-device model suggests projects and rules. A rule takes effect only after you accept it.
- **Broad app recognition.** An open catalog of app and site profiles extracts the repository, file, channel or ticket from a window title or URL, instead of reporting "Chrome, 3 hours". The catalog grows through contributions.
- **Built for AI agents too.** A local MCP server is part of the product, with permission levels and an audit log.

Out of scope for 1.0: screen recording, cloud sync, team features, invoicing, Windows and Linux. See the [roadmap](docs/roadmap.md).

## Run Horarium on your Mac (development build)

For your own Mac, to use the prototype every day. Needs macOS 14 or later on Apple Silicon, the Xcode command line tools (`xcode-select --install`), [Rust](https://rustup.rs), Node.js at the version in `apps/desktop/ui/.nvmrc` and the Tauri CLI (`cargo install --locked tauri-cli@^2`).

```bash
scripts/install-macos.sh               # build, sign, install, start at login
scripts/install-macos.sh --uninstall   # remove the app, the login item and the command line tool
```

The script builds `Horarium.app`, installs it to `/Applications` (to `~/Applications` if you cannot write there) and starts it. A clock icon appears in the menu bar. The app starts at every login and records without a terminal; `--no-login` installs without that. Quit in the menu stays quit until the next login. A crash restarts the app.

The script also installs the `horarium` command line tool (`horarium status`, `today`, `doctor`, `mcp`) to `~/.local/bin/horarium`. It does not edit your shell startup files: if `~/.local/bin` is not on your `PATH`, the script prints the line to add, `export PATH="$HOME/.local/bin:$PATH"` in `~/.zshrc`, and a new terminal then finds `horarium`. The tool is signed ad hoc, and `--uninstall` removes only a copy this script installed. To connect an AI client, see [docs/mcp.md](docs/mcp.md).

1. The first run creates a self-signed certificate "Horarium Local Development" in your login keychain and signs the app with it. A keychain dialog may ask once to let `codesign` use the key: choose "Always Allow". The app is not notarized and not signed by Apple; it is for your Mac only.
2. Open System Settings > Privacy & Security > Accessibility, add Horarium (or switch it on if it is listed) and, if the menu says "Accessibility needed", choose Quit and start Horarium again.
3. Reading the address of a Chromium browser's tab asks for Automation once per browser: allow it.

Why the certificate: macOS ties the Accessibility and Automation grants to the app's code signature. An unsigned or ad hoc build gets a new signature on every build, and every rebuild would lose the grants. The certificate keeps the signature the same, so after `git pull` and a second run of the script the grants stay. If a grant ever looks on but does not work (the menu still says "Accessibility needed"), reset it and grant it again:

```bash
tccutil reset Accessibility io.github.horarium
tccutil reset AppleEvents io.github.horarium
```

To remove everything, run `scripts/install-macos.sh --uninstall --purge`: it also resets those grants and deletes the certificate. Your recorded data stays in `~/Library/Application Support/Horarium`; delete that folder to erase it. With the login item, the app's log is `~/Library/Logs/Horarium/horarium.log`. Details and the limits of this build are in [`apps/desktop/README.md`](apps/desktop/README.md).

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
