//! The labeled dataset format. It is described in `eval/README.md`.

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// The version of the on-disk format that this build reads.
pub const FORMAT_VERSION: u32 = 1;

/// The answer "this time belongs to no project".
pub const NONE: &str = "none";
/// The answer "this is work for a project that does not exist yet".
pub const NEW: &str = "new";

const SECONDS_PER_DAY: u64 = 86_400;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Project {
    pub id: String,
    pub name: String,
    pub description: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format_version: u32,
    name: String,
    projects: Vec<Project>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Activity {
    pub app: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub seconds: u64,
}

/// All activities of one entity on one day: the unit of a model decision.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Group {
    pub entity: String,
    /// A project id, [`NONE`] or [`NEW`].
    pub gold: String,
    pub activities: Vec<Activity>,
}

impl Group {
    #[must_use]
    pub fn seconds(&self) -> u64 {
        self.activities.iter().map(|a| a.seconds).sum()
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Day {
    pub date: String,
    pub groups: Vec<Group>,
}

#[derive(Debug)]
pub struct Dataset {
    pub name: String,
    pub projects: Vec<Project>,
    /// Sorted by date.
    pub days: Vec<Day>,
}

impl Dataset {
    /// Checks that the days are in strictly increasing date order, which
    /// [`Dataset::load`] guarantees and few-shot examples rely on: the days
    /// before an index are then exactly the earlier dates.
    ///
    /// # Errors
    ///
    /// Names the first pair of days out of order or with the same date.
    pub fn check_order(&self) -> Result<(), String> {
        // Dates are checked calendar dates `YYYY-MM-DD`, so string order is
        // date order.
        match self.days.windows(2).find(|w| w[0].date >= w[1].date) {
            Some(w) if w[0].date == w[1].date => {
                Err(format!("two days have the same date: {}", w[0].date))
            }
            Some(w) => Err(format!(
                "days are not in increasing date order: {} before {}",
                w[0].date, w[1].date
            )),
            None => Ok(()),
        }
    }

    /// Reads `<dir>/dataset.json` and every `<dir>/days/*.json`.
    ///
    /// # Errors
    ///
    /// Returns a message that names the file and the problem when a file cannot
    /// be read or parsed, or when the labels are inconsistent.
    pub fn load(dir: &Path) -> Result<Self, String> {
        let manifest: Manifest = read_json(&dir.join("dataset.json"))?;
        if manifest.format_version != FORMAT_VERSION {
            return Err(format!(
                "unsupported format_version {} (this build reads {FORMAT_VERSION})",
                manifest.format_version
            ));
        }

        let mut ids = HashSet::new();
        for project in &manifest.projects {
            let id = project.id.as_str();
            if id.is_empty() || id == NONE || id == NEW {
                return Err(format!("project id {id:?} is empty or reserved"));
            }
            if !ids.insert(id) {
                return Err(format!("project id {id:?} is listed twice"));
            }
        }
        if ids.is_empty() {
            return Err("the dataset has no projects".into());
        }

        let days_dir = dir.join("days");
        let cannot_list = |e| format!("cannot list {}: {e}", days_dir.display());
        let mut files = Vec::new();
        for entry in fs::read_dir(&days_dir).map_err(cannot_list)? {
            let path = entry.map_err(cannot_list)?.path();
            if path.extension().is_some_and(|e| e == "json") {
                files.push(path);
            }
        }
        files.sort();

        let mut days = Vec::new();
        for file in files {
            let day: Day = read_json(&file)?;
            check_day(&day, &file, &ids).map_err(|e| format!("{}: {e}", file.display()))?;
            days.push(day);
        }
        if days.is_empty() {
            return Err(format!("no day files in {}", days_dir.display()));
        }

        Ok(Self {
            name: manifest.name,
            projects: manifest.projects,
            days,
        })
    }
}

fn check_day(day: &Day, file: &Path, ids: &HashSet<&str>) -> Result<(), String> {
    if file
        .file_stem()
        .is_none_or(|stem| stem != day.date.as_str())
    {
        return Err(format!("date {:?} does not match the file name", day.date));
    }
    if !is_calendar_date(&day.date) {
        return Err(format!(
            "date {:?} is not a calendar date YYYY-MM-DD",
            day.date
        ));
    }
    if day.groups.is_empty() {
        return Err("the day has no groups".into());
    }
    let mut entities = HashSet::new();
    let mut total: u64 = 0;
    for group in &day.groups {
        let entity = group.entity.as_str();
        if !entities.insert(entity) {
            return Err(format!("entity {entity:?} appears twice"));
        }
        let gold = group.gold.as_str();
        if gold != NONE && gold != NEW && !ids.contains(gold) {
            return Err(format!("{entity:?}: unknown gold project {gold:?}"));
        }
        if group.activities.is_empty() {
            return Err(format!("{entity:?}: no activities"));
        }
        for activity in &group.activities {
            if activity.seconds == 0 || activity.seconds > SECONDS_PER_DAY {
                return Err(format!("{entity:?}: seconds must be 1..={SECONDS_PER_DAY}"));
            }
            total = total.saturating_add(activity.seconds);
        }
    }
    // A day with a daylight saving transition lasts up to 25 hours.
    if total > SECONDS_PER_DAY + 3_600 {
        return Err(format!("{total} seconds do not fit into one day"));
    }
    Ok(())
}

/// Whether `date` is a real date in the form `YYYY-MM-DD`, so that
/// `2026-02-30` or `2026-2-3` is rejected.
fn is_calendar_date(date: &str) -> bool {
    let bytes = date.as_bytes();
    let shape = bytes.len() == 10
        && bytes.iter().enumerate().all(|(i, b)| match i {
            4 | 7 => *b == b'-',
            _ => b.is_ascii_digit(),
        });
    if !shape {
        return false;
    }
    let (Ok(year), Ok(month), Ok(day)) = (
        date[0..4].parse::<u32>(),
        date[5..7].parse::<u32>(),
        date[8..10].parse::<u32>(),
    ) else {
        return false;
    };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days_in_month = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days_in_month).contains(&day)
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T, String> {
    let text =
        fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::{Dataset, Day, is_calendar_date};

    fn dataset(dates: &[&str]) -> Dataset {
        Dataset {
            name: "order".into(),
            projects: Vec::new(),
            days: dates
                .iter()
                .map(|date| Day {
                    date: (*date).into(),
                    groups: Vec::new(),
                })
                .collect(),
        }
    }

    #[test]
    fn days_out_of_order_or_repeated_are_refused() {
        assert!(
            dataset(&["2026-11-02", "2026-11-03", "2026-12-01"])
                .check_order()
                .is_ok()
        );
        assert_eq!(
            dataset(&["2026-11-03", "2026-11-02"]).check_order(),
            Err("days are not in increasing date order: 2026-11-03 before 2026-11-02".into())
        );
        assert_eq!(
            dataset(&["2026-11-01", "2026-11-02", "2026-11-02"]).check_order(),
            Err("two days have the same date: 2026-11-02".into())
        );
    }

    #[test]
    fn accepts_real_dates_only() {
        for date in ["2026-03-02", "2024-02-29", "2000-02-29", "2026-12-31"] {
            assert!(is_calendar_date(date), "{date}");
        }
        for date in [
            "2026-02-30",
            "2026-02-29",
            "1900-02-29",
            "2026-13-01",
            "2026-00-10",
            "2026-04-31",
            "2026-01-00",
            "2026-2-03",
            "2026/02/03",
            "2026-02-0x",
            "+026-02-03",
            "",
            "2026-02-03T00",
        ] {
            assert!(!is_calendar_date(date), "{date}");
        }
    }
}
