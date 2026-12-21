//! The menu of the tray icon: today's total, what is wrong, the controls
//! (pause, resume, forget the last minutes) and Quit.

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem, Submenu};
use tauri::{AppHandle, Runtime};

use crate::recording::{Action, View};
use crate::{QUIT_ITEM, TRAY};

/// Shown next to the icon while nothing is being saved, so that it is seen
/// without opening the menu.
const NOT_RECORDING: &str = "Not recording";

/// The menu items that start an [`Action`], with their text.
const CONTROLS: [(&str, &str, Action); 4] = [
    (
        "pause-15",
        "Pause for 15 minutes",
        Action::Pause(Duration::from_mins(15)),
    ),
    (
        "pause-60",
        "Pause for 1 hour",
        Action::Pause(Duration::from_hours(1)),
    ),
    (
        "pause-indefinitely",
        "Pause until resumed",
        Action::PauseUntilResumed,
    ),
    ("resume", "Resume", Action::Resume),
];

/// The "Forget last" items. The text says how much is deleted, and the dialog
/// that follows a click says it cannot be undone.
const FORGET: [(&str, &str, Action); 3] = [
    ("forget-5", "5 minutes…", Action::Forget { minutes: 5 }),
    ("forget-15", "15 minutes…", Action::Forget { minutes: 15 }),
    ("forget-60", "1 hour…", Action::Forget { minutes: 60 }),
];

const RESUME_ITEM: &str = "resume";

/// The action of a menu item, `None` for any other item.
pub fn action(id: &str) -> Option<Action> {
    CONTROLS
        .iter()
        .chain(&FORGET)
        .find(|(item, ..)| *item == id)
        .map(|(.., action)| *action)
}

pub struct TrayMenu<R: Runtime> {
    menu: Menu<R>,
    today: MenuItem<R>,
    resume: MenuItem<R>,
    /// The notices between the total and the controls.
    notices: Mutex<Vec<(String, MenuItem<R>)>>,
    /// What the icon looks like while recording and while paused.
    icons: [Image<'static>; 2],
    /// Whether the paused icon is on now.
    icon_paused: Mutex<bool>,
}

impl<R: Runtime> TrayMenu<R> {
    pub fn new(app: &AppHandle<R>) -> tauri::Result<Self> {
        let today = MenuItem::with_id(app, "today", "Today: —", false, None::<&str>)?;
        let quit = MenuItem::with_id(app, QUIT_ITEM, "Quit", true, None::<&str>)?;
        let controls = CONTROLS
            .iter()
            .map(|(id, text, _)| {
                MenuItem::with_id(app, *id, *text, *id != RESUME_ITEM, None::<&str>)
            })
            .collect::<tauri::Result<Vec<_>>>()?;
        let resume = controls
            .iter()
            .find(|item| item.id().as_ref() == RESUME_ITEM)
            .expect("the controls have Resume")
            .clone();
        let forget = FORGET
            .iter()
            .map(|(id, text, _)| MenuItem::with_id(app, *id, *text, true, None::<&str>))
            .collect::<tauri::Result<Vec<_>>>()?;
        let forget_items: Vec<&dyn tauri::menu::IsMenuItem<R>> = forget
            .iter()
            .map(|item| item as &dyn tauri::menu::IsMenuItem<R>)
            .collect();
        let forget_menu = Submenu::with_items(app, "Forget last", true, &forget_items)?;

        let separator = PredefinedMenuItem::separator(app)?;
        let closing = PredefinedMenuItem::separator(app)?;
        let mut items: Vec<&dyn tauri::menu::IsMenuItem<R>> = vec![&today, &separator];
        items.extend(
            controls
                .iter()
                .map(|item| item as &dyn tauri::menu::IsMenuItem<R>),
        );
        items.extend([
            &forget_menu as &dyn tauri::menu::IsMenuItem<R>,
            &closing,
            &quit,
        ]);
        let menu = Menu::with_items(app, &items)?;
        Ok(Self {
            menu,
            today,
            resume,
            notices: Mutex::default(),
            icons: [
                tauri::include_image!("icons/tray.png"),
                tauri::include_image!("icons/tray-paused.png"),
            ],
            icon_paused: Mutex::new(false),
        })
    }

    pub fn menu(&self) -> &Menu<R> {
        &self.menu
    }

    /// The icon of the tray while recording.
    pub fn recording_icon(&self) -> Image<'static> {
        self.icons[0].clone()
    }

    /// Brings the menu and the text next to the icon up to date. Call it on the
    /// main thread only: from another one every change waits for the main
    /// thread, which may be waiting for the lock held here.
    pub fn show(&self, app: &AppHandle<R>, view: &View) -> tauri::Result<()> {
        self.today.set_text(&view.today)?;
        self.resume.set_enabled(view.paused.is_some())?;
        if let Some(tray) = app.tray_by_id(TRAY) {
            tray.set_title(view.trouble.as_ref().map(|_| NOT_RECORDING))?;
            let mut shown = self
                .icon_paused
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let paused = view.paused.is_some();
            if *shown != paused {
                tray.set_icon_templated(Some(self.icons[usize::from(paused)].clone()))?;
                *shown = paused;
            }
        }

        let wanted = view.notices();
        let mut shown = self.notices.lock().unwrap_or_else(PoisonError::into_inner);
        if shown.iter().map(|(text, _)| text).eq(wanted.iter()) {
            return Ok(());
        }
        for (_, item) in shown.drain(..) {
            self.menu.remove(&item)?;
        }
        // After the total, which is the first item.
        for (position, text) in (1..).zip(wanted) {
            let item = MenuItem::new(app, &text, false, None::<&str>)?;
            self.menu.insert(&item, position)?;
            shown.push((text, item));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_item_starts_the_action_it_names() {
        assert_eq!(
            action("pause-15"),
            Some(Action::Pause(Duration::from_mins(15)))
        );
        assert_eq!(
            action("pause-60"),
            Some(Action::Pause(Duration::from_hours(1)))
        );
        assert_eq!(
            action("pause-indefinitely"),
            Some(Action::PauseUntilResumed)
        );
        assert_eq!(action("resume"), Some(Action::Resume));
        assert_eq!(action("forget-5"), Some(Action::Forget { minutes: 5 }));
        assert_eq!(action("forget-15"), Some(Action::Forget { minutes: 15 }));
        assert_eq!(action("forget-60"), Some(Action::Forget { minutes: 60 }));
        assert_eq!(action(QUIT_ITEM), None);
        assert_eq!(action("today"), None);
    }

    #[test]
    fn every_forget_item_is_confirmed_and_no_other_is() {
        for (id, _, action) in FORGET {
            assert!(action.confirmation().is_some(), "{id}");
        }
        for (id, _, action) in CONTROLS {
            assert!(action.confirmation().is_none(), "{id}");
        }
    }

    #[test]
    fn item_ids_are_unique() {
        let mut ids: Vec<&str> = CONTROLS
            .iter()
            .chain(&FORGET)
            .map(|(id, ..)| *id)
            .chain([QUIT_ITEM, "today"])
            .collect();
        ids.sort_unstable();
        let count = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), count);
    }

    fn view(paused: Option<&str>) -> View {
        View {
            today: "Today: 2 min".to_owned(),
            accessibility_needed: false,
            trouble: None,
            paused: paused.map(str::to_owned),
        }
    }

    fn texts<R: Runtime>(menu: &Menu<R>) -> Vec<String> {
        menu.items()
            .expect("items")
            .iter()
            .map(|item| match item {
                tauri::menu::MenuItemKind::MenuItem(item) => item.text().expect("text"),
                tauri::menu::MenuItemKind::Submenu(item) => item.text().expect("text"),
                _ => "---".to_owned(),
            })
            .collect()
    }

    #[test]
    fn the_menu_follows_the_view() {
        let app = tauri::test::mock_builder()
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .expect("mock app");
        let tray = TrayMenu::new(app.handle()).expect("menu");
        let resume = || {
            let item = tray.menu().get(RESUME_ITEM).expect("Resume");
            item.as_menuitem()
                .expect("an item")
                .is_enabled()
                .expect("state")
        };

        tray.show(app.handle(), &view(None)).expect("show");
        assert_eq!(
            texts(tray.menu()),
            [
                "Today: 2 min",
                "---",
                "Pause for 15 minutes",
                "Pause for 1 hour",
                "Pause until resumed",
                "Resume",
                "Forget last",
                "---",
                "Quit"
            ]
        );
        assert!(!resume());

        tray.show(app.handle(), &view(Some("Paused until 14:30")))
            .expect("show");
        assert_eq!(
            texts(tray.menu())[..2],
            ["Today: 2 min", "Paused until 14:30"]
        );
        assert!(resume());

        tray.show(app.handle(), &view(None)).expect("show");
        assert_eq!(texts(tray.menu())[1], "---");
        assert!(!resume());
    }
}
