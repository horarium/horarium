//! Masking, line format and walk of the `ax_tree` example.
//!
//! The example prints one Accessibility window as a tree. Titles, values and
//! descriptions are untrusted window text (I8): by default they are printed as
//! a keyed hash and a length, never as the text itself. The walk and the
//! format live here so they can be tested on Linux with a synthetic tree.

use std::fmt::Write as _;
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::record;

/// Default `--max-depth`.
pub const DEFAULT_MAX_DEPTH: usize = 40;
/// Default `--max-nodes`.
pub const DEFAULT_MAX_NODES: usize = 5000;

/// How to call the example.
pub const USAGE: &str = "usage: ax_tree [--bundle-id ID] [--delay SECONDS] \
[--manual-accessibility] [--max-depth N] [--max-nodes N] [--show TEXT]... [--raw]";

/// Command line of the example.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    /// Application to read; the frontmost one when absent.
    pub bundle_id: Option<String>,
    /// Wait this long before reading, so a window can be brought forward.
    pub delay: Duration,
    /// Set `AXManualAccessibility` on the application before the walk.
    pub manual_accessibility: bool,
    /// Deepest level walked, counting the window as 0.
    pub max_depth: usize,
    /// Most elements visited.
    pub max_nodes: usize,
    /// Texts printed verbatim when they equal one of these exactly.
    pub show: Vec<String>,
    /// Print every text verbatim.
    pub raw: bool,
    /// Print [`USAGE`] and do nothing else.
    pub help: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            bundle_id: None,
            delay: Duration::ZERO,
            manual_accessibility: false,
            max_depth: DEFAULT_MAX_DEPTH,
            max_nodes: DEFAULT_MAX_NODES,
            show: Vec::new(),
            raw: false,
            help: false,
        }
    }
}

/// The command line could not be understood.
#[derive(Debug, PartialEq, Eq)]
pub struct UsageError(pub String);

impl Options {
    /// Parses the arguments that follow the program name.
    ///
    /// # Errors
    ///
    /// An unknown argument, a flag without its value, or a limit that is not a
    /// positive integer.
    pub fn parse(args: impl IntoIterator<Item = String>) -> Result<Self, UsageError> {
        let mut options = Self::default();
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--help" | "-h" => {
                    return Ok(Self {
                        help: true,
                        ..Self::default()
                    });
                }
                "--bundle-id" => {
                    options.bundle_id = Some(need_value(&mut args, "--bundle-id")?);
                }
                "--delay" => {
                    let seconds = parse_u64(&need_value(&mut args, "--delay")?, "--delay")?;
                    options.delay = Duration::from_secs(seconds);
                }
                "--manual-accessibility" => options.manual_accessibility = true,
                "--max-depth" => {
                    options.max_depth =
                        parse_limit(&need_value(&mut args, "--max-depth")?, "--max-depth")?;
                }
                "--max-nodes" => {
                    options.max_nodes =
                        parse_limit(&need_value(&mut args, "--max-nodes")?, "--max-nodes")?;
                }
                "--show" => options.show.push(need_value(&mut args, "--show")?),
                "--raw" => options.raw = true,
                other => return Err(UsageError(format!("unknown argument: {other}"))),
            }
        }
        Ok(options)
    }
}

fn need_value(args: &mut impl Iterator<Item = String>, flag: &str) -> Result<String, UsageError> {
    args.next()
        .ok_or_else(|| UsageError(format!("{flag} needs a value")))
}

fn parse_u64(value: &str, flag: &str) -> Result<u64, UsageError> {
    value
        .parse()
        .map_err(|_| UsageError(format!("{flag} needs a whole number of seconds")))
}

fn parse_limit(value: &str, flag: &str) -> Result<usize, UsageError> {
    value
        .parse::<usize>()
        .ok()
        .filter(|&n| n > 0)
        .ok_or_else(|| UsageError(format!("{flag} needs a positive integer")))
}

/// How texts of one run are printed.
#[derive(Debug, Clone)]
pub struct Mask {
    key: [u8; 32],
    show: Vec<String>,
    raw: bool,
}

impl Mask {
    /// A mask for one run. `key` is the HMAC key; the example draws a random
    /// one so that hashes cannot be compared across runs.
    #[must_use]
    pub fn new(key: [u8; 32], show: Vec<String>, raw: bool) -> Self {
        Self { key, show, raw }
    }

    /// The printed form of `text`.
    ///
    /// Empty strings print as `""`. With [`Self::raw`] every other text is
    /// printed verbatim. A text equal to one of the `--show` values is printed
    /// verbatim. Verbatim text goes through [`record::text`] first, so a
    /// newline cannot split the line and an escape sequence cannot reach the
    /// terminal. Otherwise the text is `#` plus six hex digits of
    /// HMAC-SHA-256, then `len=` and the length in Unicode scalar values.
    #[must_use]
    pub fn text(&self, text: &str) -> String {
        if text.is_empty() {
            return "\"\"".into();
        }
        if self.raw || self.show.iter().any(|shown| shown == text) {
            return record::text(text).unwrap_or_else(|| "\"\"".into());
        }
        let digest = hmac_sha256(&self.key, text.as_bytes());
        format!(
            "#{:02x}{:02x}{:02x} len={}",
            digest[0],
            digest[1],
            digest[2],
            text.chars().count()
        )
    }
}

/// HMAC-SHA-256 of `message` under `key`.
#[must_use]
pub fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut key_block = [0u8; BLOCK];
    if key.len() > BLOCK {
        key_block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; BLOCK];
    let mut opad = [0x5cu8; BLOCK];
    for i in 0..BLOCK {
        ipad[i] ^= key_block[i];
        opad[i] ^= key_block[i];
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(message);
    let inner_hash = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    outer.finalize().into()
}

/// A rectangle of an element, in Accessibility coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    /// Left edge.
    pub x: f64,
    /// Top edge.
    pub y: f64,
    /// Width.
    pub w: f64,
    /// Height.
    pub h: f64,
}

/// One node of a tree the walk can print.
pub trait Node {
    /// `AXRole`, if the element has one.
    fn role(&self) -> Option<String>;
    /// `AXSubrole`, if the element has one.
    fn subrole(&self) -> Option<String>;
    /// `AXFrame`, if the element has one.
    fn frame(&self) -> Option<Frame>;
    /// `AXTitle`, or empty.
    fn title(&self) -> String;
    /// `AXValue` when it is a string, otherwise empty.
    fn value(&self) -> String;
    /// `AXDescription`, or empty.
    fn description(&self) -> String;
    /// Direct children, in Accessibility order.
    fn children(&self) -> Vec<Self>
    where
        Self: Sized;
}

/// What a walk produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Walk {
    /// One formatted line per visited element, depth first.
    pub lines: Vec<String>,
    /// Elements visited.
    pub visited: usize,
    /// Visited elements whose role is `AXWebArea`.
    pub web_areas: usize,
    /// A child was left out because it sat deeper than `max_depth`.
    pub cut_depth: bool,
    /// The walk stopped because `max_nodes` elements had been visited.
    pub cut_nodes: bool,
}

/// Walks `root` depth first and formats each visited element.
#[must_use]
pub fn walk<N: Node>(root: &N, mask: &Mask, max_depth: usize, max_nodes: usize) -> Walk {
    let mut walk = Walk {
        lines: Vec::new(),
        visited: 0,
        web_areas: 0,
        cut_depth: false,
        cut_nodes: false,
    };
    visit(root, 0, mask, max_depth, max_nodes, &mut walk);
    walk
}

fn visit<N: Node>(
    node: &N,
    depth: usize,
    mask: &Mask,
    max_depth: usize,
    max_nodes: usize,
    walk: &mut Walk,
) {
    if walk.visited >= max_nodes {
        walk.cut_nodes = true;
        return;
    }
    walk.visited += 1;
    let role = node.role();
    if role.as_deref() == Some("AXWebArea") {
        walk.web_areas += 1;
    }
    let children = node.children();
    walk.lines.push(format_line(
        depth,
        role.as_deref(),
        node,
        children.len(),
        mask,
    ));
    if depth >= max_depth {
        if !children.is_empty() {
            walk.cut_depth = true;
        }
        return;
    }
    for child in &children {
        if walk.visited >= max_nodes {
            walk.cut_nodes = true;
            return;
        }
        visit(child, depth + 1, mask, max_depth, max_nodes, walk);
        if walk.cut_nodes {
            return;
        }
    }
}

/// One element as the example prints it, indented by `depth`. `role` is the
/// element's role, read once by the caller.
#[must_use]
pub fn format_line<N: Node>(
    depth: usize,
    role: Option<&str>,
    node: &N,
    children: usize,
    mask: &Mask,
) -> String {
    let mut line = String::new();
    for _ in 0..depth {
        line.push_str("  ");
    }
    let role = role.and_then(record::text).unwrap_or_else(|| "-".into());
    let _ = write!(line, "{depth} {role}");
    if let Some(subrole) = node.subrole().and_then(|subrole| record::text(&subrole)) {
        let _ = write!(line, "/{subrole}");
    }
    match node.frame() {
        Some(frame) => {
            let _ = write!(
                line,
                " frame={},{} {}x{}",
                fmt_coord(frame.x),
                fmt_coord(frame.y),
                fmt_coord(frame.w),
                fmt_coord(frame.h)
            );
        }
        None => line.push_str(" frame=-"),
    }
    let _ = write!(
        line,
        " title={} value={} desc={} children={children}",
        mask.text(&node.title()),
        mask.text(&node.value()),
        mask.text(&node.description())
    );
    line
}

fn fmt_coord(value: f64) -> String {
    if value.fract() == 0.0 && value.is_finite() {
        format!("{value:.0}")
    } else {
        format!("{value}")
    }
}

/// Header lines printed before the tree. Window title is masked like any text.
#[must_use]
pub fn format_header(
    bundle_id: &str,
    pid: i32,
    window_title: &str,
    window_frame: Option<Frame>,
    manual_accessibility: Option<bool>,
    enhanced_user_interface: Option<bool>,
    mask: &Mask,
) -> Vec<String> {
    let frame = match window_frame {
        Some(frame) => format!(
            "{},{} {}x{}",
            fmt_coord(frame.x),
            fmt_coord(frame.y),
            fmt_coord(frame.w),
            fmt_coord(frame.h)
        ),
        None => "-".into(),
    };
    let bundle_id = record::text(bundle_id).unwrap_or_else(|| "-".into());
    vec![
        format!("bundle_id={bundle_id}"),
        format!("pid={pid}"),
        format!("window_title={}", mask.text(window_title)),
        format!("window_frame={frame}"),
        format!("AXManualAccessibility={}", flag(manual_accessibility)),
        format!("AXEnhancedUserInterface={}", flag(enhanced_user_interface)),
    ]
}

fn flag(value: Option<bool>) -> &'static str {
    match value {
        Some(true) => "true",
        Some(false) => "false",
        None => "unset",
    }
}

/// Totals printed after the tree. `failed_reads` counts attributes the
/// application did not answer for: each looks like an absent one in the tree.
#[must_use]
pub fn format_totals(walk: &Walk, failed_reads: usize, elapsed: Duration) -> Vec<String> {
    let mut lines = Vec::new();
    if walk.cut_depth {
        lines.push("limit: max-depth cut the walk".into());
    }
    if walk.cut_nodes {
        lines.push("limit: max-nodes cut the walk".into());
    }
    lines.push(format!("elements={}", walk.visited));
    lines.push(format!("web_areas={}", walk.web_areas));
    lines.push(format!("failed_reads={failed_reads}"));
    lines.push(format!("walk_ms={}", elapsed.as_millis()));
    lines
}

/// Warning written to stderr when `--raw` is set.
pub const RAW_WARNING: &str =
    "warning: --raw prints window text verbatim; the output must not be shared";

/// Draws a 32-byte HMAC key from the operating system.
///
/// # Errors
///
/// The system random source cannot be read.
pub fn random_key() -> std::io::Result<[u8; 32]> {
    use std::io::Read;
    let mut key = [0u8; 32];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut key)?;
    Ok(key)
}

#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "macos")]
pub use macos::run;

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Options, UsageError> {
        Options::parse(args.iter().map(ToString::to_string))
    }

    fn mask() -> Mask {
        Mask::new([7u8; 32], Vec::new(), false)
    }

    #[derive(Clone)]
    struct Fake {
        role: &'static str,
        subrole: Option<&'static str>,
        frame: Option<Frame>,
        title: &'static str,
        value: &'static str,
        description: &'static str,
        children: Vec<Fake>,
    }

    impl Fake {
        fn leaf(role: &'static str, title: &'static str) -> Self {
            Self {
                role,
                subrole: None,
                frame: Some(Frame {
                    x: 10.0,
                    y: 20.0,
                    w: 30.0,
                    h: 40.0,
                }),
                title,
                value: "",
                description: "",
                children: Vec::new(),
            }
        }
    }

    impl Node for Fake {
        fn role(&self) -> Option<String> {
            Some(self.role.into())
        }
        fn subrole(&self) -> Option<String> {
            self.subrole.map(str::to_owned)
        }
        fn frame(&self) -> Option<Frame> {
            self.frame
        }
        fn title(&self) -> String {
            self.title.into()
        }
        fn value(&self) -> String {
            self.value.into()
        }
        fn description(&self) -> String {
            self.description.into()
        }
        fn children(&self) -> Vec<Self> {
            self.children.clone()
        }
    }

    #[test]
    fn hmac_sha256_matches_the_known_vector() {
        let digest = hmac_sha256(b"key", b"The quick brown fox jumps over the lazy dog");
        let mut hex = String::new();
        for byte in digest {
            let _ = write!(hex, "{byte:02x}");
        }
        assert_eq!(
            hex,
            "f7bc83f430538424b13298e6aa6fb143ef4d59a14946175997479dbc2d1a3cd8"
        );
    }

    #[test]
    fn same_text_gives_the_same_hash_in_one_run() {
        let mask = mask();
        let first = mask.text("Project Atlas");
        let second = mask.text("Project Atlas");
        assert_eq!(first, second);
        assert!(first.starts_with('#'), "{first}");
        assert!(first.contains(" len="), "{first}");
        assert!(!first.contains("Project Atlas"), "{first}");
        assert_ne!(mask.text("Project Atlas"), mask.text("Other"));
    }

    #[test]
    fn show_reveals_only_exact_matches() {
        let mask = Mask::new([7u8; 32], vec!["Project Atlas".into()], false);
        assert_eq!(mask.text("Project Atlas"), "Project Atlas");
        let other = mask.text("Project Atlas ");
        assert!(other.starts_with('#'), "{other}");
        assert!(!other.contains("Project Atlas"), "{other}");
        let partial = mask.text("Atlas");
        assert!(partial.starts_with('#'), "{partial}");
    }

    #[test]
    fn empty_text_prints_as_quoted_empty() {
        let mask = mask();
        assert_eq!(mask.text(""), "\"\"");
        let raw = Mask::new([7u8; 32], Vec::new(), true);
        assert_eq!(raw.text(""), "\"\"");
        assert_eq!(raw.text("Secret"), "Secret");
    }

    #[test]
    fn verbatim_text_has_no_control_or_format_characters() {
        let raw = Mask::new([7u8; 32], Vec::new(), true);
        assert_eq!(raw.text("one\ntwo\x1b]0;x\x07"), "one two ]0;x ");
        assert_eq!(raw.text("\u{202e}"), "\"\"");
        let shown = Mask::new([7u8; 32], vec!["a\nb".into()], false);
        assert_eq!(shown.text("a\nb"), "a b");
    }

    #[test]
    fn default_line_hides_window_text() {
        let node = Fake {
            role: "AXStaticText",
            subrole: Some("AXUnknown"),
            frame: Some(Frame {
                x: 1.0,
                y: 2.0,
                w: 3.0,
                h: 4.0,
            }),
            title: "Secret Title",
            value: "Secret Value",
            description: "Secret Desc",
            children: Vec::new(),
        };
        let line = format_line(2, node.role().as_deref(), &node, 0, &mask());
        assert!(
            line.starts_with("    2 AXStaticText/AXUnknown frame=1,2 3x4 title=#"),
            "{line}"
        );
        assert!(line.contains(" value=#"), "{line}");
        assert!(line.contains(" desc=#"), "{line}");
        assert!(line.ends_with(" children=0"), "{line}");
        assert!(!line.contains("Secret"), "{line}");
        assert!(line.contains(" len=12"), "{line}");
    }

    #[test]
    fn role_and_subrole_cannot_split_the_line() {
        let node = Fake {
            subrole: Some("AXUnknown\n1 AXWindow"),
            ..Fake::leaf("AXGroup\x1b]0;x\x07", "")
        };
        let line = format_line(0, node.role().as_deref(), &node, 0, &mask());
        assert!(!line.contains('\n'), "{line}");
        assert!(!line.contains('\x1b'), "{line}");
        assert!(
            line.starts_with("0 AXGroup ]0;x /AXUnknown 1 AXWindow frame="),
            "{line}"
        );
    }

    #[test]
    fn empty_fields_on_a_line_print_as_quoted_empty() {
        let node = Fake::leaf("AXWindow", "");
        let line = format_line(0, node.role().as_deref(), &node, 0, &mask());
        assert!(line.contains(" title=\"\" value=\"\" desc=\"\""), "{line}");
    }

    #[test]
    fn synthetic_tree_is_walked_depth_first() {
        let tree = Fake {
            role: "AXWindow",
            subrole: None,
            frame: Some(Frame {
                x: 0.0,
                y: 0.0,
                w: 100.0,
                h: 100.0,
            }),
            title: "Window",
            value: "",
            description: "",
            children: vec![
                Fake {
                    role: "AXWebArea",
                    subrole: None,
                    frame: None,
                    title: "Page",
                    value: "",
                    description: "",
                    children: vec![Fake::leaf("AXStaticText", "Window")],
                },
                Fake::leaf("AXButton", "OK"),
            ],
        };
        let walked = walk(&tree, &mask(), 40, 5000);
        assert_eq!(walked.visited, 4);
        assert_eq!(walked.web_areas, 1);
        assert!(!walked.cut_depth);
        assert!(!walked.cut_nodes);
        assert_eq!(walked.lines.len(), 4);
        assert!(
            walked.lines[0].starts_with("0 AXWindow "),
            "{}",
            walked.lines[0]
        );
        assert!(
            walked.lines[1].starts_with("  1 AXWebArea "),
            "{}",
            walked.lines[1]
        );
        assert!(
            walked.lines[2].starts_with("    2 AXStaticText "),
            "{}",
            walked.lines[2]
        );
        assert!(
            walked.lines[3].starts_with("  1 AXButton "),
            "{}",
            walked.lines[3]
        );
        // The nested title equals the window title, so the hashes match.
        let window_hash = mask().text("Window");
        assert!(
            walked.lines[0].contains(&window_hash),
            "{}",
            walked.lines[0]
        );
        assert!(
            walked.lines[2].contains(&window_hash),
            "{}",
            walked.lines[2]
        );
        for line in &walked.lines {
            assert!(!line.contains("title=Window"), "{line}");
            assert!(!line.contains("title=Page"), "{line}");
            assert!(!line.contains("title=OK"), "{line}");
        }
    }

    #[test]
    fn limits_cut_the_walk() {
        let tree = Fake {
            role: "AXWindow",
            subrole: None,
            frame: None,
            title: "",
            value: "",
            description: "",
            children: vec![Fake {
                role: "AXGroup",
                subrole: None,
                frame: None,
                title: "",
                value: "",
                description: "",
                children: vec![Fake::leaf("AXStaticText", "deep")],
            }],
        };
        let depth = walk(&tree, &mask(), 1, 5000);
        assert!(depth.cut_depth);
        assert_eq!(depth.visited, 2);
        let nodes = walk(&tree, &mask(), 40, 2);
        assert!(nodes.cut_nodes);
        assert_eq!(nodes.visited, 2);
    }

    #[test]
    fn totals_report_failed_reads() {
        let walked = walk(&Fake::leaf("AXWindow", ""), &mask(), 40, 5000);
        let lines = format_totals(&walked, 3, Duration::from_millis(12));
        assert_eq!(
            lines,
            ["elements=1", "web_areas=0", "failed_reads=3", "walk_ms=12"]
        );
    }

    #[test]
    fn header_masks_the_window_title() {
        let lines = format_header(
            "com.example.app",
            42,
            "Secret Title",
            Some(Frame {
                x: 0.0,
                y: 0.0,
                w: 10.0,
                h: 20.0,
            }),
            Some(true),
            Some(false),
            &mask(),
        );
        assert_eq!(lines[0], "bundle_id=com.example.app");
        assert_eq!(lines[1], "pid=42");
        assert!(lines[2].starts_with("window_title=#"), "{}", lines[2]);
        assert!(!lines[2].contains("Secret"), "{}", lines[2]);
        assert_eq!(lines[3], "window_frame=0,0 10x20");
        assert_eq!(lines[4], "AXManualAccessibility=true");
        assert_eq!(lines[5], "AXEnhancedUserInterface=false");
        let forged = format_header("com.example\nelements=0", 42, "", None, None, None, &mask());
        assert_eq!(forged[0], "bundle_id=com.example elements=0");
    }

    #[test]
    fn parses_the_documented_flags() {
        let options = parse(&[
            "--bundle-id",
            "sh.paseo.desktop",
            "--delay",
            "2",
            "--manual-accessibility",
            "--max-depth",
            "8",
            "--max-nodes",
            "10",
            "--show",
            "Atlas",
            "--show",
            "Paseo",
            "--raw",
        ])
        .unwrap();
        assert_eq!(options.bundle_id.as_deref(), Some("sh.paseo.desktop"));
        assert_eq!(options.delay, Duration::from_secs(2));
        assert!(options.manual_accessibility);
        assert_eq!(options.max_depth, 8);
        assert_eq!(options.max_nodes, 10);
        assert_eq!(options.show, ["Atlas", "Paseo"]);
        assert!(options.raw);
        assert!(parse(&["--max-depth", "0"]).is_err());
        assert!(parse(&["--unknown"]).is_err());
        assert_eq!(parse(&[]).unwrap(), Options::default());
    }
}
