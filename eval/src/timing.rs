//! Conversion of a Timing export (Reports → Raw App Usage → JSON) into the
//! dataset format of `eval/README.md`.
//!
//! The export holds real window titles, URLs and paths. Nothing here sends them
//! anywhere or prints them: error messages name a record by its position only.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::dataset::{Activity, Day, FORMAT_VERSION, Group, NONE, Project};

const SECONDS_PER_DAY: i64 = 86_400;
/// The longest day the runner accepts: one with a daylight saving transition.
const MAX_DAY_SECONDS: u64 = 86_400 + 3_600;
/// Entity keys longer than this are cut, so a long title does not become a key
/// of several kilobytes.
const MAX_KEY_CHARS: usize = 200;
/// How many URL path segments go into an entity key.
const URL_SEGMENTS: usize = 2;
/// The longest file extension `directory` recognises (`.numbers`, `.keynote`).
const MAX_EXTENSION_CHARS: usize = 8;

/// One record of the export. Fields this importer does not use, such as
/// `device`, `id` or `containingTaskActivityID`, are ignored.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    #[serde(default)]
    pub activity_title: Option<String>,
    pub application: String,
    /// A URL, a file path or an application-specific location.
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub project: Option<String>,
    pub start_date: String,
    pub duration: String,
}

/// What to do with time that has no Timing project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unlabeled {
    /// Leave it out of the dataset.
    Skip,
    /// Keep it with the gold label `none`.
    None,
}

/// Purity of one group: how much of its time carries its gold label.
#[derive(Debug, Clone, Serialize)]
pub struct GroupPurity {
    pub date: String,
    pub entity: String,
    pub gold: String,
    pub seconds: u64,
    pub purity: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct PurityBucket {
    /// Lowest purity in the bucket, inclusive.
    pub from: f64,
    /// Highest purity in the bucket: inclusive for the top bucket, exclusive
    /// for the others.
    pub to: f64,
    pub groups: usize,
    pub seconds: u64,
}

/// Written next to the dataset as `import-summary.json`. The harness does not
/// read it.
#[derive(Debug, Clone, Serialize)]
pub struct Summary {
    pub records: usize,
    pub records_used: usize,
    pub unlabeled: &'static str,
    pub utc_offset_minutes: i32,
    pub days: usize,
    pub groups: usize,
    pub seconds: u64,
    /// Time that carries its group's gold label, divided by all time: the
    /// highest `time_correct.share` a model can reach on this dataset.
    pub purity_ceiling: f64,
    pub purity_buckets: Vec<PurityBucket>,
    pub group_purity: Vec<GroupPurity>,
}

/// A dataset ready to be written.
#[derive(Debug)]
pub struct Import {
    pub name: String,
    pub projects: Vec<Project>,
    pub days: Vec<Day>,
    pub summary: Summary,
}

#[derive(Debug, Serialize)]
pub struct Manifest<'a> {
    pub format_version: u32,
    pub name: &'a str,
    pub projects: &'a [Project],
}

impl Import {
    #[must_use]
    pub fn manifest(&self) -> Manifest<'_> {
        Manifest {
            format_version: FORMAT_VERSION,
            name: &self.name,
            projects: &self.projects,
        }
    }
}

/// Builds the dataset from the records of an export.
///
/// # Errors
///
/// Returns a message naming the record (by its index) whose date or duration
/// cannot be read, or saying that no time is left to score.
pub fn import(
    records: &[Record],
    unlabeled: Unlabeled,
    utc_offset_minutes: i32,
    name: &str,
) -> Result<Import, String> {
    let Accumulated {
        groups,
        project_seconds,
        records_used,
    } = accumulate(records, unlabeled, utc_offset_minutes)?;
    if project_seconds.is_empty() {
        return Err("no time to score: no record has a Timing project".into());
    }

    // Project ids p1, p2, … in order of labeled time, so ids carry no names.
    let mut names: Vec<(String, u64)> = project_seconds.into_iter().collect();
    names.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let ids: HashMap<String, String> = names
        .iter()
        .enumerate()
        .map(|(i, (name, _))| (name.clone(), format!("p{}", i + 1)))
        .collect();
    let projects = names
        .iter()
        .map(|(name, _)| Project {
            id: ids[name].clone(),
            name: name.clone(),
            description: String::new(),
        })
        .collect();

    let mut days: BTreeMap<String, Vec<Group>> = BTreeMap::new();
    let mut group_purity = Vec::new();
    for ((date, entity), acc) in groups {
        let total: u64 = acc.labels.values().sum();
        let Some((label, majority)) = majority_label(&acc.labels) else {
            continue;
        };
        let gold = match label {
            Label::None => NONE.to_string(),
            Label::Project(name) => ids[name].clone(),
        };
        let mut activities: Vec<Activity> = acc
            .activities
            .into_iter()
            .map(|(key, seconds)| key.into_activity(seconds))
            .collect();
        activities.sort_by_key(|a| std::cmp::Reverse(a.seconds));
        #[allow(clippy::cast_precision_loss)]
        let purity = majority as f64 / total as f64;
        group_purity.push(GroupPurity {
            date: date.clone(),
            entity: entity.clone(),
            gold: gold.clone(),
            seconds: total,
            purity,
        });
        days.entry(date).or_default().push(Group {
            entity,
            gold,
            activities,
        });
    }

    let days: Vec<Day> = days
        .into_iter()
        .map(|(date, mut groups)| {
            groups.sort_by(|a, b| {
                b.seconds()
                    .cmp(&a.seconds())
                    .then_with(|| a.entity.cmp(&b.entity))
            });
            Day { date, groups }
        })
        .collect();
    check_days(&days)?;

    let summary = summarize(
        records.len(),
        records_used,
        unlabeled,
        utc_offset_minutes,
        days.len(),
        group_purity,
    );
    Ok(Import {
        name: name.to_string(),
        projects,
        days,
        summary,
    })
}

/// Checks what the runner checks, before anything is written.
fn check_days(days: &[Day]) -> Result<(), String> {
    for day in days {
        let total: u64 = day.groups.iter().map(Group::seconds).sum();
        let longest = day
            .groups
            .iter()
            .flat_map(|g| &g.activities)
            .map(|a| a.seconds)
            .max()
            .unwrap_or(0);
        if total > MAX_DAY_SECONDS || longest > SECONDS_PER_DAY.unsigned_abs() {
            return Err(format!(
                "{}: the records add up to more than a day; do they overlap, for \
                 example because the export covers several devices?",
                day.date
            ));
        }
    }
    Ok(())
}

/// Time per day and entity, before gold labels are chosen.
struct Accumulated {
    /// Per day and entity: time per label, and time per distinct activity.
    groups: BTreeMap<(String, String), GroupAcc>,
    project_seconds: HashMap<String, u64>,
    records_used: usize,
}

fn accumulate(
    records: &[Record],
    unlabeled: Unlabeled,
    utc_offset_minutes: i32,
) -> Result<Accumulated, String> {
    let mut groups: BTreeMap<(String, String), GroupAcc> = BTreeMap::new();
    let mut project_seconds: HashMap<String, u64> = HashMap::new();
    let mut records_used = 0;

    for (index, record) in records.iter().enumerate() {
        let start = parse_timestamp(&record.start_date)
            .ok_or_else(|| format!("record {index}: startDate is not an ISO 8601 timestamp"))?;
        let duration = parse_duration(&record.duration)
            .ok_or_else(|| format!("record {index}: duration is not H:MM:SS"))?;
        if duration > SECONDS_PER_DAY.unsigned_abs() {
            return Err(format!("record {index}: duration is longer than a day"));
        }
        let project = record
            .project
            .as_deref()
            .map(str::trim)
            .filter(|p| !p.is_empty());
        if duration == 0 || (project.is_none() && unlabeled == Unlabeled::Skip) {
            continue;
        }
        records_used += 1;
        let entity = entity_key(record);
        let activity = ActivityKey::of(&to_activity(record));
        let label = project.map_or(Label::None, |p| Label::Project(p.to_string()));
        let local = start + i64::from(utc_offset_minutes) * 60;
        for (date, seconds) in split_by_day(local, duration) {
            let group = groups.entry((date, entity.clone())).or_default();
            *group.labels.entry(label.clone()).or_default() += seconds;
            *group.activities.entry(activity.clone()).or_default() += seconds;
            if let Some(p) = project {
                *project_seconds.entry(p.to_string()).or_default() += seconds;
            }
        }
    }
    Ok(Accumulated {
        groups,
        project_seconds,
        records_used,
    })
}

fn summarize(
    records: usize,
    records_used: usize,
    unlabeled: Unlabeled,
    utc_offset_minutes: i32,
    days: usize,
    group_purity: Vec<GroupPurity>,
) -> Summary {
    let seconds: u64 = group_purity.iter().map(|g| g.seconds).sum();
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )]
    let majority: f64 = group_purity
        .iter()
        .map(|g| (g.purity * g.seconds as f64).round())
        .sum();
    let mut buckets: Vec<PurityBucket> = [(1.0, 1.0), (0.9, 1.0), (0.75, 0.9), (0.5, 0.75)]
        .into_iter()
        .chain([(0.0, 0.5)])
        .map(|(from, to)| PurityBucket {
            from,
            to,
            groups: 0,
            seconds: 0,
        })
        .collect();
    for group in &group_purity {
        let bucket = buckets
            .iter_mut()
            .find(|b| {
                if (b.from - 1.0).abs() < f64::EPSILON {
                    group.purity >= 1.0
                } else {
                    group.purity >= b.from && group.purity < b.to
                }
            })
            .expect("buckets cover 0..=1");
        bucket.groups += 1;
        bucket.seconds += group.seconds;
    }
    #[allow(clippy::cast_precision_loss)]
    let purity_ceiling = if seconds == 0 {
        0.0
    } else {
        majority / seconds as f64
    };
    Summary {
        records,
        records_used,
        unlabeled: match unlabeled {
            Unlabeled::Skip => "skip",
            Unlabeled::None => "none",
        },
        utc_offset_minutes,
        days,
        groups: group_purity.len(),
        seconds,
        purity_ceiling,
        purity_buckets: buckets,
        group_purity,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Label {
    None,
    Project(String),
}

/// The label with the most time. On a tie a project wins over no project, and
/// between projects the first by name.
fn majority_label(labels: &BTreeMap<Label, u64>) -> Option<(&Label, u64)> {
    labels
        .iter()
        .fold(None::<(&Label, u64)>, |best, (label, &s)| match best {
            Some((b_label, b)) if b > s || (b == s && *b_label != Label::None) => best,
            _ => Some((label, s)),
        })
}

#[derive(Debug, Default)]
struct GroupAcc {
    labels: BTreeMap<Label, u64>,
    activities: BTreeMap<ActivityKey, u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct ActivityKey {
    app: String,
    title: String,
    url: Option<String>,
    path: Option<String>,
}

impl ActivityKey {
    fn of(activity: &Activity) -> Self {
        Self {
            app: activity.app.clone(),
            title: activity.title.clone(),
            url: activity.url.clone(),
            path: activity.path.clone(),
        }
    }

    fn into_activity(self, seconds: u64) -> Activity {
        Activity {
            app: self.app,
            title: self.title,
            url: self.url,
            path: self.path,
            seconds,
        }
    }
}

fn to_activity(record: &Record) -> Activity {
    let path = record
        .path
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty());
    let (url, path) = match path {
        Some(p) if is_url(p) => (Some(p.to_string()), None),
        Some(p) => (None, Some(p.to_string())),
        None => (None, None),
    };
    Activity {
        app: record.application.trim().to_string(),
        title: record.activity_title.clone().unwrap_or_default(),
        url,
        path,
        seconds: 0,
    }
}

fn is_url(path: &str) -> bool {
    path.contains("://") && !path.starts_with("file://")
}

fn is_file_path(path: &str) -> bool {
    path.starts_with('/') || path.starts_with("~/") || path.starts_with("file://")
}

/// The entity a record belongs to:
///
/// - a URL: application, host without `www.`, and the first path segments
///   (segments of one or two characters, such as `u` or `0`, are skipped);
/// - a file path: application and the document's directory;
/// - another location (a chat or a mailbox, as some applications report it):
///   application and the cleaned location;
/// - otherwise application and the cleaned title, or the application alone.
#[must_use]
pub fn entity_key(record: &Record) -> String {
    let app = record.application.trim();
    let path = record
        .path
        .as_deref()
        .map(str::trim)
        .filter(|p| !p.is_empty());
    let key = match path {
        Some(p) if is_url(p) => format!("{app}:url:{}", url_identity(p)),
        Some(p) if is_file_path(p) => format!("{app}:dir:{}", directory(p)),
        Some(p) if !clean_title(p, app).is_empty() => {
            format!("{app}:path:{}", clean_title(p, app).to_lowercase())
        }
        _ => {
            let title = clean_title(record.activity_title.as_deref().unwrap_or(""), app);
            if title.is_empty() {
                format!("{app}:app")
            } else {
                format!("{app}:title:{}", title.to_lowercase())
            }
        }
    };
    truncate_chars(&key, MAX_KEY_CHARS)
}

fn url_identity(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let end = rest.find(['?', '#']).unwrap_or(rest.len());
    let rest = &rest[..end];
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    let host = host.to_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let segments: Vec<&str> = path
        .split('/')
        .filter(|s| s.chars().count() > 2)
        .take(URL_SEGMENTS)
        .collect();
    if segments.is_empty() {
        host.to_string()
    } else {
        format!("{host}/{}", segments.join("/"))
    }
}

/// The directory of a document. A last component with an extension is taken
/// to be a file; anything else (a Terminal or Finder location) is a directory.
///
/// The export does not say whether a path is a file or a directory, so this is
/// a guess. An extension is up to eight characters with at least one letter
/// and no space (`.docx`, `.numbers`, `.keynote`); a numeric suffix such as
/// `v2.1` is not one. A directory named like a file (`acme.co`) is still taken
/// for a file, and its parent becomes the entity.
fn directory(path: &str) -> String {
    let path = path.strip_prefix("file://").unwrap_or(path);
    let path = path.trim_end_matches('/');
    match path.rsplit_once('/') {
        Some((parent, last)) if has_extension(last) => {
            if parent.is_empty() {
                "/".into()
            } else {
                parent.into()
            }
        }
        _ if path.is_empty() => "/".into(),
        _ => path.into(),
    }
}

fn has_extension(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(stem, ext)| {
        !stem.is_empty()
            && ext.chars().count() <= MAX_EXTENSION_CHARS
            && ext.chars().any(char::is_alphabetic)
            && !ext.contains(' ')
    })
}

/// Bidirectional and invisible formatting marks that differ between otherwise
/// equal titles.
fn is_invisible(c: char) -> bool {
    matches!(
        c,
        '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' | '\u{FEFF}'
    )
}

/// A title with the parts that change while the thing stays the same removed:
/// invisible marks, unread counters such as `(3)`, leading unread markers, and
/// a trailing ` - <application>` with whatever follows it (a browser profile).
#[must_use]
pub fn clean_title(title: &str, app: &str) -> String {
    let text: String = title
        .chars()
        .filter(|c| !is_invisible(*c))
        .map(|c| if c == '\u{00A0}' { ' ' } else { c })
        .collect();
    let text = strip_app_suffix(&text, app);
    let text = remove_counters(&text);
    let text =
        text.trim_start_matches(|c: char| matches!(c, '•' | '●' | '◉' | '*') || c.is_whitespace());
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn strip_app_suffix(text: &str, app: &str) -> String {
    const SEPARATORS: [&str; 3] = [" - ", " — ", " – "];
    let app = app.trim();
    if app.is_empty() {
        return text.to_string();
    }
    let app_lower = app.to_lowercase();
    for separator in SEPARATORS {
        for (at, _) in text.match_indices(separator) {
            let tail = &text[at + separator.len()..];
            // `get` returns `None` off a character boundary, so a title whose
            // characters have other byte lengths than the name cannot panic.
            let Some(name) = tail.get(..app.len()) else {
                continue;
            };
            let after = &tail[app.len()..];
            if name.to_lowercase() == app_lower
                && (after.is_empty() || SEPARATORS.iter().any(|s| after.starts_with(s)))
            {
                return text[..at].to_string();
            }
        }
    }
    text.to_string()
}

/// Longest counter that is removed. Four digits are kept, so a year such as
/// `Report (2024)` stays part of the title.
const MAX_COUNTER_DIGITS: usize = 3;

/// Removes `(<digits>)` with up to [`MAX_COUNTER_DIGITS`] digits anywhere in
/// the text.
fn remove_counters(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('(') {
        let after = &rest[open + 1..];
        let digits = after.chars().take_while(char::is_ascii_digit).count();
        if (1..=MAX_COUNTER_DIGITS).contains(&digits) && after[digits..].starts_with(')') {
            out.push_str(&rest[..open]);
            rest = &after[digits + 1..];
        } else {
            out.push_str(&rest[..=open]);
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

fn truncate_chars(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((at, _)) => text[..at].to_string(),
        None => text.to_string(),
    }
}

/// `H:MM:SS` (hours may have more digits) as seconds.
#[must_use]
pub fn parse_duration(text: &str) -> Option<u64> {
    let mut parts = text.trim().split(':');
    let (h, m, s) = (parts.next()?, parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let number = |p: &str| -> Option<u64> {
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        p.parse().ok()
    };
    let (h, m, s) = (number(h)?, number(m)?, number(s)?);
    if m >= 60 || s >= 60 {
        return None;
    }
    h.checked_mul(3600)?.checked_add(m * 60 + s)
}

/// An ISO 8601 timestamp with a time zone (`Z`, `±HH:MM` or `±HHMM`) as Unix
/// seconds. Fractions of a second are dropped.
#[must_use]
pub fn parse_timestamp(text: &str) -> Option<i64> {
    let text = text.trim();
    let b = text.as_bytes();
    if b.len() < 20
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
    {
        return None;
    }
    let num = |range: std::ops::Range<usize>| -> Option<i64> {
        let part = text.get(range)?;
        if !part.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        part.parse().ok()
    };
    let (year, month, day) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (hour, minute, second) = (num(11..13)?, num(14..16)?, num(17..19)?);
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    let mut zone = &text[19..];
    if let Some(fraction) = zone.strip_prefix('.') {
        let digits = fraction.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        zone = &fraction[digits..];
    }
    let offset = parse_offset(zone)?;
    let days = days_from_civil(year, month, day);
    // `2026-02-30` would otherwise roll over into March.
    if civil_from_days(days) != (year, month, day) {
        return None;
    }
    Some(days * SECONDS_PER_DAY + hour * 3600 + minute * 60 + second - i64::from(offset) * 60)
}

/// `Z`, `±HH:MM` or `±HHMM` as minutes east of UTC.
#[must_use]
pub fn parse_offset(text: &str) -> Option<i32> {
    if text == "Z" {
        return Some(0);
    }
    let sign = match text.as_bytes().first()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let digits: String = text[1..].chars().filter(|c| *c != ':').collect();
    let colon_ok = match text.len() {
        6 => text.as_bytes()[3] == b':',
        5 => true,
        _ => false,
    };
    if !colon_ok || digits.len() != 4 || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let hours: i32 = digits[..2].parse().ok()?;
    let minutes: i32 = digits[2..].parse().ok()?;
    if hours > 18 || minutes > 59 {
        return None;
    }
    Some(sign * (hours * 60 + minutes))
}

/// Days since 1970-01-01 (H. Hinnant's algorithm).
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

fn date_of(local_seconds: i64) -> String {
    let (y, m, d) = civil_from_days(local_seconds.div_euclid(SECONDS_PER_DAY));
    format!("{y:04}-{m:02}-{d:02}")
}

/// Splits `duration` seconds from local time `start` at local midnights.
#[must_use]
pub fn split_by_day(start: i64, duration: u64) -> Vec<(String, u64)> {
    let mut parts = Vec::new();
    let mut at = start;
    let mut left = i64::try_from(duration).unwrap_or(i64::MAX);
    while left > 0 {
        let midnight = (at.div_euclid(SECONDS_PER_DAY) + 1) * SECONDS_PER_DAY;
        let take = left.min(midnight - at);
        parts.push((date_of(at), u64::try_from(take).unwrap_or(0)));
        at += take;
        left -= take;
    }
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(app: &str, title: Option<&str>, path: Option<&str>) -> Record {
        Record {
            activity_title: title.map(str::to_string),
            application: app.into(),
            path: path.map(str::to_string),
            project: None,
            start_date: "2026-03-02T09:00:00Z".into(),
            duration: "0:01:00".into(),
        }
    }

    #[test]
    fn urls_group_by_host_and_first_segments() {
        let key = |url| entity_key(&record("Safari", Some("x"), Some(url)));
        assert_eq!(
            key("https://www.GitHub.com/acme/shop/pull/42?tab=files#diff"),
            "Safari:url:github.com/acme/shop"
        );
        assert_eq!(
            key("https://docs.example.com/document/d/abc123def/edit"),
            "Safari:url:docs.example.com/document/abc123def"
        );
        assert_eq!(
            key("https://mail.example.com/mail/u/0/#inbox"),
            "Safari:url:mail.example.com/mail"
        );
        assert_eq!(key("https://user@example.com"), "Safari:url:example.com");
    }

    #[test]
    fn files_group_by_directory() {
        let key = |path| entity_key(&record("Word", Some("x"), Some(path)));
        assert_eq!(
            key("/Users/a/Clients/Acme/plan.docx"),
            "Word:dir:/Users/a/Clients/Acme"
        );
        assert_eq!(
            key("/Users/a/Projects/shop/"),
            "Word:dir:/Users/a/Projects/shop"
        );
        assert_eq!(key("file:///notes.txt"), "Word:dir:/");
        // Long extensions are files; numeric suffixes are directories.
        assert_eq!(
            key("/Users/a/Clients/Acme/budget.numbers"),
            "Word:dir:/Users/a/Clients/Acme"
        );
        assert_eq!(
            key("/Users/a/Clients/Acme/pitch.keynote"),
            "Word:dir:/Users/a/Clients/Acme"
        );
        assert_eq!(
            key("/Users/a/Projects/v2.1"),
            "Word:dir:/Users/a/Projects/v2.1"
        );
        // The known limit: a directory named like a file is taken for a file.
        assert_eq!(key("/Users/a/Clients/acme.co"), "Word:dir:/Users/a/Clients");
    }

    #[test]
    fn application_is_trimmed_in_key_and_activity() {
        let padded = record(" Word ", Some("x"), Some("/a/b.docx"));
        let plain = record("Word", Some("x"), Some("/a/b.docx"));
        assert_eq!(entity_key(&padded), entity_key(&plain));
        assert_eq!(
            ActivityKey::of(&to_activity(&padded)),
            ActivityKey::of(&to_activity(&plain))
        );
    }

    #[test]
    fn other_locations_and_titles_are_cleaned() {
        assert_eq!(
            entity_key(&record("Chat", Some("x"), Some("Acme ▸ general (4)"))),
            "Chat:path:acme ▸ general"
        );
        assert_eq!(
            entity_key(&record(
                "Mail",
                Some("\u{2066}Inbox (12)\u{2069} – Mail"),
                None
            )),
            "Mail:title:inbox"
        );
        assert_eq!(entity_key(&record("Clock", None, None)), "Clock:app");
        assert_eq!(
            entity_key(&record("Clock", Some(" (3) "), None)),
            "Clock:app"
        );
    }

    #[test]
    fn clean_title_strips_app_suffix_and_profile() {
        assert_eq!(
            clean_title("(3) Plan - Google Chrome - Work", "Google Chrome"),
            "Plan"
        );
        assert_eq!(clean_title("• Draft \u{200E}notes", "Notes"), "Draft notes");
        // An application name inside the title is kept.
        assert_eq!(
            clean_title("Notes - Notes app review - Docs", "Notes"),
            "Notes - Notes app review - Docs"
        );
        assert_eq!(clean_title("Budget (draft) (2)", "X"), "Budget (draft)");
        assert_eq!(clean_title("Inbox (999)", "X"), "Inbox");
    }

    #[test]
    fn a_year_in_a_title_is_not_a_counter() {
        assert_eq!(clean_title("Report (2024)", "X"), "Report (2024)");
        assert_ne!(
            clean_title("Report (2024)", "X"),
            clean_title("Report (2025)", "X")
        );
    }

    #[test]
    fn a_tie_goes_to_a_project() {
        let project = |name: &str| Label::Project(name.into());
        let labels = BTreeMap::from([(Label::None, 60), (project("b"), 60), (project("a"), 60)]);
        assert_eq!(majority_label(&labels), Some((&project("a"), 60)));
        let labels = BTreeMap::from([(Label::None, 61), (project("a"), 60)]);
        assert_eq!(majority_label(&labels), Some((&Label::None, 61)));
        assert_eq!(majority_label(&BTreeMap::new()), None);
    }

    #[test]
    fn long_keys_are_cut_on_a_character_boundary() {
        let title = "é".repeat(500);
        let key = entity_key(&record("A", Some(&title), None));
        assert_eq!(key.chars().count(), MAX_KEY_CHARS);
    }

    fn timed(start: &str, duration: &str) -> Record {
        Record {
            project: Some("P".into()),
            start_date: start.into(),
            duration: duration.into(),
            ..record("App", Some("t"), None)
        }
    }

    #[test]
    fn overlapping_records_that_overfill_a_day_are_refused() {
        let records = [
            timed("2026-03-02T00:00:00Z", "14:00:00"),
            timed("2026-03-02T00:00:00Z", "13:00:00"),
        ];
        let error = import(&records, Unlabeled::Skip, 0, "n").expect_err("over-full day");
        assert!(error.starts_with("2026-03-02: "), "{error}");
        let error = import(
            &[timed("2026-03-02T00:00:00Z", "99999999:00:00")],
            Unlabeled::Skip,
            0,
            "n",
        )
        .expect_err("too long");
        assert_eq!(error, "record 0: duration is longer than a day");
    }

    #[test]
    fn app_suffix_with_case_changing_characters_does_not_panic() {
        assert_eq!(clean_title("İİ - \u{212A}", "k"), "İİ - \u{212A}");
        assert_eq!(clean_title("Plan - \u{212A}", "\u{212A}"), "Plan");
        assert_eq!(clean_title("Plan - SAFARI", "Safari"), "Plan");
    }

    #[test]
    fn durations() {
        assert_eq!(parse_duration("0:00:04"), Some(4));
        assert_eq!(parse_duration("12:34:56"), Some(45_296));
        for bad in [
            "",
            "1:2",
            "0:60:00",
            "0:00:60",
            "a:00:00",
            "-1:00:00",
            "1:00:00:00",
        ] {
            assert_eq!(parse_duration(bad), None, "{bad}");
        }
    }

    #[test]
    fn timestamps_and_offsets() {
        assert_eq!(parse_timestamp("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_timestamp("2026-11-01T12:19:41Z"), Some(1_793_535_581));
        assert_eq!(
            parse_timestamp("2026-11-01T13:19:41.250+01:00"),
            Some(1_793_535_581)
        );
        assert_eq!(
            parse_timestamp("2026-11-01T07:19:41-0500"),
            Some(1_793_535_581)
        );
        for bad in [
            "2026-11-01 12:19:41Z",
            "2026-11-01T12:19:41",
            "2026-13-01T00:00:00Z",
            "x",
        ] {
            assert_eq!(parse_timestamp(bad), None, "{bad}");
        }
        assert_eq!(parse_offset("+01:00"), Some(60));
        assert_eq!(parse_offset("-0930"), Some(-570));
        assert_eq!(parse_offset("+1:00"), None);
    }

    #[test]
    fn civil_round_trip() {
        for days in [-1, 0, 59, 365, 10_957, 20_758, 100_000] {
            let (y, m, d) = civil_from_days(days);
            assert_eq!(days_from_civil(y, m, d), days);
        }
    }

    #[test]
    fn time_is_split_at_local_midnight() {
        let start = parse_timestamp("2026-03-02T23:59:00Z").expect("timestamp");
        assert_eq!(
            split_by_day(start, 180),
            vec![
                ("2026-03-02".to_string(), 60),
                ("2026-03-03".to_string(), 120)
            ]
        );
        assert_eq!(split_by_day(start, 0), Vec::new());
    }
}
