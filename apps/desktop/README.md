# Horarium desktop

Two parts:

- `src-tauri/`: the macOS menu bar shell, built with Tauri 2. It is its own Cargo workspace: the root workspace, and so the Linux build, does not include it.
- `ui/`: the React and TypeScript interface, built with Vite. It runs in an ordinary browser on synthetic fixture data. The shell does not load it yet.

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
4. From `apps/desktop/`, run `cargo tauri dev`.

The app itself makes no network requests. In development only, the Tauri CLI serves the placeholder page to it from a server on `127.0.0.1`; `cargo tauri dev --no-dev-server` embeds the page instead.

A clock icon appears in the menu bar, and no icon appears in the Dock.

- Left click the icon: a window with a placeholder page.
- Right click the icon: the menu, with today's active time ("Today: 3 h 12 min") and "Quit".

Closing the window leaves the app running. "Quit" saves what is open and ends it.

## Recording

The app records from the moment it starts, into `~/Library/Application Support/Horarium/horarium.db`, readable by its owner only. This is your real activity: the application in front, its window title and document. The built-in exclusion list applies. Private browser windows are not detected yet, so of a browser the app knows only the application is recorded: no window title and no address. A browser it does not know is recorded like any application. Nothing leaves the Mac.

Titles and documents need Accessibility (System Settings > Privacy & Security > Accessibility). Under `cargo tauri dev` the permission belongs to the terminal that runs it. Without it only application names are recorded, and the menu says "Accessibility needed".

While it records, the app rewrites `horarium.db.status.json` next to the database every 5 seconds (ADR-0015): whether it records and has Accessibility, no window text. Quit removes it.

If the database cannot be used (a second copy of the app is running, or a newer version wrote it), "Not recording" appears next to the icon and the menu says why.

## What it does not do yet

- A locked screen is not detected: it counts as active until the idle threshold (3 minutes without input) is reached.
- No pause, no deletion and no view of the records in the app.
- No launch at login.
- No local model (`llama-server` is not embedded).
- Not signed or notarized, and there is no installer (DMG) or updater.
- The window is a static placeholder in `placeholder/`, not the real UI.
