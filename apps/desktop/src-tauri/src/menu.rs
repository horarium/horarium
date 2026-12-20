//! The menu of the tray icon: today's total, what is wrong, Permissions and Quit.

use std::sync::{Mutex, PoisonError};

use tauri::menu::{Menu, MenuItem};
use tauri::{AppHandle, Runtime};

use crate::recording::View;
use crate::{PERMISSIONS_ITEM, QUIT_ITEM, TRAY};

/// Shown next to the icon while nothing is being saved, so that it is seen
/// without opening the menu.
const NOT_RECORDING: &str = "Not recording";

pub struct TrayMenu<R: Runtime> {
    menu: Menu<R>,
    today: MenuItem<R>,
    /// The notices between the total and Permissions.
    notices: Mutex<Vec<(&'static str, MenuItem<R>)>>,
}

impl<R: Runtime> TrayMenu<R> {
    pub fn new(app: &AppHandle<R>) -> tauri::Result<Self> {
        let today = MenuItem::with_id(app, "today", "Today: —", false, None::<&str>)?;
        let permissions =
            MenuItem::with_id(app, PERMISSIONS_ITEM, "Permissions…", true, None::<&str>)?;
        let quit = MenuItem::with_id(app, QUIT_ITEM, "Quit", true, None::<&str>)?;
        let menu = Menu::with_items(app, &[&today, &permissions, &quit])?;
        Ok(Self {
            menu,
            today,
            notices: Mutex::default(),
        })
    }

    pub fn menu(&self) -> &Menu<R> {
        &self.menu
    }

    /// Brings the menu and the text next to the icon up to date. Call it on the
    /// main thread only: from another one every change waits for the main
    /// thread, which may be waiting for the lock held here.
    pub fn show(&self, app: &AppHandle<R>, view: &View) -> tauri::Result<()> {
        self.today.set_text(&view.today)?;
        if let Some(tray) = app.tray_by_id(TRAY) {
            tray.set_title(view.trouble.map(|_| NOT_RECORDING))?;
        }

        let wanted = view.notices();
        let mut shown = self.notices.lock().unwrap_or_else(PoisonError::into_inner);
        if shown
            .iter()
            .map(|(text, _)| *text)
            .eq(wanted.iter().copied())
        {
            return Ok(());
        }
        for (_, item) in shown.drain(..) {
            self.menu.remove(&item)?;
        }
        // After the total, which is the first item.
        for (position, text) in (1..).zip(wanted) {
            let item = MenuItem::new(app, text, false, None::<&str>)?;
            self.menu.insert(&item, position)?;
            shown.push((text, item));
        }
        Ok(())
    }
}
