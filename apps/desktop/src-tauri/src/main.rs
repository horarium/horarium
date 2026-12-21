//! Horarium's menu bar app: it records the day and shows today's total in the
//! menu of its tray icon. Its window lists the day's activity.

mod browsers;
mod menu;
mod methods;
mod platform;
mod recording;
mod today;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{PoisonError, RwLock};
use std::thread;
use std::time::{Duration, Instant};

use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, RunEvent, Runtime, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

use menu::TrayMenu;
use platform::PlatformCollector;
use recording::{Action, Click, Recording, View};
use today::TodayView;

const MAIN_WINDOW: &str = "main";
const QUIT_ITEM: &str = "quit";
const TRAY: &str = "main";
/// How often the menu and the status file are brought up to date (ADR-0015 asks
/// for the file at least every 10 seconds). It is also done when the pointer
/// reaches the icon, so that an opening menu is current.
const REFRESH: Duration = Duration::from_secs(5);
/// How soon the menu is tried again when the recording was not available to
/// read, as while it is held by a deletion.
const RETRY: Duration = Duration::from_millis(250);

/// Everything but the stop only reads it (`&self`), so a deletion that waits
/// for the database does not keep the status file or the menu from being
/// served (the window waits for it: see [`Recording::today`]); only the stop at
/// exit needs the write lock, and so waits for an action in progress.
type AppRecording = RwLock<Recording<PlatformCollector>>;

/// Set while a deletion is being confirmed or done: a second "Forget last"
/// click is ignored meanwhile, so two confirmations cannot add up.
#[derive(Default)]
struct Controlling(AtomicBool);

/// Pauses and resumes, done one at a time in the order of the clicks. None is
/// ignored: a dropped "Pause" would go on recording.
struct Queue(Sender<Click>);

/// Asks the refresh thread to bring the menu up to date now.
struct Nudge(Sender<()>);

fn main() {
    // `mut` is used only by the macOS call below.
    #[cfg_attr(not(target_os = "macos"), allow(unused_mut))]
    let mut app = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .invoke_handler(tauri::generate_handler![
            today,
            browser_opt_in,
            set_browser_opt_in
        ])
        .setup(|app| Ok(start(app.handle())?))
        .build(tauri::generate_context!())
        .expect("failed to build the Horarium app");

    // No Dock icon and no entry in the app switcher. Set before the event loop
    // starts, so the icon does not appear for a moment during launch.
    #[cfg(target_os = "macos")]
    app.set_activation_policy(tauri::ActivationPolicy::Accessory);

    app.run(|app, event| match event {
        RunEvent::ExitRequested { code, api, .. } if keeps_running(code) => api.prevent_exit(),
        // The last event of every orderly exit: the Quit item, the system's
        // own Quit and logging out. `stop` saves the open span and removes the
        // status file on the main thread on purpose: the process ends when this
        // returns, so handing the work to another thread could lose it.
        RunEvent::Exit => {
            if let Some(recording) = app.try_state::<AppRecording>() {
                recording
                    .write()
                    .unwrap_or_else(PoisonError::into_inner)
                    .stop();
            }
        }
        _ => {}
    });
}

/// Starts recording, shows the tray icon and keeps its menu up to date.
fn start<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let database = database_path(app)?;
    // A file that cannot be used is no opt-in: an unreadable choice is never
    // a yes (ADR-0021).
    let opt_in =
        horarium_commands::load_browser_opt_in(&horarium_commands::browser_opt_in_path(&database))
            .unwrap_or_else(|error| {
                eprintln!("recording no browser that cannot tell private windows: {error}");
                horarium_commands::BrowserOptIn::none()
            });
    let (enabled, report) = methods::enabled(&database);
    let (collector, policy) = platform::collector(&opt_in, &enabled);
    app.manage(policy);
    let recording = Recording::start(
        &database,
        collector,
        platform::request_accessibility,
        platform::system_zone,
    )
    .with_methods(report);
    app.manage::<AppRecording>(RwLock::new(recording));
    app.manage(Controlling::default());
    app.manage(Queue(start_queue(app)?));
    let (nudge, nudged) = mpsc::channel();
    app.manage(Nudge(nudge));
    build_tray(app)?;

    // The status file and the database are reached on this thread, not on the
    // main thread: a slow disk, or the collector's thread writing an input
    // while it holds the lock, must not stall the event loop.
    let app = app.clone();
    thread::Builder::new()
        .name("horarium-menu".into())
        .spawn(move || {
            let mut reported: Option<Instant> = None;
            // The last wake-up was a retry of a menu that could not be read.
            let mut retrying = false;
            loop {
                // The status file is written at every change (a nudge) and at
                // least every `REFRESH`, but not at every retry (ADR-0015).
                let write_status = !retrying || reported.is_none_or(|at| at.elapsed() >= REFRESH);
                if write_status {
                    reported = Some(Instant::now());
                }
                // `None` while an action or the collector's thread holds the
                // recording: the menu keeps what it shows, and the update is
                // tried again soon.
                let view = update(&app, write_status);
                let current = view.is_some();
                if let Some(view) = view {
                    let handle = app.clone();
                    // The menu is only touched on the main thread. This fails
                    // only once the event loop is gone.
                    let shown = app.run_on_main_thread(move || {
                        if let Err(error) = handle.state::<TrayMenu<R>>().show(&handle, &view) {
                            eprintln!("failed to update the menu: {error}");
                        }
                    });
                    if shown.is_err() {
                        break;
                    }
                }
                let wait = if current { REFRESH } else { RETRY };
                match nudged.recv_timeout(wait) {
                    Ok(()) => retrying = false,
                    Err(RecvTimeoutError::Timeout) => retrying = !current,
                    Err(RecvTimeoutError::Disconnected) => break,
                }
                // Nudges that came meanwhile are answered by the same update.
                while nudged.try_recv().is_ok() {}
            }
        })?;
    Ok(())
}

/// The day's rows for the window. It is `async` so that it runs off the main
/// thread: it waits for the collector's thread like [`update`] does.
#[tauri::command]
async fn today(recording: tauri::State<'_, AppRecording>) -> Result<TodayView, String> {
    let recording = recording.read().unwrap_or_else(PoisonError::into_inner);
    recording.today(horarium_model::UtcInstant::now())
}

/// The browsers whose windows are recorded although their private windows
/// cannot be detected, as bundle identifiers: what the running collector uses.
/// It is `async` so that it runs off the main thread, like [`today`].
#[tauri::command]
async fn browser_opt_in(
    policy: tauri::State<'_, platform::BrowserPolicy>,
) -> Result<Vec<String>, String> {
    Ok(policy.current().bundle_ids().map(str::to_owned).collect())
}

/// Opts a browser in or out, from the next sample on: see [`browsers::change`].
/// `async` for the file I/O, like [`today`].
// The arguments are owned because an `async` command cannot borrow them.
#[allow(clippy::needless_pass_by_value)]
#[tauri::command]
async fn set_browser_opt_in<R: Runtime>(
    app: AppHandle<R>,
    policy: tauri::State<'_, platform::BrowserPolicy>,
    bundle_id: String,
    record: bool,
    acknowledged: bool,
) -> Result<(), String> {
    let path = opt_in_path(&app)?;
    browsers::change(&policy, &path, &bundle_id, record, acknowledged)
}

fn opt_in_path<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    let database = database_path(app).map_err(|e| e.to_string())?;
    Ok(horarium_commands::browser_opt_in_path(&database))
}

/// `~/Library/Application Support/Horarium/horarium.db` on macOS
/// (architecture §7).
fn database_path<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<PathBuf> {
    Ok(app.path().data_dir()?.join("Horarium").join("horarium.db"))
}

/// Writes the status file and returns what the menu shows now, or `None`
/// while a menu action holds the recording, which it may do for up to 30
/// seconds. It may wait for the collector's thread, so it does not run on the
/// main thread.
fn update<R: Runtime>(app: &AppHandle<R>, write_status: bool) -> Option<View> {
    let now = horarium_model::UtcInstant::now();
    // Copied out, so that the lock is not held while the status file is
    // written and the day is read: `stop` on exit takes it. `stop` can still
    // wait for the one query that is running, which holds the recorder.
    let tick = {
        let recording = app.state::<AppRecording>();
        let recording = recording.read().unwrap_or_else(PoisonError::into_inner);
        recording.tick()
    };
    if write_status {
        // Never waits for an action, so the file stays fresh (ADR-0015).
        tick.report(now);
    }
    tick.try_view(now)
}

/// Brings the menu up to date soon, without waiting for it.
fn refresh<R: Runtime>(app: &AppHandle<R>) {
    if let Some(nudge) = app.try_state::<Nudge>() {
        // Fails only once the refresh thread is gone.
        let _ = nudge.0.send(());
    }
}

/// Starts the threads that do what [`Queue`] holds: one reads the clocks of
/// each click at once, the other does the actions, which may wait.
fn start_queue<R: Runtime>(app: &AppHandle<R>) -> std::io::Result<Sender<Click>> {
    let (queue, clicks) = mpsc::channel::<Click>();
    let (stamped, requests) = mpsc::channel();
    let handle = app.clone();
    thread::Builder::new()
        .name("horarium-click".into())
        .spawn(move || {
            for click in clicks {
                let request = {
                    let recording = handle.state::<AppRecording>();
                    let recording = recording.read().unwrap_or_else(PoisonError::into_inner);
                    recording.stamp(click)
                };
                // Fails only once the other thread is gone.
                let _ = stamped.send(request);
                // The status file says `paused` from now on.
                refresh(&handle);
            }
        })?;
    let app = app.clone();
    thread::Builder::new()
        .name("horarium-pause".into())
        .spawn(move || {
            for request in requests {
                let done = {
                    let recording = app.state::<AppRecording>();
                    let recording = recording.read().unwrap_or_else(PoisonError::into_inner);
                    recording.perform(&request)
                };
                drop(request);
                if let Err(message) = done {
                    // Not waited for: the next click must not wait behind it.
                    app.dialog()
                        .message(message)
                        .title("Horarium")
                        .kind(MessageDialogKind::Error)
                        .show(|_| {});
                }
                refresh(&app);
            }
        })?;
    Ok(queue)
}

/// Does what a menu item asked for, off the main thread: a deletion waits for
/// the database, and the dialogs block. Asks first when the action cannot be
/// undone, and says so in a dialog when it fails.
fn control<R: Runtime>(app: &AppHandle<R>, action: Action) {
    let app = app.clone();
    if action.confirmation().is_none() {
        let click = {
            let recording = app.state::<AppRecording>();
            let recording = recording.read().unwrap_or_else(PoisonError::into_inner);
            recording.click(action)
        };
        // Fails only once the thread is gone.
        let _ = app.state::<Queue>().0.send(click);
        return;
    }
    let controlling = app.state::<Controlling>();
    if controlling.0.swap(true, Ordering::AcqRel) {
        return;
    }
    let started = thread::Builder::new()
        .name("horarium-control".into())
        .spawn({
            let app = app.clone();
            move || {
                // Lets the next deletion through however this ends.
                let _idle = Idle(&app);
                if let Some(question) = action.confirmation()
                    && !app
                        .dialog()
                        .message(question)
                        .title("Horarium")
                        .kind(MessageDialogKind::Warning)
                        .buttons(MessageDialogButtons::OkCancelCustom(
                            "Delete".into(),
                            "Cancel".into(),
                        ))
                        .blocking_show()
                {
                    return;
                }
                let done = {
                    let recording = app.state::<AppRecording>();
                    let recording = recording.read().unwrap_or_else(PoisonError::into_inner);
                    recording.apply(action)
                };
                if let Err(message) = done {
                    app.dialog()
                        .message(message)
                        .title("Horarium")
                        .kind(MessageDialogKind::Error)
                        .blocking_show();
                }
                refresh(&app);
            }
        });
    if let Err(error) = started {
        eprintln!("failed to start the action: {error}");
        app.state::<Controlling>().0.store(false, Ordering::Release);
    }
}

/// Ends [`Controlling`] when dropped.
struct Idle<'a, R: Runtime>(&'a AppHandle<R>);

impl<R: Runtime> Drop for Idle<'_, R> {
    fn drop(&mut self) {
        self.0
            .state::<Controlling>()
            .0
            .store(false, Ordering::Release);
    }
}

/// Closing the last window requests an exit without a code. The app lives in the
/// menu bar, so only an explicit exit (the Quit item) ends it.
fn keeps_running(exit_code: Option<i32>) -> bool {
    exit_code.is_none()
}

/// A left click on the icon opens the window; a right click opens the menu.
fn build_tray<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let menu = TrayMenu::new(app)?;

    TrayIconBuilder::with_id(TRAY)
        // A template image: macOS recolors it for light and dark menu bars.
        .icon_templated(menu.recording_icon())
        .tooltip("Horarium")
        .menu(menu.menu())
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| {
            let id = event.id().as_ref();
            if id == QUIT_ITEM {
                app.exit(0);
            } else if let Some(action) = menu::action(id) {
                control(app, action);
            }
        })
        .on_tray_icon_event(|tray, event| {
            if matches!(
                event,
                TrayIconEvent::Enter { .. } | TrayIconEvent::Click { .. }
            ) {
                refresh(tray.app_handle());
            }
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
    app.manage(menu);
    Ok(())
}

/// Opens the window, or brings the open one to the front.
fn show_main_window<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let window = match app.get_webview_window(MAIN_WINDOW) {
        Some(window) => window,
        None => WebviewWindowBuilder::new(app, MAIN_WINDOW, WebviewUrl::App("index.html".into()))
            .title("Horarium")
            .inner_size(480.0, 560.0)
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

        // No plugin is configured (so no updater), and no remote URL anywhere.
        assert!(config.get("plugins").is_none());
        let text = config.to_string();
        assert!(!text.contains("http:") && !text.contains("https:"));
    }

    /// The collector reads browser addresses through Apple Events. Tauri's
    /// bundler does not apply this entitlement (`bundle.active` is false);
    /// `scripts/install-macos.sh` signs the installed app with it. It is the
    /// Hardened Runtime entitlement that allows the prompt;
    /// the prompt text is `NSAppleEventsUsageDescription`. Tauri merges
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
