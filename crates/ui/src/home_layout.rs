//! Home layouts described by a file (`layout.toml`), docs/titos/LAYOUTS.md.
//!
//! The classic layout (the rail on the left, the shelves) is Titos' own code. The others are
//! cards placed by this file: rows from top to bottom, each split into blocks from left to
//! right, a block being one of Titos' cards (the greeting, the "continue reading" card, the
//! library…), or a column or a card of blocks stacked. Titos' dashboard and Wibu layouts are
//! two of them (`layouts/*.toml`); downloaded ones (Settings → Appearance → Layout) are in
//! [`dir`]. Titos makes the cards from [`place`]; Settings draws the same rectangles as a
//! sketch of the screen ([`place`] again), before a layout is chosen or even downloaded.
//!
//! A layout holds no code and no pictures: the drawings are the icon pack's (`art`), the
//! picture behind the cards is the home picture, whichever layout.

use std::path::{Path, PathBuf};
use serde::Deserialize;
use graphics::geom::Rectangle;

/// The layouts in Titos' code, by id: their name, a line about them.
pub const BUILT_IN: &[(&str, &str, &str)] = &[
    ("classic", "Classic", "The side navigation, your books and what you're reading"),
    ("dashboard", "Dashboard", "Cards: greeting, current book, shortcuts, library, activity"),
    ("wibu", "Wibu", "The dashboard's cards in a playful look, with the icon pack's drawings"),
];

const DASHBOARD: &str = include_str!("layouts/dashboard.toml");
const WIBU: &str = include_str!("layouts/wibu.toml");
/// Only for the sketch: the classic layout isn't made from a file.
const CLASSIC_SKETCH: &str = include_str!("layouts/classic.toml");

/// The downloaded layouts' folder on the Kindle (`layouts/<id>/layout.toml`), written by
/// Settings' Downloads. `$TITOS_LAYOUTS` overrides it.
pub const LAYOUTS_DIR: &str = "/mnt/us/.titos-extras/layouts";

/// The downloaded layouts' folder.
pub fn dir() -> PathBuf {
    std::env::var_os("TITOS_LAYOUTS").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(LAYOUTS_DIR))
}

/// The heights the file can give, in pixels of the Kindle Oasis (300 dpi), or `"rest"`: what
/// is left once the other rows (blocks) have theirs, shared between the `rest` ones.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(untagged)]
pub enum Height {
    Px(f32),
    Word(Rest),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Rest {
    Rest,
}

impl Default for Height {
    fn default() -> Self {
        Height::Word(Rest::Rest)
    }
}

/// How the cards are drawn: Titos' look, or Wibu's (rounder cards, pill tabs, badges on the
/// covers), for every screen of Home.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Style {
    #[default]
    Plain,
    Wibu,
}

/// What a block shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BlockKind {
    /// "Good afternoon", the books read this week, Titos' drawing with the Titos picture.
    Greeting,
    /// The logo, the Kindle's name, the icon pack's `banner` drawing.
    Banner,
    /// The book opened last ("continue reading").
    Reading,
    /// A row of shortcuts: the dashboard's three, or the `apps` listed.
    Shortcuts,
    /// The library's first books, with its filters (`filters = false`: without).
    Library,
    /// The week's reading.
    Activity,
    /// The books added lately.
    Recent,
    /// A few books never opened.
    Suggestions,
    /// One of the icon pack's drawings (`art`); left out when the pack has none.
    Art,
    /// Nothing: room left empty.
    Space,
    /// Blocks stacked from top to bottom (`blocks`).
    Column,
    /// Blocks stacked in one card, a line between them.
    Card,
    // Only in the classic layout's sketch.
    Rail,
    Shelves,
    Strip,
}

impl BlockKind {
    /// A layout's file can use it (the others only sketch the classic layout).
    pub fn in_files(self) -> bool {
        !matches!(self, BlockKind::Rail | BlockKind::Shelves | BlockKind::Strip)
    }

    /// Its name in the sketch.
    pub fn label(self) -> &'static str {
        match self {
            BlockKind::Greeting => "Greeting",
            BlockKind::Banner => "Banner",
            BlockKind::Reading => "Reading",
            BlockKind::Shortcuts => "Shortcuts",
            BlockKind::Library => "Library",
            BlockKind::Activity => "Activity",
            BlockKind::Recent => "Added lately",
            BlockKind::Suggestions => "Suggestions",
            BlockKind::Art => "Drawing",
            BlockKind::Space | BlockKind::Column | BlockKind::Card => "",
            BlockKind::Rail => "Menu",
            BlockKind::Shelves => "Your books",
            BlockKind::Strip => "Activity",
        }
    }
}

/// The drawings of the icon pack a block can show (`art-<slot>.png`).
pub const ART_SLOTS: &[&str] = &["banner", "reading", "insights", "suggestions", "corner"];

/// The shortcuts a `shortcuts` block can list (`apps`): an app, or one of Home's lists.
pub const SHORTCUTS: &[&str] = &["calendar", "notes", "sudoku", "flashcards", "files", "transfer",
                                 "folders", "highlights", "annotations", "history", "collections", "insights"];

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Block {
    pub kind: BlockKind,
    /// In a row: its share of the row's width, in percent. The blocks without one share
    /// what's left.
    #[serde(default)]
    pub width: Option<f32>,
    /// In a column or a card: its height. Default: `rest`.
    #[serde(default)]
    pub height: Height,
    /// Left out when it would get less than this height.
    #[serde(default)]
    pub min_height: f32,
    /// `reading`: a heading above the book ("Reading"), with the logo.
    #[serde(default)]
    pub heading: Option<String>,
    /// `reading`, `activity`: the drawing in their corner; `art`: the drawing.
    #[serde(default)]
    pub art: Option<String>,
    /// `shortcuts`: what they lead to ([`SHORTCUTS`]); none: the dashboard's three.
    #[serde(default)]
    pub apps: Vec<String>,
    /// `shortcuts`: the icons alone, larger.
    #[serde(default)]
    pub icons_only: bool,
    /// `library`: its filters (All, Reading, New…).
    #[serde(default = "yes")]
    pub filters: bool,
    /// `column`, `card`: the blocks stacked.
    #[serde(default)]
    pub blocks: Vec<Block>,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Row {
    #[serde(default)]
    pub height: Height,
    /// Left out when it would get less than this height.
    #[serde(default)]
    pub min_height: f32,
    /// The room under it; default: the layout's `gap`.
    #[serde(default)]
    pub gap: Option<f32>,
    pub blocks: Vec<Block>,
}

/// A layout's file.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "kebab-case")]
pub struct Layout {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub style: Style,
    /// Left and right of the cards.
    #[serde(default = "margin")]
    pub margin: f32,
    /// Between the cards.
    #[serde(default = "gap")]
    pub gap: f32,
    /// Above the first row, below the last one.
    #[serde(default = "gap")]
    pub top: f32,
    #[serde(default = "gap")]
    pub bottom: f32,
    /// The icon pack's `corner` drawing left of the bottom bar.
    #[serde(default)]
    pub corner_art: bool,
    #[serde(rename = "row")]
    pub rows: Vec<Row>,
}

fn margin() -> f32 {
    40.0
}

fn gap() -> f32 {
    24.0
}

/// The most room a layout's `margin`, `gap`, `top` and `bottom` can take.
const MAX_ROOM: f32 = 400.0;
/// The tallest a row or block can ask to be: more than any of the screens.
const MAX_HEIGHT: f32 = 2000.0;

/// `value` is a length from 0 to `max` pixels.
fn length(name: &str, value: f32, max: f32) -> Result<(), String> {
    if (0.0..=max).contains(&value) {
        Ok(())
    } else {
        Err(format!("{} {} isn't between 0 and {}", name, value, max))
    }
}

fn heights(height: Height, min_height: f32) -> Result<(), String> {
    if let Height::Px(h) = height {
        length("height", h, MAX_HEIGHT)?;
    }
    length("min-height", min_height, MAX_HEIGHT)
}

/// Reads a layout's file, and checks it.
pub fn parse(text: &str) -> Result<Layout, String> {
    let layout: Layout = toml::from_str(text).map_err(|e| e.to_string())?;
    if layout.name.trim().is_empty() {
        return Err("no name".to_string());
    }
    if layout.rows.is_empty() {
        return Err("no rows".to_string());
    }
    for (name, value) in [("margin", layout.margin), ("gap", layout.gap), ("top", layout.top), ("bottom", layout.bottom)] {
        length(name, value, MAX_ROOM)?;
    }
    fn check(block: &Block, depth: usize) -> Result<(), String> {
        if !block.kind.in_files() {
            return Err(format!("unknown block: {:?}", block.kind));
        }
        if let Some(w) = block.width {
            if !(1.0..=100.0).contains(&w) {
                return Err(format!("width {} isn't between 1 and 100", w));
            }
        }
        if let Some(art) = &block.art {
            if !ART_SLOTS.contains(&art.as_str()) {
                return Err(format!("unknown drawing: {}", art));
            }
        } else if block.kind == BlockKind::Art {
            return Err("a drawing without `art`".to_string());
        }
        for app in &block.apps {
            if !SHORTCUTS.contains(&app.as_str()) {
                return Err(format!("unknown shortcut: {}", app));
            }
        }
        let stacks = matches!(block.kind, BlockKind::Column | BlockKind::Card);
        if stacks && block.blocks.is_empty() {
            return Err(format!("an empty {:?}", block.kind).to_lowercase());
        }
        if !stacks && !block.blocks.is_empty() {
            return Err(format!("blocks in a {:?}", block.kind).to_lowercase());
        }
        heights(block.height, block.min_height)?;
        if depth > 3 {
            return Err("blocks nested too deep".to_string());
        }
        block.blocks.iter().try_for_each(|b| check(b, depth + 1))
    }
    for row in &layout.rows {
        if row.blocks.is_empty() {
            return Err("an empty row".to_string());
        }
        if row.blocks.iter().filter_map(|b| b.width).sum::<f32>() > 100.0 {
            return Err("a row wider than 100%".to_string());
        }
        heights(row.height, row.min_height)?;
        if let Some(g) = row.gap {
            length("gap", g, MAX_ROOM)?;
        }
        row.blocks.iter().try_for_each(|b| check(b, 0))?;
    }
    Ok(layout)
}

/// The layout `id`: Titos' dashboard or Wibu, or a downloaded one. `None` for the classic
/// layout and the layouts that aren't there (or that can't be read: told on stderr).
pub fn load(id: &str) -> Option<Layout> {
    load_from(&dir(), id)
}

pub fn load_from(dir: &Path, id: &str) -> Option<Layout> {
    let text = match id {
        "dashboard" => DASHBOARD.to_string(),
        "wibu" => WIBU.to_string(),
        "classic" => return None,
        _ if !safe_id(id) => return None,
        _ => std::fs::read_to_string(dir.join(id).join("layout.toml")).ok()?,
    };
    parse(&text).map_err(|e| eprintln!("Can't read the layout {}: {}.", id, e)).ok()
}

/// The sketch of a layout: Titos' (the classic one's too) or a downloaded one.
pub fn sketch(dir: &Path, id: &str) -> Option<Layout> {
    if id == "classic" {
        return parse_sketch(CLASSIC_SKETCH).ok();
    }
    load_from(dir, id)
}

fn parse_sketch(text: &str) -> Result<Layout, String> {
    toml::from_str(text).map_err(|e| e.to_string())
}

/// A layout's id: letters, digits, `-`, `_`.
pub fn safe_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// A block where it goes.
#[derive(Debug, Clone)]
pub struct Placed<'a> {
    pub block: &'a Block,
    pub rect: Rectangle,
    /// In a card: drawn without its own frame.
    pub in_card: bool,
    /// A card: where the lines between its blocks are.
    pub dividers: Vec<i32>,
}

/// Lengths in pixels of the screen, from the file's (`px`), and the room inside a card's border.
pub struct Metrics<'f> {
    pub px: &'f dyn Fn(f32) -> i32,
    pub card_inset: i32,
}

/// Where the blocks of `layout` go in `area` (the screen between the status bar and the bottom
/// bar), in the order they're listed: a card before its blocks. `shown` leaves blocks out
/// (a drawing the icon pack doesn't have), their room to the others.
pub fn place<'a>(layout: &'a Layout, area: Rectangle, m: &Metrics, shown: &dyn Fn(&Block) -> bool) -> Vec<Placed<'a>> {
    let px = m.px;
    let mut out = Vec::new();
    let (x0, x1) = (area.min.x + px(layout.margin), area.max.x - px(layout.margin));
    let bottom = area.max.y - px(layout.bottom);
    let mut y = area.min.y + px(layout.top);
    // The rows that fit, with their heights: the fixed ones first, then the rest shared.
    let gap_of = |row: &Row| px(row.gap.unwrap_or(layout.gap));
    let rests = layout.rows.iter().filter(|r| matches!(r.height, Height::Word(_))).count().max(1) as i32;
    // The last row's gap isn't room taken.
    let last_gap = layout.rows.last().map_or(0, gap_of);
    let gaps = layout.rows.iter().map(gap_of).sum::<i32>() - last_gap;
    let avail = bottom - y;
    // The heights of the rows, the fixed ones `scale` times theirs.
    let wants = |scale: f32| -> Vec<i32> {
        let fixed_h = |h: f32| (px(h) as f32 * scale) as i32;
        let fixed: i32 = layout.rows.iter().map(|r| match r.height {
            Height::Px(h) => fixed_h(h),
            Height::Word(_) => 0,
        }).sum();
        let share = (avail - gaps - fixed).max(0) / rests;
        layout.rows.iter().map(|r| match r.height {
            Height::Px(h) => fixed_h(h),
            Height::Word(_) => share,
        }).collect()
    };
    let mut wanted = wants(1.0);
    // The heights are the Oasis'. On a shorter screen (the Voyage's on its side), a fixed row
    // cut to less than CRUSHED of its height, or a `rest` row that has to be there (no
    // `min-height`) left with less than REST_MIN: the fixed rows all shorter, by as much,
    // rather than the last ones crushed.
    const CRUSHED: f32 = 0.8;
    const REST_MIN: f32 = 300.0;
    let required = |r: &Row| matches!(r.height, Height::Word(_)) && r.min_height <= 0.0;
    let crushed = {
        let mut used = 0;
        let mut crushed = false;
        for (row, &want) in layout.rows.iter().zip(&wanted) {
            let h = want.min(avail - used);
            crushed |= match row.height {
                Height::Px(_) => (h as f32) < want as f32 * CRUSHED,
                Height::Word(_) => required(row) && h < px(REST_MIN),
            };
            if h <= 0 || h < px(row.min_height) {
                continue;
            }
            used += h + gap_of(row);
        }
        crushed
    };
    if crushed {
        let fixed: i32 = layout.rows.iter().filter_map(|r| match r.height { Height::Px(h) => Some(px(h)), _ => None }).sum();
        let floor = layout.rows.iter().filter(|r| required(r)).count() as i32 * px(REST_MIN);
        if fixed > 0 {
            wanted = wants(((avail - gaps - floor) as f32 / fixed as f32).clamp(0.0, 1.0));
        }
    }
    for (row, &want) in layout.rows.iter().zip(&wanted) {
        let h = want.min(bottom - y);
        if h <= 0 || h < px(row.min_height) {
            continue;
        }
        let blocks: Vec<&Block> = row.blocks.iter().filter(|b| shown(b)).collect();
        place_across(&blocks, rect![x0, y, x1, y + h], px(layout.gap), m, shown, &mut out);
        y += h + gap_of(row);
    }
    out
}

/// Blocks side by side in `r`, `gap` between them.
fn place_across<'a>(blocks: &[&'a Block], r: Rectangle, gap: i32, m: &Metrics, shown: &dyn Fn(&Block) -> bool, out: &mut Vec<Placed<'a>>) {
    let total = r.width() as i32;
    let n = blocks.len() as i32;
    if n == 0 {
        return;
    }
    let given: f32 = blocks.iter().filter_map(|b| b.width).sum();
    let free = blocks.iter().filter(|b| b.width.is_none()).count() as i32;
    let mut x = r.min.x;
    for (i, b) in blocks.iter().enumerate() {
        let last = i as i32 == n - 1;
        // A share: from the left edge to its end, the gap after it.
        let end = if last {
            r.max.x
        } else {
            let w = match b.width {
                Some(w) => total as f32 * w / 100.0,
                None => total as f32 * (100.0 - given).max(0.0) / 100.0 / free.max(1) as f32,
            };
            (x + w as i32).min(r.max.x)
        };
        place_block(b, rect![x, r.min.y, end, r.max.y], gap, false, m, shown, out);
        x = end + gap;
    }
}

fn place_block<'a>(b: &'a Block, r: Rectangle, gap: i32, in_card: bool, m: &Metrics, shown: &dyn Fn(&Block) -> bool, out: &mut Vec<Placed<'a>>) {
    match b.kind {
        BlockKind::Column => {
            for (child, cr) in stack(&b.blocks, r, gap, m, shown) {
                place_block(child, cr, gap, in_card, m, shown, out);
            }
        },
        BlockKind::Card => {
            let inset = m.card_inset;
            let inner = rect![r.min.x + inset, r.min.y + inset, r.max.x - inset, r.max.y - inset];
            let parts = stack(&b.blocks, inner, 0, m, shown);
            let dividers: Vec<i32> = parts.iter().skip(1).map(|(_, cr)| cr.min.y).collect();
            out.push(Placed { block: b, rect: r, in_card, dividers: dividers.clone() });
            let px = m.px;
            for (i, (child, cr)) in parts.iter().enumerate() {
                // Off the lines between them.
                let top = if i > 0 { cr.min.y + px(4.0) } else { cr.min.y };
                let bottom = if i + 1 < parts.len() { cr.max.y - px(2.0) } else { cr.max.y };
                place_block(child, rect![cr.min.x, top, cr.max.x, bottom], gap, true, m, shown, out);
            }
        },
        _ => out.push(Placed { block: b, rect: r, in_card, dividers: Vec::new() }),
    }
}

/// Blocks from top to bottom in `r`: the fixed heights, then the rest shared. A block that
/// would get less than its `min-height` is left out (the last one first), its room to the others.
fn stack<'a>(blocks: &'a [Block], r: Rectangle, gap: i32, m: &Metrics, shown: &dyn Fn(&Block) -> bool) -> Vec<(&'a Block, Rectangle)> {
    let px = m.px;
    let mut kept: Vec<&Block> = blocks.iter().filter(|b| shown(b)).collect();
    loop {
        let n = kept.len() as i32;
        if n == 0 {
            return Vec::new();
        }
        let total = r.height() as i32;
        let fixed: i32 = kept.iter().filter_map(|b| match b.height { Height::Px(h) => Some(px(h)), _ => None }).sum();
        let rests = kept.iter().filter(|b| matches!(b.height, Height::Word(_))).count().max(1) as i32;
        let share = (total - fixed - gap * (n - 1)).max(0) / rests;
        let mut y = r.min.y;
        let mut parts = Vec::new();
        let mut short = None;
        for (i, b) in kept.iter().enumerate() {
            let want = match b.height { Height::Px(h) => px(h), _ => share };
            let h = want.min(r.max.y - y).max(0);
            if h < px(b.min_height) || (h == 0 && b.min_height > 0.0) {
                short = Some(i);
            }
            parts.push((*b, rect![r.min.x, y, r.max.x, y + h]));
            y += h + gap;
        }
        match short {
            Some(i) if n > 1 => { kept.remove(i); },
            Some(_) => return Vec::new(),
            None => return parts,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metrics() -> Metrics<'static> {
        Metrics { px: &|v| v as i32, card_inset: 6 }
    }

    #[test]
    fn lengths_are_checked() {
        let layout = |top: &str, row: &str, block: &str| {
            parse(&format!("name = \"x\"\n{}\n[[row]]\n{}\nblocks = [{{ kind = \"column\", blocks = [{{ kind = \"library\"{} }}] }}]", top, row, block))
        };
        assert!(layout("margin = 0\ntop = 400", "height = 2000\nmin-height = 0\ngap = 0", ", height = \"rest\"").is_ok());
        for bad in ["-1", "401", "nan", "inf", "1e30"] {
            for name in ["margin", "gap", "top", "bottom"] {
                assert!(layout(&format!("{} = {}", name, bad), "", "").unwrap_err().contains(name), "{} {}", name, bad);
            }
            assert!(layout("", &format!("gap = {}", bad), "").is_err(), "row gap {}", bad);
        }
        for bad in ["-1", "2001", "nan", "-inf"] {
            for name in ["height", "min-height"] {
                assert!(layout("", &format!("{} = {}", name, bad), "").is_err(), "row {} {}", name, bad);
                assert!(layout("", "", &format!(", {} = {}", name, bad)).is_err(), "block {} {}", name, bad);
            }
        }
        for id in ["dashboard", "wibu"] {
            assert!(load_from(Path::new("/nonexistent"), id).is_some(), "{}", id);
        }
        assert!(parse(CLASSIC_SKETCH).unwrap_err().contains("unknown block"));
        assert!(sketch(Path::new("/nonexistent"), "classic").is_some());
    }

    #[test]
    fn titos_layouts_read() {
        for id in ["dashboard", "wibu"] {
            let l = load_from(Path::new("/nonexistent"), id).unwrap();
            assert!(!l.rows.is_empty());
        }
        assert!(sketch(Path::new("/nonexistent"), "classic").is_some());
        assert!(load_from(Path::new("/nonexistent"), "classic").is_none());
        assert!(load_from(Path::new("/nonexistent"), "../etc").is_none());
    }

    #[test]
    fn dashboard_places() {
        let l = load_from(Path::new("/"), "dashboard").unwrap();
        let area = rect![0, 72, 1264, 1508];
        let placed = place(&l, area, &metrics(), &|_| true);
        let kinds: Vec<BlockKind> = placed.iter().map(|p| p.block.kind).collect();
        assert_eq!(kinds, vec![BlockKind::Greeting, BlockKind::Reading, BlockKind::Shortcuts, BlockKind::Library,
                               BlockKind::Activity, BlockKind::Recent]);
        // As in the code it replaced: the greeting is 40% of the width, the card after a gap.
        let (x0, x1) = (40, 1224);
        let split = x0 + (x1 - x0) * 40 / 100;
        assert_eq!(placed[0].rect, rect![x0, 96, split, 96 + 380]);
        assert_eq!(placed[1].rect, rect![split + 24, 96, x1, 96 + 380]);
        assert_eq!(placed[3].rect, rect![x0, 96 + 380 + 24 + 130 + 24, x1, 96 + 380 + 24 + 130 + 24 + 450]);
        assert_eq!(placed[4].rect.max.y, 1508 - 24);
        // Too low a screen: the bottom row is left out.
        let placed = place(&l, rect![0, 72, 1264, 1300], &metrics(), &|_| true);
        assert_eq!(placed.len(), 4);
    }

    #[test]
    fn wibu_card_halves() {
        let l = load_from(Path::new("/"), "wibu").unwrap();
        let area = rect![0, 72, 1264, 1508];
        let placed = place(&l, area, &metrics(), &|_| true);
        let card = placed.iter().find(|p| p.block.kind == BlockKind::Card).unwrap();
        assert_eq!(card.dividers.len(), 1);
        let inner_h = card.rect.height() as i32 - 12;
        assert_eq!(card.dividers[0], card.rect.min.y + 6 + inner_h / 2);
        // Without the drawings: no art block.
        let placed = place(&l, area, &metrics(), &|b| b.kind != BlockKind::Art);
        assert!(placed.iter().all(|p| p.block.kind != BlockKind::Art));
        // A low card: the library alone.
        let placed = place(&l, rect![0, 72, 1264, 1200], &metrics(), &|_| true);
        let card = placed.iter().find(|p| p.block.kind == BlockKind::Card).unwrap();
        assert!(card.dividers.is_empty());
        assert!(placed.iter().all(|p| p.block.kind != BlockKind::Suggestions));
    }

    /// Home's area (between the status bar, 72, and the bottom bar, 172) on a screen.
    fn home_area(w: i32, h: i32) -> Rectangle {
        rect![0, 72, w, h - 172]
    }

    #[test]
    fn short_screens_shrink_the_rows() {
        let height_of = |placed: &[Placed], kind| placed.iter().find(|p| p.block.kind == kind).map(|p| p.rect.height() as i32);
        // The Oasis, both ways: the file's heights, as before.
        for area in [home_area(1264, 1680), home_area(1680, 1264)] {
            let l = load_from(Path::new("/"), "dashboard").unwrap();
            assert_eq!(height_of(&place(&l, area, &metrics(), &|_| true), BlockKind::Reading), Some(380));
            let l = load_from(Path::new("/"), "wibu").unwrap();
            assert_eq!(height_of(&place(&l, area, &metrics(), &|_| true), BlockKind::Reading), Some(310));
        }
        // The Voyage on its side (1448×1072): every row shorter, the library card still a card
        // of covers (it was cut to ~220 pixels, the Wibu's to ~120), all of it in the area.
        for id in ["dashboard", "wibu"] {
            let l = load_from(Path::new("/"), id).unwrap();
            for area in [home_area(1072, 1448), home_area(1448, 1072)] {
                let placed = place(&l, area, &metrics(), &|_| true);
                let library = height_of(&placed, BlockKind::Library).unwrap();
                assert!(library >= 220, "{} in {:?}: the library gets {}", id, area, library);
                for p in &placed {
                    assert!(p.rect.min.y >= area.min.y && p.rect.max.y <= area.max.y, "{:?} out of {:?}", p.rect, area);
                }
            }
            let side = place(&l, home_area(1448, 1072), &metrics(), &|_| true);
            assert!(height_of(&side, BlockKind::Reading).unwrap() < if id == "wibu" { 310 } else { 380 });
        }
    }

    #[test]
    fn bad_files() {
        assert!(parse("name = \"x\"\n[[row]]\nblocks = [{ kind = \"rail\" }]").is_err());
        assert!(parse("name = \"x\"\n[[row]]\nblocks = [{ kind = \"art\" }]").is_err());
        assert!(parse("name = \"x\"\n[[row]]\nblocks = [{ kind = \"art\", art = \"nope\" }]").is_err());
        assert!(parse("name = \"x\"\n[[row]]\nblocks = [{ kind = \"column\" }]").is_err());
        assert!(parse("name = \"x\"\n[[row]]\nblocks = [{ kind = \"library\", width = 70 }, { kind = \"activity\", width = 40 }]").is_err());
        assert!(parse("name = \"x\"\n[[row]]\nblocks = [{ kind = \"shortcuts\", apps = [\"rm\"] }]").is_err());
        assert!(parse("name = \"x\"\nfoo = 1\n[[row]]\nblocks = [{ kind = \"library\" }]").is_err());
        let l = parse("name = \"x\"\n[[row]]\nheight = 200\nblocks = [{ kind = \"library\" }]").unwrap();
        assert_eq!(l.rows[0].height, Height::Px(200.0));
    }
}
