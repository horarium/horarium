//! The `ax_field` method (ADR-0019): the text shown beside the header of the
//! pane whose tab label is the window title, such as the project beside a
//! session's header.
//!
//! The search is written against [`Tree`], so that it is built and tested on
//! every platform; the macOS implementation of the tree is in `collector`.
//! Nothing of the tree is kept but the one text this returns, and the text is
//! untrusted like a window title (I8).

use std::time::{Duration, Instant};

use crate::sampler::window_title;

/// The most elements one search visits.
pub const MAX_NODES: usize = 1_500;

/// The longest one search runs. It is checked before each element, and an
/// element costs up to three requests, each of which a busy application can
/// keep waiting for [`AX_TIMEOUT`](crate::sampler::AX_TIMEOUT).
pub const MAX_TIME: Duration = Duration::from_millis(100);

/// The longest text kept, in characters. A longer one is not a name; the field
/// is then missing.
pub const MAX_FIELD_CHARS: usize = 256;

/// How far apart, in points, the vertical centres of two texts may be for the
/// two to count as one row.
pub const ROW_TOLERANCE: f64 = 4.0;

/// How the search for one application goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FieldSpec {
    /// How many levels above the element that holds the title the pane is.
    /// The header and the field are inside that ancestor.
    pub ancestor_levels: u8,
    /// The height of the strip at the top of the window that is searched, in
    /// points. An element that starts at or below its bottom is not looked at,
    /// nor is anything inside it.
    pub band: u16,
    /// The widest space between the header text and the field, in points.
    pub max_gap: u8,
}

/// What the search is allowed to spend.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// Elements visited, the first one included.
    pub nodes: usize,
    /// Time before the next element is visited.
    pub time: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            nodes: MAX_NODES,
            time: MAX_TIME,
        }
    }
}

/// Where an element is on the screen, in points, with `y` growing downwards
/// (the Accessibility coordinate space).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Frame {
    fn right(&self) -> f64 {
        self.x + self.width
    }

    fn bottom(&self) -> f64 {
        self.y + self.height
    }

    fn centre_y(&self) -> f64 {
        self.y + self.height / 2.0
    }

    /// A frame without area places nothing: hidden elements often report one.
    fn has_area(&self) -> bool {
        self.width > 0.0 && self.height > 0.0
    }
}

/// What the walk asks of every element, in one request.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Element {
    /// The role, such as `AXStaticText`.
    pub role: Option<String>,
    /// Where the element is; `None` when it does not say.
    pub frame: Option<Frame>,
}

/// An Accessibility tree, as far as the search needs it.
pub trait Tree {
    /// An element. It never leaves the thread that asked for it.
    type Node;

    /// The children of `node`, in document order. An element that cannot be
    /// asked has none.
    fn children(&mut self, node: &Self::Node) -> Vec<Self::Node>;

    /// The role and the frame of `node`.
    fn element(&mut self, node: &Self::Node) -> Element;

    /// The text value of `node`; `None` for one without a text value.
    fn value(&mut self, node: &Self::Node) -> Option<String>;
}

/// How a search ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    /// The text.
    Text(String),
    /// The strip at the top of the window has no such text. Nothing was cut
    /// short.
    Absent,
    /// Like [`Found::Absent`], and the walk met no `AXWebArea`: an Electron
    /// application may not have built the tree of its web content. One that
    /// starts below the strip counts if its frame has an area inside the
    /// window; one nested in a skipped container is not seen.
    NoWebContent,
    /// The search ran out of nodes or time first.
    OverBudget,
}

/// A static text met in the strip.
struct Seen {
    id: usize,
    frame: Frame,
    text: String,
}

/// Finds the field of the window `root` whose title is `title`.
///
/// One depth-first walk in document order visits the strip at the top of the
/// window. An element is skipped with everything inside it when its frame
/// starts at or below the window's top plus `spec.band`, whatever its area, or
/// has area and lies outside the window. An element without a frame, and one
/// without area inside the strip, is descended into.
///
/// Among the static texts equal to the title, the one nearest the top (then
/// the left) is the anchor; document order does not decide. The pane is the
/// ancestor `spec.ancestor_levels` levels above the anchor, and its topmost
/// row of non-empty static texts is the header. The field is the text nearest
/// to the right of the leftmost one on that row. It is taken only if it starts
/// at most `spec.max_gap` points after the leftmost one ends and not before,
/// differs from the title, is not longer than [`MAX_FIELD_CHARS`], and, when
/// the anchor is on that row, the anchor is the leftmost one. Otherwise there
/// is no field: no other text is tried, because a wrong value is worse than
/// none.
///
/// The walk has to finish to know which texts are topmost, so a search that
/// runs out of nodes or time finds nothing, even if it already met a
/// candidate.
pub fn find<T: Tree>(
    tree: &mut T,
    root: T::Node,
    title: &str,
    spec: FieldSpec,
    limits: Limits,
) -> Found {
    let Some(title) = window_title(title) else {
        return Found::Absent;
    };
    let started = Instant::now();
    // Without the window's frame there is no strip to search.
    let Some(window) = tree.element(&root).frame.filter(Frame::has_area) else {
        return Found::Absent;
    };
    let band_bottom = window.y + f64::from(spec.band);
    let beyond_window = |frame: &Frame| {
        frame.has_area()
            && (frame.y >= window.bottom()
                || frame.bottom() <= window.y
                || frame.x >= window.right()
                || frame.right() <= window.x)
    };
    let outside = |frame: &Frame| frame.y >= band_bottom || beyond_window(frame);
    // The parent of each visited element, by the order it was visited in.
    let mut parents: Vec<Option<usize>> = Vec::new();
    let mut texts: Vec<Seen> = Vec::new();
    let mut web_content = false;
    // Depth-first, document order: the children are pushed in reverse.
    let mut stack = vec![(root, None)];
    while let Some((node, parent)) = stack.pop() {
        if parents.len() >= limits.nodes || started.elapsed() >= limits.time {
            return Found::OverBudget;
        }
        let id = parents.len();
        parents.push(parent);
        let Element { role, frame } = tree.element(&node);
        if frame.as_ref().is_some_and(outside) {
            // A web area below the strip shows that the tree has web content,
            // although nothing inside it is searched.
            if role.as_deref() == Some("AXWebArea")
                && frame
                    .as_ref()
                    .is_some_and(|frame| frame.has_area() && !beyond_window(frame))
            {
                web_content = true;
            }
            continue;
        }
        match role.as_deref() {
            Some("AXWebArea") => web_content = true,
            Some("AXStaticText") => {
                if let Some(frame) = frame.filter(Frame::has_area)
                    && let Some(text) = tree.value(&node).as_deref().and_then(window_title)
                {
                    texts.push(Seen { id, frame, text });
                }
            }
            _ => {}
        }
        let children = tree.children(&node);
        stack.extend(children.into_iter().rev().map(|child| (child, Some(id))));
    }
    // `min_by` keeps the first of equal elements: document order breaks a
    // tie of both coordinates.
    let anchor = texts
        .iter()
        .filter(|seen| seen.text == title)
        .min_by(|a, b| {
            a.frame
                .y
                .total_cmp(&b.frame.y)
                .then(a.frame.x.total_cmp(&b.frame.x))
        });
    let miss = if web_content {
        Found::Absent
    } else {
        Found::NoWebContent
    };
    let Some(anchor) = anchor else {
        return miss;
    };
    let mut bound = anchor.id;
    for _ in 0..spec.ancestor_levels {
        match parents[bound] {
            Some(parent) => bound = parent,
            None => break,
        }
    }
    let inside = |mut id: usize| loop {
        if id == bound {
            return true;
        }
        match parents[id] {
            Some(parent) => id = parent,
            None => return false,
        }
    };
    let pane = texts.iter().filter(|seen| inside(seen.id)).collect();
    beside_header(pane, anchor, spec.max_gap).map_or(miss, Found::Text)
}

/// The text beside the leftmost one on the topmost row of `pane`, if it is one
/// that [`find`] takes. `anchor` holds the window title.
fn beside_header(pane: Vec<&Seen>, anchor: &Seen, max_gap: u8) -> Option<String> {
    let top = pane
        .iter()
        .map(|seen| seen.frame.centre_y())
        .min_by(f64::total_cmp)?;
    let mut row: Vec<&Seen> = pane
        .into_iter()
        .filter(|seen| seen.frame.centre_y() - top <= ROW_TOLERANCE)
        .collect();
    // Stable: document order breaks a tie.
    row.sort_by(|a, b| a.frame.x.total_cmp(&b.frame.x));
    let [lead, next, ..] = row.as_slice() else {
        return None;
    };
    // A title on the header row is the header itself, or the row is not the one
    // the method knows.
    if lead.id != anchor.id && row.iter().any(|seen| seen.id == anchor.id) {
        return None;
    }
    let gap = next.frame.x - lead.frame.right();
    let accepted = gap >= 0.0
        && gap <= f64::from(max_gap)
        && next.text != anchor.text
        && next.text.chars().count() <= MAX_FIELD_CHARS;
    accepted.then(|| next.text.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A synthetic element.
    struct Node {
        role: &'static str,
        text: Option<&'static str>,
        frame: Option<Frame>,
        children: Vec<Node>,
    }

    fn at(x: f64, y: f64, width: f64, height: f64) -> Frame {
        Frame {
            x,
            y,
            width,
            height,
        }
    }

    /// A group with a frame, or without one when `frame` is `None`.
    fn group(frame: impl Into<Option<Frame>>, children: Vec<Node>) -> Node {
        Node {
            role: "AXGroup",
            text: None,
            frame: frame.into(),
            children,
        }
    }

    /// A static text one line high at `x`, `y`.
    fn text(value: &'static str, x: f64, y: f64, width: f64) -> Node {
        Node {
            role: "AXStaticText",
            text: Some(value),
            frame: Some(at(x, y, width, 17.0)),
            children: Vec::new(),
        }
    }

    /// A window at the origin, 800 by 600 points, with a web area.
    fn window(children: Vec<Node>) -> Node {
        Node {
            role: "AXWindow",
            text: None,
            frame: Some(at(0.0, 0.0, 800.0, 600.0)),
            children: vec![Node {
                role: "AXWebArea",
                text: None,
                frame: Some(at(0.0, 0.0, 800.0, 600.0)),
                children,
            }],
        }
    }

    /// Nodes are addressed by their path of child indexes.
    struct Synthetic<'a> {
        root: &'a Node,
        /// Every element anything was asked of.
        asked: Vec<Vec<usize>>,
    }

    impl Synthetic<'_> {
        fn at(&mut self, path: &[usize]) -> &Node {
            if self.asked.last().is_none_or(|last| last != path) {
                self.asked.push(path.to_vec());
            }
            path.iter().fold(self.root, |node, &i| &node.children[i])
        }
    }

    impl Tree for Synthetic<'_> {
        type Node = Vec<usize>;

        fn children(&mut self, node: &Self::Node) -> Vec<Self::Node> {
            (0..self.at(node).children.len())
                .map(|i| [node.as_slice(), &[i]].concat())
                .collect()
        }

        fn element(&mut self, node: &Self::Node) -> Element {
            let node = self.at(node);
            Element {
                role: Some(node.role.to_owned()),
                frame: node.frame,
            }
        }

        fn value(&mut self, node: &Self::Node) -> Option<String> {
            self.at(node).text.map(str::to_owned)
        }
    }

    const SPEC: FieldSpec = FieldSpec {
        ancestor_levels: 3,
        band: 150,
        max_gap: 32,
    };

    fn run(root: &Node, title: &str, spec: FieldSpec, limits: Limits) -> Found {
        let mut tree = Synthetic {
            root,
            asked: Vec::new(),
        };
        find(&mut tree, Vec::new(), title, spec, limits)
    }

    fn found(root: &Node, title: &str) -> Found {
        run(root, title, SPEC, Limits::default())
    }

    fn some(value: &str) -> Found {
        Found::Text(value.to_owned())
    }

    /// The header measured in Paseo: the title at y 9, x 116, 242 points
    /// wide; the project at y 9, x 365.
    fn header() -> Node {
        group(
            at(0.0, 0.0, 800.0, 40.0),
            vec![
                text("session one", 116.0, 9.0, 242.0),
                group(None, vec![text("tidepool", 365.0, 9.0, 65.0)]),
            ],
        )
    }

    #[test]
    fn the_text_to_the_right_of_the_title_is_found() {
        assert_eq!(
            found(&window(vec![header()]), "session one"),
            some("tidepool")
        );
    }

    #[test]
    fn a_title_that_is_not_in_the_tree_finds_nothing() {
        let tree = window(vec![header()]);
        assert_eq!(found(&tree, "no such session"), Found::Absent);
        assert_eq!(found(&tree, ""), Found::Absent);
    }

    #[test]
    fn the_title_nearest_the_top_wins_over_an_earlier_one_in_document_order() {
        // A session list comes first in document order and repeats the title
        // lower down, with a text to its right.
        let sidebar = group(
            at(0.0, 0.0, 240.0, 600.0),
            vec![group(
                at(0.0, 36.0, 240.0, 17.0),
                vec![
                    text("session one", 0.0, 36.0, 120.0),
                    text("2m", 200.0, 36.0, 20.0),
                ],
            )],
        );
        let tree = window(vec![sidebar, header()]);
        assert_eq!(found(&tree, "session one"), some("tidepool"));
    }

    #[test]
    fn on_one_row_the_leftmost_title_wins() {
        let tree = window(vec![group(
            at(0.0, 0.0, 800.0, 40.0),
            vec![
                text("session one", 400.0, 9.0, 100.0),
                text("later", 520.0, 9.0, 40.0),
                text("session one", 100.0, 9.0, 100.0),
                text("earlier", 220.0, 9.0, 40.0),
            ],
        )]);
        assert_eq!(found(&tree, "session one"), some("earlier"));
    }

    #[test]
    fn a_title_below_the_strip_is_ignored() {
        let tree = window(vec![group(
            None,
            vec![
                text("session one", 116.0, 200.0, 242.0),
                text("tidepool", 365.0, 200.0, 65.0),
            ],
        )]);
        assert_eq!(found(&tree, "session one"), Found::Absent);
        let wide = FieldSpec { band: 300, ..SPEC };
        assert_eq!(
            run(&tree, "session one", wide, Limits::default()),
            some("tidepool")
        );
    }

    #[test]
    fn the_field_must_be_on_the_header_row_and_after_the_header_text() {
        let beside = |other| {
            window(vec![group(
                at(0.0, 0.0, 800.0, 80.0),
                vec![text("session one", 116.0, 9.0, 242.0), other],
            )])
        };
        // Overlaps the header text instead of following it.
        let tree = beside(text("overlap", 300.0, 9.0, 80.0));
        assert_eq!(found(&tree, "session one"), Found::Absent);
        // Below it: the wrong values of the first Mac run.
        let tree = beside(text("below it", 365.0, 30.0, 65.0));
        assert_eq!(found(&tree, "session one"), Found::Absent);
    }

    #[test]
    fn the_nearest_text_on_the_row_wins_within_the_tolerance() {
        let tree = window(vec![group(
            at(0.0, 0.0, 800.0, 40.0),
            vec![
                text("session one", 116.0, 9.0, 242.0),
                text("far", 600.0, 9.0, 40.0),
                text("near", 365.0, 11.0, 65.0),
            ],
        )]);
        assert_eq!(found(&tree, "session one"), some("near"));
    }

    #[test]
    fn the_search_stays_inside_the_ancestor() {
        let tree = window(vec![group(
            None,
            vec![
                group(None, vec![text("session one", 116.0, 9.0, 242.0)]),
                group(
                    None,
                    vec![group(None, vec![text("tidepool", 365.0, 9.0, 65.0)])],
                ),
            ],
        )]);
        let levels = |ancestor_levels| FieldSpec {
            ancestor_levels,
            ..SPEC
        };
        let search = |n| run(&tree, "session one", levels(n), Limits::default());
        assert_eq!(search(1), Found::Absent);
        assert_eq!(search(2), some("tidepool"));
    }

    #[test]
    fn a_subtree_outside_the_strip_or_the_window_is_never_visited() {
        let below = group(
            at(0.0, 300.0, 800.0, 300.0),
            (0..50)
                .map(|_| text("session one", 0.0, 310.0, 50.0))
                .collect(),
        );
        let beside = group(
            at(900.0, 0.0, 100.0, 100.0),
            vec![text("session one", 900.0, 9.0, 50.0)],
        );
        let tree = window(vec![below, beside, header()]);
        let mut walk = Synthetic {
            root: &tree,
            asked: Vec::new(),
        };
        let outcome = find(
            &mut walk,
            Vec::new(),
            "session one",
            SPEC,
            Limits::default(),
        );
        assert_eq!(outcome, some("tidepool"));
        for path in &walk.asked {
            assert!(
                !(path.len() > 2 && path[..2] == [0, 0] || path.len() > 2 && path[..2] == [0, 1]),
                "{path:?} was asked"
            );
        }
        assert!(walk.asked.contains(&vec![0, 0]) && walk.asked.contains(&vec![0, 1]));
    }

    #[test]
    fn an_element_without_a_frame_is_descended_into() {
        let tree = window(vec![group(None, vec![group(None, vec![header()])])]);
        let spec = FieldSpec {
            ancestor_levels: 2,
            ..SPEC
        };
        assert_eq!(
            run(&tree, "session one", spec, Limits::default()),
            some("tidepool")
        );
    }

    #[test]
    fn empty_values_are_not_texts() {
        let tree = window(vec![group(
            at(0.0, 0.0, 800.0, 40.0),
            vec![
                text("session one", 116.0, 9.0, 242.0),
                text("", 360.0, 9.0, 2.0),
                text("\u{202a}\u{202c}", 363.0, 9.0, 1.0),
                text("tidepool", 365.0, 9.0, 65.0),
            ],
        )]);
        assert_eq!(found(&tree, "session one"), some("tidepool"));
    }

    #[test]
    fn direction_marks_do_not_stop_the_title_from_matching() {
        let tree = window(vec![group(
            at(0.0, 0.0, 800.0, 40.0),
            vec![
                text("\u{2068}session one\u{2069}", 116.0, 9.0, 242.0),
                text("tidepool", 365.0, 9.0, 65.0),
            ],
        )]);
        assert_eq!(found(&tree, "session one"), some("tidepool"));
    }

    #[test]
    fn a_text_that_is_too_long_is_no_field() {
        let long: &'static str = Box::leak("x".repeat(MAX_FIELD_CHARS + 1).into_boxed_str());
        let tree = window(vec![group(
            at(0.0, 0.0, 800.0, 40.0),
            vec![
                text("session one", 116.0, 9.0, 242.0),
                text(long, 365.0, 9.0, 400.0),
            ],
        )]);
        assert_eq!(found(&tree, "session one"), Found::Absent);
    }

    #[test]
    fn without_a_web_area_a_miss_says_so() {
        let mut tree = window(Vec::new());
        assert_eq!(found(&tree, "session one"), Found::Absent);
        tree.children[0].role = "AXGroup";
        assert_eq!(found(&tree, "session one"), Found::NoWebContent);
        // An anchor without a field is still a tree without web content.
        let mut tree = window(vec![group(
            at(0.0, 0.0, 800.0, 40.0),
            vec![text("session one", 116.0, 9.0, 242.0)],
        )]);
        assert_eq!(found(&tree, "session one"), Found::Absent);
        tree.children[0].role = "AXGroup";
        assert_eq!(found(&tree, "session one"), Found::NoWebContent);
    }

    #[test]
    fn a_web_area_below_the_strip_still_counts_as_web_content() {
        let below = |frame: Frame| Node {
            role: "AXWebArea",
            text: None,
            frame: Some(frame),
            children: vec![text("session one", 116.0, 300.0, 242.0)],
        };
        let tree = |web: Node| Node {
            role: "AXWindow",
            text: None,
            frame: Some(at(0.0, 0.0, 800.0, 600.0)),
            children: vec![
                group(
                    at(0.0, 0.0, 800.0, 40.0),
                    vec![text("session one", 116.0, 9.0, 242.0)],
                ),
                web,
            ],
        };
        // The band is 150 points: the web area starts below it.
        let web = tree(below(at(0.0, 200.0, 800.0, 400.0)));
        assert_eq!(found(&web, "session one"), Found::Absent);
        // Nothing inside it is searched.
        let mut tree_walked = Synthetic {
            root: &web,
            asked: Vec::new(),
        };
        find(
            &mut tree_walked,
            Vec::new(),
            "session one",
            SPEC,
            Limits::default(),
        );
        assert!(
            !tree_walked
                .asked
                .iter()
                .any(|path| path.starts_with(&[1, 0]))
        );
        // One outside the window does not count.
        let outside = tree(below(at(0.0, 700.0, 800.0, 400.0)));
        assert_eq!(found(&outside, "session one"), Found::NoWebContent);
    }

    #[test]
    fn a_window_without_a_frame_finds_nothing() {
        let mut tree = window(vec![header()]);
        tree.frame = None;
        assert_eq!(found(&tree, "session one"), Found::Absent);
    }

    #[test]
    fn the_node_limit_stops_the_search() {
        // The window, the web area, the header, the title, the group and the
        // project: six elements.
        let tree = window(vec![header()]);
        let limits = |nodes| Limits {
            nodes,
            time: Duration::from_secs(60),
        };
        assert_eq!(
            run(&tree, "session one", SPEC, limits(5)),
            Found::OverBudget
        );
        assert_eq!(run(&tree, "session one", SPEC, limits(6)), some("tidepool"));
    }

    #[test]
    fn the_node_limit_bounds_the_work_on_a_wide_tree() {
        let tree = window((0..10_000).map(|_| text("noise", 0.0, 9.0, 10.0)).collect());
        let mut walk = Synthetic {
            root: &tree,
            asked: Vec::new(),
        };
        let outcome = find(
            &mut walk,
            Vec::new(),
            "session one",
            SPEC,
            Limits::default(),
        );
        assert_eq!(outcome, Found::OverBudget);
        assert!(
            walk.asked.len() <= MAX_NODES,
            "{} elements asked",
            walk.asked.len()
        );
    }

    #[test]
    fn the_time_limit_stops_the_search() {
        let limits = Limits {
            nodes: MAX_NODES,
            time: Duration::ZERO,
        };
        assert_eq!(
            run(&window(vec![header()]), "session one", SPEC, limits),
            Found::OverBudget
        );
    }

    #[test]
    fn the_defaults_are_the_documented_limits() {
        assert_eq!(MAX_NODES, 1_500);
        assert_eq!(MAX_TIME, Duration::from_millis(100));
        assert_eq!(Limits::default().nodes, MAX_NODES);
    }

    /// The limits of the Paseo profile, with a pane three levels above a tab
    /// label.
    const PANE: FieldSpec = FieldSpec {
        ancestor_levels: 3,
        band: 64,
        max_gap: 16,
    };

    /// The tab row below the header: the active tab, whose label is the title
    /// twice, and the next tab. The first label is wide and alone on its row.
    fn tabs() -> Node {
        group(
            at(240.0, 36.0, 560.0, 28.0),
            vec![
                group(None, vec![text("session one", 240.0, 36.0, 429.0)]),
                group(None, vec![text("session one", 272.0, 45.0, 122.0)]),
                group(None, vec![text("another session", 436.0, 45.0, 93.0)]),
            ],
        )
    }

    fn header_row(texts: Vec<Node>) -> Node {
        group(at(240.0, 0.0, 560.0, 36.0), texts)
    }

    /// The header text at x 252 ends at 516; the project follows 8 points on.
    fn titled_header(title: &'static str) -> Node {
        header_row(vec![
            text(title, 252.0, 9.0, 264.0),
            group(None, vec![text("tidepool", 524.0, 9.0, 36.0)]),
        ])
    }

    fn pane(header: Node) -> Node {
        group(at(240.0, 0.0, 560.0, 600.0), vec![header, tabs()])
    }

    fn found_in_pane(root: &Node) -> Found {
        run(root, "session one", PANE, Limits::default())
    }

    #[test]
    fn a_header_with_another_text_than_the_title_gives_the_project() {
        let tree = window(vec![pane(titled_header("release notes"))]);
        assert_eq!(found_in_pane(&tree), some("tidepool"));
    }

    #[test]
    fn a_header_that_repeats_the_title_gives_the_project() {
        let tree = window(vec![pane(titled_header("session one"))]);
        assert_eq!(found_in_pane(&tree), some("tidepool"));
    }

    #[test]
    fn a_session_list_before_the_pane_does_not_count() {
        let sidebar = group(
            at(0.0, 0.0, 240.0, 600.0),
            vec![
                text("tidepool", 8.0, 20.0, 36.0),
                text("lighthouse", 52.0, 20.0, 60.0),
                text("session one", 8.0, 46.0, 120.0),
                text("2m", 136.0, 46.0, 20.0),
            ],
        );
        let tree = window(vec![sidebar, pane(titled_header("release notes"))]);
        assert_eq!(found_in_pane(&tree), some("tidepool"));
    }

    #[test]
    fn a_hidden_list_below_the_strip_is_not_walked() {
        // Rows without height, far below the strip, more than the budget.
        let hidden = group(
            at(0.0, 1000.0, 240.0, 0.0),
            (0..2 * MAX_NODES)
                .map(|_| text("session one", 0.0, 1000.0, 50.0))
                .collect(),
        );
        let at_the_bottom_of_the_strip = group(at(0.0, 64.0, 240.0, 0.0), vec![header()]);
        let tree = window(vec![
            hidden,
            at_the_bottom_of_the_strip,
            pane(titled_header("release notes")),
        ]);
        let mut walk = Synthetic {
            root: &tree,
            asked: Vec::new(),
        };
        let outcome = find(
            &mut walk,
            Vec::new(),
            "session one",
            PANE,
            Limits::default(),
        );
        assert_eq!(outcome, some("tidepool"));
        assert!(
            !walk
                .asked
                .iter()
                .any(|path| path.len() > 2 && (path[..2] == [0, 0] || path[..2] == [0, 1]))
        );
    }

    #[test]
    fn an_element_without_area_inside_the_strip_is_descended_into() {
        let header = group(
            at(240.0, 9.0, 560.0, 0.0),
            vec![titled_header("release notes")],
        );
        let tree = window(vec![pane(header)]);
        assert_eq!(found_in_pane(&tree), some("tidepool"));
    }

    #[test]
    fn the_field_may_be_at_most_the_widest_gap_away() {
        let at_x = |x| {
            window(vec![pane(header_row(vec![
                text("release notes", 252.0, 9.0, 264.0),
                text("tidepool", x, 9.0, 36.0),
            ]))])
        };
        assert_eq!(found_in_pane(&at_x(516.0)), some("tidepool"));
        assert_eq!(found_in_pane(&at_x(532.0)), some("tidepool"));
        assert_eq!(found_in_pane(&at_x(533.0)), Found::Absent);
        assert_eq!(found_in_pane(&at_x(515.0)), Found::Absent);
    }

    #[test]
    fn a_pane_of_tabs_alone_does_not_give_the_next_tab() {
        let tree = window(vec![pane(titled_header("release notes"))]);
        let spec = FieldSpec {
            ancestor_levels: 2,
            ..PANE
        };
        assert_eq!(
            run(&tree, "session one", spec, Limits::default()),
            Found::Absent
        );
    }

    #[test]
    fn a_field_equal_to_the_title_is_none() {
        let tree = window(vec![pane(header_row(vec![
            text("release notes", 252.0, 9.0, 264.0),
            text("session one", 524.0, 9.0, 36.0),
            text("tidepool", 564.0, 9.0, 36.0),
        ]))]);
        assert_eq!(found_in_pane(&tree), Found::Absent);
    }

    #[test]
    fn a_title_on_the_header_row_that_is_not_leftmost_gives_nothing() {
        let tree = window(vec![pane(header_row(vec![
            text("release notes", 252.0, 9.0, 100.0),
            text("session one", 360.0, 9.0, 100.0),
            text("tidepool", 468.0, 9.0, 36.0),
        ]))]);
        assert_eq!(found_in_pane(&tree), Found::Absent);
    }

    #[test]
    fn further_texts_on_the_header_row_do_not_count() {
        let tree = window(vec![pane(header_row(vec![
            text("main", 700.0, 9.0, 30.0),
            text("release notes", 252.0, 9.0, 264.0),
            text("tidepool", 524.0, 9.0, 36.0),
            text("draft", 564.0, 9.0, 30.0),
        ]))]);
        assert_eq!(found_in_pane(&tree), some("tidepool"));
    }

    #[test]
    fn a_header_without_a_title_in_the_strip_gives_nothing() {
        let tree = window(vec![group(
            at(240.0, 0.0, 560.0, 600.0),
            vec![titled_header("release notes")],
        )]);
        assert_eq!(found_in_pane(&tree), Found::Absent);
    }

    #[test]
    fn a_text_outside_the_pane_is_ignored() {
        // Higher than the header row, and beside its leftmost text.
        let toolbar = group(
            at(0.0, 0.0, 240.0, 36.0),
            vec![
                text("menu", 200.0, 0.0, 30.0),
                text("close", 236.0, 9.0, 8.0),
            ],
        );
        let tree = window(vec![toolbar, pane(titled_header("release notes"))]);
        assert_eq!(found_in_pane(&tree), some("tidepool"));
    }
}
