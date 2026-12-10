# Horarium desktop

The macOS menu bar shell, built with Tauri 2. It lives in `src-tauri/`, which is its own Cargo workspace: the root workspace, and so the Linux build, does not include it.

## Run it on a Mac

Needs macOS 14 or later on Apple Silicon.

1. Install the Xcode command line tools: `xcode-select --install`.
2. Install Rust with [rustup](https://rustup.rs). The toolchain version comes from `rust-toolchain.toml` in the repository root.
3. Install the Tauri CLI: `cargo install --locked tauri-cli@^2`.
4. From `apps/desktop/`, run `cargo tauri dev`.

The app itself makes no network requests. In development only, the Tauri CLI serves the placeholder page to it from a server on `127.0.0.1`; `cargo tauri dev --no-dev-server` embeds the page instead.

A clock icon appears in the menu bar, and no icon appears in the Dock.

- Left click the icon: a window with a placeholder page.
- Right click the icon: the menu, with "Today: —" (disabled) and "Quit".

Closing the window leaves the app running. "Quit" ends it.

## What it does not do yet

- It records nothing and stores nothing.
- No local model (`llama-server` is not embedded).
- Not signed or notarized, and there is no installer (DMG) or updater.
- The window is a static placeholder in `placeholder/`, not the real UI.
