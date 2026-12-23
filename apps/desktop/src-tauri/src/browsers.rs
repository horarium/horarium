//! Changing which browsers are recorded although their private windows cannot
//! be detected (ADR-0021).

use std::fs;
use std::io;
use std::path::Path;

use crate::platform::BrowserPolicy;

/// Opts `bundle_id` in or out of the running collector and the file at `path`.
///
/// Opting in needs `acknowledged`: the screen passes it only after it has said
/// that private windows of this browser will be recorded too, and that a site
/// on the exclusion list can be missed where no address is available.
///
/// The change is made to what the running collector uses, never to what the
/// file says now, so an opt-out cannot switch another browser on. Opting out
/// is applied before it is saved, and opting in after, and an unreadable file
/// is left alone by an opt-in and replaced by an opt-out, which only records
/// less. An opt-out that cannot be saved removes the file, so that a restart
/// does not record the browser again. Changes run one at a time.
pub fn change(
    policy: &BrowserPolicy,
    path: &Path,
    bundle_id: &str,
    record: bool,
    acknowledged: bool,
) -> Result<(), String> {
    if record && !acknowledged {
        return Err("the consequences of recording a browser must be acknowledged".to_owned());
    }
    let _only = policy.begin_change();
    let mut next = policy.current();
    next.set(bundle_id, record).map_err(|e| e.to_string())?;
    if record {
        // A file that cannot be used is reported, not replaced.
        horarium_commands::load_browser_opt_in(path).map_err(|e| e.to_string())?;
        // What is shown as on is saved first.
        horarium_commands::save_browser_opt_in(path, &next).map_err(|e| e.to_string())?;
        policy.apply(&next);
        Ok(())
    } else {
        // What is shown as off stops being recorded first.
        policy.apply(&next);
        horarium_commands::save_browser_opt_in(path, &next).map_err(|error| not_saved(path, &error))
    }
}

/// After a failed opt-out save the old file would record the browser again at
/// the next start. No file means nothing is opted in, which only records less.
fn not_saved(path: &Path, error: &dyn std::fmt::Display) -> String {
    match fs::remove_file(path) {
        Err(removal) if removal.kind() != io::ErrorKind::NotFound => format!(
            "recording stopped, but the choice could not be saved ({error}): \
             the browser can be recorded again after a restart"
        ),
        _ => format!(
            "recording stopped, but the choice could not be saved ({error}): \
             after a restart no browser is recorded until it is opted in again"
        ),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::Arc;
    use std::thread;

    use horarium_commands::{BrowserOptIn, load_browser_opt_in};
    use tempfile::TempDir;

    use super::*;
    use crate::platform;

    const SAFARI: &str = "com.apple.Safari";
    const FIREFOX: &str = "org.mozilla.firefox";

    fn policy(opted_in: &[&str]) -> BrowserPolicy {
        let mut opt_in = BrowserOptIn::none();
        for id in opted_in {
            opt_in.set(id, true).expect("set");
        }
        platform::collector(&opt_in, &[]).1
    }

    fn ids(opt_in: &BrowserOptIn) -> Vec<&str> {
        opt_in.bundle_ids().collect()
    }

    #[test]
    fn opting_in_needs_the_acknowledgement() {
        let directory = TempDir::new().expect("directory");
        let path = directory.path().join("browsers.json");
        let policy = policy(&[]);
        assert!(change(&policy, &path, SAFARI, true, false).is_err());
        assert!(!path.exists());
        assert_eq!(policy.current(), BrowserOptIn::none());
        change(&policy, &path, SAFARI, true, true).expect("opt in");
        assert_eq!(ids(&policy.current()), [SAFARI]);
        assert_eq!(ids(&load_browser_opt_in(&path).expect("load")), [SAFARI]);
    }

    #[test]
    fn an_opt_out_does_not_take_up_what_the_file_says_now() {
        let directory = TempDir::new().expect("directory");
        let path = directory.path().join("browsers.json");
        // The app runs with Firefox opted in; the file is edited meanwhile.
        let policy = policy(&[FIREFOX]);
        let mut edited = BrowserOptIn::none();
        edited.set(SAFARI, true).expect("set");
        edited.set(FIREFOX, true).expect("set");
        horarium_commands::save_browser_opt_in(&path, &edited).expect("save");

        change(&policy, &path, FIREFOX, false, false).expect("opt out");
        assert_eq!(policy.current(), BrowserOptIn::none());
        assert_eq!(
            load_browser_opt_in(&path).expect("load"),
            BrowserOptIn::none()
        );
    }

    #[test]
    fn an_unreadable_file_stops_an_opt_in_and_is_replaced_by_an_opt_out() {
        let directory = TempDir::new().expect("directory");
        let path = directory.path().join("browsers.json");
        fs::write(&path, "not json").expect("write");
        #[cfg(unix)]
        fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o600))
            .expect("mode");
        let policy = policy(&[]);
        assert!(change(&policy, &path, SAFARI, true, true).is_err());
        assert_eq!(policy.current(), BrowserOptIn::none());
        assert_eq!(fs::read_to_string(&path).expect("read"), "not json");

        change(&policy, &path, SAFARI, false, false).expect("opt out");
        assert_eq!(
            load_browser_opt_in(&path).expect("load"),
            BrowserOptIn::none()
        );
    }

    #[test]
    fn an_opt_out_that_cannot_be_saved_is_not_undone_by_a_restart() {
        let directory = TempDir::new().expect("directory");
        let path = directory.path().join("browsers.json");
        let policy = policy(&[]);
        change(&policy, &path, SAFARI, true, true).expect("opt in");
        // A directory in place of the temporary file makes the save fail.
        fs::create_dir(directory.path().join("browsers.json.tmp")).expect("block");

        let error = change(&policy, &path, SAFARI, false, false).expect_err("not saved");
        assert!(error.contains("no browser is recorded"), "{error}");
        assert_eq!(policy.current(), BrowserOptIn::none());
        assert!(!path.exists());
        assert_eq!(
            load_browser_opt_in(&path).expect("load"),
            BrowserOptIn::none()
        );
    }

    #[test]
    fn overlapping_changes_keep_every_one() {
        let directory = TempDir::new().expect("directory");
        let path = Arc::new(directory.path().join("browsers.json"));
        let policy = policy(&[SAFARI]);
        let handles: Vec<_> = (0..8)
            .map(|n| {
                let (policy, path) = (policy.clone(), Arc::clone(&path));
                thread::spawn(move || {
                    let id = format!("com.example.browser{n}");
                    change(&policy, &path, &id, true, true).expect("opt in");
                })
            })
            .collect();
        let out = {
            let (policy, path) = (policy.clone(), Arc::clone(&path));
            thread::spawn(move || change(&policy, &path, SAFARI, false, false).expect("opt out"))
        };
        for handle in handles {
            handle.join().expect("join");
        }
        out.join().expect("join");
        let live = policy.current();
        assert_eq!(live.bundle_ids().count(), 8);
        assert!(!live.contains(SAFARI));
        assert_eq!(load_browser_opt_in(&path).expect("load"), live);
    }
}
