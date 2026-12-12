//! Horarium's menu bar shell: a tray icon, its menu and a placeholder window.

use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, RunEvent, Runtime, WebviewUrl, WebviewWindowBuilder};

const MAIN_WINDOW: &str = "main";
const QUIT_ITEM: &str = "quit";

fn main() {
    // `mut` is used only by the macOS call below.
    #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
    let mut app = tauri::Builder::default()
        .setup(|app| Ok(build_tray(app.handle())?))
        .build(tauri::generate_context!())
        .expect("failed to build the Horarium app");

    // No Dock icon and no entry in the app switcher. Set before the event loop
    // starts, so the icon does not appear for a moment during launch.
    #[cfg(target_os = "macos")]
    app.set_activation_policy(tauri::ActivationPolicy::Accessory);

    app.run(|_app, event| {
        if let RunEvent::ExitRequested { code, api, .. } = event
            && keeps_running(code)
        {
            api.prevent_exit();
        }
    });
}

/// Closing the last window requests an exit without a code. The app lives in the
/// menu bar, so only an explicit exit (the Quit item) ends it.
fn keeps_running(exit_code: Option<i32>) -> bool {
    exit_code.is_none()
}

/// A left click on the icon opens the window; a right click opens the menu.
fn build_tray<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let today = MenuItem::with_id(app, "today", "Today: —", false, None::<&str>)?;
    let quit = MenuItem::with_id(app, QUIT_ITEM, "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&today, &quit])?;

    TrayIconBuilder::new()
        // A template image: macOS recolors it for light and dark menu bars.
        .icon_templated(tauri::include_image!("icons/tray.png"))
        .tooltip("Horarium")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| {
            if event.id() == QUIT_ITEM {
                app.exit(0);
            }
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
                && let Err(error) = show_main_window(tray.app_handle())
            {
                eprintln!("failed to open the window: {error}");
            }
        })
        .build(app)?;
    Ok(())
}

/// Opens the window, or brings the open one to the front.
fn show_main_window<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let window = match app.get_webview_window(MAIN_WINDOW) {
        Some(window) => window,
        None => WebviewWindowBuilder::new(app, MAIN_WINDOW, WebviewUrl::App("index.html".into()))
            .title("Horarium")
            .inner_size(480.0, 320.0)
            .build()?,
    };
    window.unminimize()?;
    window.show()?;
    window.set_focus()
}

#[cfg(test)]
mod tests {
    use serde_json::Value;
    use tauri::Manager;
    use tauri::test::{mock_builder, mock_context, noop_assets};

    use super::{MAIN_WINDOW, keeps_running, show_main_window};

    #[test]
    fn only_an_explicit_exit_ends_the_app() {
        assert!(keeps_running(None));
        assert!(!keeps_running(Some(0)));
    }

    #[test]
    fn a_second_click_reuses_the_window() {
        let app = mock_builder()
            .build(mock_context(noop_assets()))
            .expect("mock app");
        show_main_window(app.handle()).expect("first click");
        show_main_window(app.handle()).expect("second click");
        assert_eq!(app.webview_windows().len(), 1);
        assert!(app.get_webview_window(MAIN_WINDOW).is_some());
    }

    /// Invariant I1: nothing in the shell may reach the network.
    #[test]
    fn the_config_allows_no_remote_content() {
        let config: Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).expect("valid JSON");

        let csp = config["app"]["security"]["csp"]
            .as_str()
            .expect("a CSP string");
        assert!(csp.starts_with("default-src 'none';"));
        let sources = csp
            .split(';')
            .flat_map(|directive| directive.split_whitespace().skip(1));
        for source in sources {
            assert!(
                ["'none'", "'self'"].contains(&source),
                "CSP source {source}"
            );
        }

        // No updater (or any other) plugin, and no remote URL anywhere.
        assert!(config.get("plugins").is_none());
        let text = config.to_string();
        assert!(!text.contains("http:") && !text.contains("https:"));
    }

    /// The collector reads browser addresses through Apple Events, which the
    /// hardened runtime allows only with both of these. Tauri merges
    /// `Info.plist` into the bundle's by itself.
    #[test]
    fn the_bundle_may_ask_to_send_apple_events() {
        let config: Value =
            serde_json::from_str(include_str!("../tauri.conf.json")).expect("valid JSON");
        assert_eq!(
            config["bundle"]["macOS"]["entitlements"],
            "Entitlements.plist"
        );
        assert!(
            include_str!("../Entitlements.plist")
                .contains("<key>com.apple.security.automation.apple-events</key>")
        );
        assert!(include_str!("../Info.plist").contains("<key>NSAppleEventsUsageDescription</key>"));
    }
}
