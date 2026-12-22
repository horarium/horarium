//! What the window reads: today's total and rows, in the shape the UI's
//! TypeScript type is generated from. The UI never hand-copies it
//! (`ui/src/generated/TodayView.ts`).

use std::time::Duration;

use horarium_commands::Today;
use serde::Serialize;
use ts_rs::TS;

/// Today's active time and where it went.
#[derive(Debug, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct TodayView {
    /// All active time of the day, in whole seconds.
    pub total_seconds: u32,
    /// By application and window title, the longest first.
    #[ts(inline)]
    pub rows: Vec<TodayRowView>,
}

/// The active time spent in one window title of one application.
#[derive(Debug, PartialEq, Eq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(rename_all = "camelCase")]
pub struct TodayRowView {
    /// The application's name.
    pub app: String,
    /// The window title after the privacy filter. Untrusted text: the UI only
    /// ever shows it as text (invariant I8).
    pub title: Option<String>,
    /// The active time, in whole seconds.
    pub duration_seconds: u32,
}

impl TodayView {
    /// A day with nothing recorded.
    #[cfg(test)]
    pub const fn empty() -> Self {
        Self {
            total_seconds: 0,
            rows: Vec::new(),
        }
    }
}

impl From<Today> for TodayView {
    fn from(today: Today) -> Self {
        Self {
            total_seconds: seconds(today.total),
            rows: today
                .rows
                .into_iter()
                .map(|row| TodayRowView {
                    app: row.app.name,
                    title: row.window_title,
                    duration_seconds: seconds(row.duration),
                })
                .collect(),
        }
    }
}

/// Whole seconds, rounded down. A day has 86 400, so the cap is never reached.
fn seconds(duration: Duration) -> u32 {
    u32::try_from(duration.as_secs()).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::*;

    const GENERATED: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../ui/src/generated/TodayView.ts"
    );

    /// The types the UI imports are the ones this code serializes. Regenerate
    /// with `HORARIUM_WRITE_TYPES=1 cargo test --manifest-path
    /// apps/desktop/src-tauri/Cargo.toml generated_types`.
    #[test]
    fn the_generated_types_are_current() {
        let current = TodayView::export_to_string(&ts_rs::Config::default()).expect("export");
        if std::env::var_os("HORARIUM_WRITE_TYPES").is_some() {
            fs::create_dir_all(Path::new(GENERATED).parent().expect("directory")).expect("mkdir");
            fs::write(GENERATED, &current).expect("write");
        }
        let committed = fs::read_to_string(GENERATED).unwrap_or_default();
        assert_eq!(
            committed, current,
            "ui/src/generated/TodayView.ts is stale: regenerate it (see this test's comment)"
        );
    }

    #[test]
    fn the_wire_shape_is_camel_case_with_whole_seconds() {
        let view = TodayView {
            total_seconds: 90,
            rows: vec![TodayRowView {
                app: "Example Editor".to_owned(),
                title: None,
                duration_seconds: 61,
            }],
        };
        assert_eq!(
            serde_json::to_value(&view).expect("json"),
            serde_json::json!({
                "totalSeconds": 90,
                "rows": [{ "app": "Example Editor", "title": null, "durationSeconds": 61 }],
            })
        );
    }

    #[test]
    fn an_empty_day_has_no_rows() {
        let empty = TodayView {
            total_seconds: 0,
            rows: Vec::new(),
        };
        assert_eq!(TodayView::empty(), empty);
    }

    #[test]
    fn a_huge_duration_is_capped_not_wrapped() {
        assert_eq!(
            seconds(Duration::from_secs(u64::from(u32::MAX) + 5)),
            u32::MAX
        );
        assert_eq!(seconds(Duration::from_millis(61_999)), 61);
    }
}
