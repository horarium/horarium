# Horarium desktop

Two parts:

- `src-tauri/`: the macOS menu bar shell, built with Tauri 2. It is its own Cargo workspace: the root workspace, and so the Linux build, does not include it.
- `ui/`: the React and TypeScript interface, built with Vite. The shell embeds the built page. In an ordinary browser it runs on synthetic fixture data. The types of what the window reads are generated from Rust (`src-tauri/src/today.rs`, with [ts-rs](https://github.com/Aleph-Alpha/ts-rs), into `ui/src/generated/`) and checked by the desktop tests. ts-rs was chosen over specta because it is stable, needs only a derive, and writes plain files we can compare, where specta is still a release candidate.

## Run the UI in a browser

Needs Node.js at the version in `ui/.nvmrc`. From `apps/desktop/ui/`:

```bash
npm ci
npm run dev
```

The page's Content Security Policy is in `ui/index.html` and allows no remote source. The dev server alone loosens it for inline scripts and styles, which Vite's hot reload needs; see `ui/vite.config.ts`.

## Run it on a Mac

Needs macOS 14 or later on Apple Silicon.

1. Install the Xcode command line tools: `xcode-select --install`.
2. Install Rust with [rustup](https://rustup.rs). The toolchain version comes from `rust-toolchain.toml` in the repository root.
3. Install the Tauri CLI: `cargo install --locked tauri-cli@^2`.
4. Build the window once: from `apps/desktop/ui/`, `npm ci && npm run build` (Node.js at the version in `ui/.nvmrc`). The app embeds `ui/dist/`, so it does not build without it.
5. From `apps/desktop/`, run `cargo tauri dev`.

The app itself makes no network requests. The window is the built page in `ui/dist/`; rebuild it after a UI change.

A clock icon appears in the menu bar, and no icon appears in the Dock.

- Left click the icon: a window with today's total and the applications and window titles it went to. It reads again when it opens and every 60 seconds while it is open.
- Right click the icon: the menu, with today's active time ("Today: 3 h 12 min"), the controls below and "Quit".

Closing the window leaves the app running. "Quit" saves what is open and ends it.

## Install it as an app

`scripts/install-macos.sh` builds `Horarium.app` (`cargo tauri build --bundles app`), signs it with a local self-signed certificate, installs it and starts it at login; `--uninstall` removes it. The steps for users are in the root [README](../../README.md#run-horarium-on-your-mac-development-build). Decisions behind the script:

- **Signing.** Tauri does not sign (the script clears the signing variables for the build). The script signs afterwards with hardened runtime and `Entitlements.plist`, with the certificate "Horarium Local Development", and refuses a signature whose requirement is a code hash. The certificate is created once, in the login keychain; `HORARIUM_SIGN_IDENTITY=<sha1>` uses another identity. Developer ID signing and notarization stay in Stage 7.
- **Start at login.** A LaunchAgent, `~/Library/LaunchAgents/io.github.horarium.plist`, written by the script, not `SMAppService`: the shell forbids unsafe code and has no settings screen to hold a toggle. It runs the executable inside the bundle (`KeepAlive` on a non-zero exit only, so Quit stays quit and a crash restarts) and uses `RunAtLoad`, so loading it also starts the app. The script never also opens the app: a second copy would report "Horarium is already running".
- **Command line tool.** `cargo build --release -p horarium-cli` for Apple Silicon, copied to `~/.local/bin/horarium` (mode 755, next to the target and renamed into place). It reads only the database and the status file and writes the MCP audit file next to them, which needs no Accessibility or Automation grant, so it has an ad hoc signature with the identifier `io.github.horarium.cli` instead of the app's certificate. That identifier is how the script knows its own copy: it replaces and removes only that, and leaves any other `horarium` in the folder with a warning. The script does not edit shell startup files (undoing that cleanly across zsh, bash and fish needs more than an install script should carry); it prints the `PATH` line when the folder is missing from it. `scripts/test-install-cli.sh` runs the install and uninstall functions on any system with a fake `codesign`.
- **Reinstall.** The script asks the running app to quit first (a plain kill would lose the open span; if the app does not quit within 10 s the script stops it anyway), removes an older copy in the other Applications folder, replaces the bundle instead of copying over it and removes the build's own copy.

## Recording

The app records from the moment it starts, into `~/Library/Application Support/Horarium/horarium.db`, readable by its owner only. This is your real activity: the application in front, its window title and document, and for a Chromium-family browser (Chrome, Brave, Edge and others) the address of the active tab. The built-in exclusion list applies, and so does your own, `exclusions.yaml` next to the database (mode 600, same format as `catalog/exclusions.yaml`), read when the app starts. A private browser window is dropped, as far as it can be told: the first time the app reads a Chromium browser, macOS asks whether Horarium may control it (Automation), and only with that is the app able to tell an incognito window from a normal one. Where it cannot tell (Safari, Firefox, and a Chromium browser whose Automation you declined), only the application is recorded, with no window title and no address (ADR-0014). A Chromium window whose title says `(Incognito)`, `(InPrivate)` or `(Private)` is dropped even when Automation is declined. A browser it does not know is recorded like any application. Nothing leaves the Mac.

Titles and documents need Accessibility (System Settings > Privacy & Security > Accessibility). Under `cargo tauri dev` the permission belongs to the terminal that runs it; the installed app has its own entry, `Horarium`. Without it only application names are recorded, and the menu says "Accessibility needed".

While it records, the app rewrites `horarium.db.status.json` next to the database every 5 seconds (ADR-0015): whether it records, whether it has Accessibility, Automation for each browser it has tried, the browsers opted in to record private windows (ADR-0021), and the applications the `ax_field` method is on for with any problem in its settings (ADR-0019), no window text. Quit removes it.

If the database cannot be used (a second copy of the app is running, or a newer version wrote it), or `exclusions.yaml` cannot be used (a link, readable by others, too large or invalid; the app never records with the built-in list alone then), "Not recording" appears next to the icon and the menu says why.

## Pause and forget

The menu has "Pause for 15 minutes", "Pause for 1 hour" and "Pause until resumed". While paused nothing is stored (a pause holds from the click, also while a deletion is still running, and pauses and resumes are done in the order of the clicks), the menu says "Paused until 14:30" (or "Paused") and enables "Resume", the icon shows two bars in place of the clock hands, and the status file says `paused`. A timed pause ends by itself; a pause is not kept across a restart. "Forget last" deletes the last 5 minutes, 15 minutes or 1 hour, the open span included, after a confirmation that says it cannot be undone; if the database stays busy for 30 seconds, or the deletion fails, a dialog says why and asking again is safe. Both act through the `Recorder` of `horarium-commands`, on the collector's clocks (`Collector::moment`), off the main thread.

## What it does not do yet

- No setting for launch at login in the app: the install script sets it up (see above).
- No local model (`llama-server` is not embedded).
- Not notarized and not signed with a Developer ID, and there is no installer (DMG) or updater.
- The window shows only today's list: no timeline, no assignment to projects, no permissions screen.
