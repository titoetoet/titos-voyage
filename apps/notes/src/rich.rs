//! The editor's formatted view of a note. The text stays plain Markdown, but:
//! - the first line is the title (a leading `# ` is hidden);
//! - block markers (`# `, `- `, `- [ ] `, `1. `, `> `) are hidden and drawn as
//!   decorations (heading size, bullet, checkbox, number, quote bar);
//! - a line made only of `#labels` shows as chips;
//! - inline markers (`**`, `*`, `_`, `~~`, `++`, `` ` ``) stay, in gray, around their
//!   styled text.
//!
//! The cursor never goes inside a hidden marker. Measuring is left to the caller
//! (`Measure`), so this is testable without fonts.

use crate::editor::Editor;
use crate::store::is_label;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Size {
    Title,
    H1,
    H2,
    Body,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Look {
    pub size: Size,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strike: bool,
    pub underline: bool,
    // An inline marker, drawn in gray.
    pub marker: bool,
    // A label, drawn in a chip.
    pub chip: bool,
}

impl Look {
    pub fn new(size: Size) -> Look {
        Look { size, bold: false, italic: false, code: false, strike: false, underline: false, marker: false, chip: false }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Title,
    Heading(u8),
    Plain,
    Bullet,
    // The number and its separator (`.` or `)`).
    Numbered(u32, char),
    Task(bool),
    Quote,
    Fence,
    Code,
    Labels,
}

impl Kind {
    pub fn is_item(&self) -> bool {
        matches!(self, Kind::Bullet | Kind::Numbered(..) | Kind::Task(_))
    }
}

/// A line of the text. `start..content` is the hidden marker, `content..end` what shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Para {
    pub start: usize,
    pub content: usize,
    pub end: usize,
    pub kind: Kind,
    // Nesting level of list items (two spaces or a tab per level).
    pub level: usize,
}

fn heading_marker(line: &str) -> Option<(u8, usize)> {
    let n = line.chars().take_while(|&c| c == '#').count();
    ((1..=6).contains(&n) && line[n..].starts_with(' ')).then_some((n as u8, n + 1))
}

fn task_marker(item: &str) -> Option<(bool, usize)> {
    let done = if item.starts_with("[ ]") {
        false
    } else if item.starts_with("[x]") || item.starts_with("[X]") {
        true
    } else {
        return None;
    };
    match &item[3..] {
        "" => Some((done, 3)),
        rest if rest.starts_with(' ') => Some((done, 4)),
        _ => None,
    }
}

fn number_marker(rest: &str) -> Option<(u32, char, usize)> {
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 || digits > 3 {
        return None;
    }
    let sep = rest[digits..].chars().next()?;
    if (sep == '.' || sep == ')') && rest[digits + 1..].starts_with(' ') {
        Some((rest[..digits].parse().ok()?, sep, digits + 2))
    } else {
        None
    }
}

// (kind, marker length, level)
fn block(line: &str) -> (Kind, usize, usize) {
    if let Some((level, len)) = heading_marker(line) {
        return (Kind::Heading(level), len, 0);
    }
    let spaces = line.len() - line.trim_start_matches([' ', '\t']).len();
    let level = line[..spaces].chars().map(|c| if c == '\t' { 2 } else { 1 }).sum::<usize>() / 2;
    let rest = &line[spaces..];
    if let Some(item) = rest.strip_prefix("- ").or_else(|| rest.strip_prefix("* ")).or_else(|| rest.strip_prefix("+ ")) {
        return match task_marker(item) {
            Some((done, len)) => (Kind::Task(done), spaces + 2 + len, level),
            None => (Kind::Bullet, spaces + 2, level),
        };
    }
    if let Some((n, sep, len)) = number_marker(rest) {
        return (Kind::Numbered(n, sep), spaces + len, level);
    }
    if spaces == 0 {
        if rest.starts_with("> ") {
            return (Kind::Quote, 2, 0);
        }
        if rest == ">" {
            return (Kind::Quote, 1, 0);
        }
        if !rest.trim().is_empty() && rest.split_whitespace().all(is_label) {
            return (Kind::Labels, 0, 0);
        }
    }
    (Kind::Plain, 0, 0)
}

pub fn paragraphs(text: &str) -> Vec<Para> {
    let mut paras = Vec::new();
    let mut start = 0;
    let mut in_code = false;
    for (n, line) in text.split('\n').enumerate() {
        let end = start + line.len();
        let (kind, marker, level) = if line.trim_start().starts_with("```") {
            in_code = !in_code;
            (Kind::Fence, 0, 0)
        } else if in_code {
            (Kind::Code, 0, 0)
        } else if n == 0 {
            (Kind::Title, heading_marker(line).map_or(0, |(_, len)| len), 0)
        } else {
            block(line)
        };
        paras.push(Para { start, content: start + marker, end, kind, level });
        start = end + 1;
    }
    paras
}

/// The paragraph holding byte `index`.
pub fn para_at(paras: &[Para], index: usize) -> usize {
    paras.iter().position(|p| index <= p.end).unwrap_or(paras.len() - 1)
}

/// A styled run of a paragraph's content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seg {
    pub start: usize,
    pub end: usize,
    pub look: Look,
}

pub fn base_look(kind: Kind) -> Look {
    let mut look = Look::new(match kind {
        Kind::Title => Size::Title,
        Kind::Heading(1) => Size::H1,
        Kind::Heading(_) => Size::H2,
        _ => Size::Body,
    });
    look.bold = matches!(kind, Kind::Title | Kind::Heading(_));
    look.code = matches!(kind, Kind::Code | Kind::Fence);
    look.marker = kind == Kind::Fence;
    look.chip = kind == Kind::Labels;
    look
}

pub fn segments(text: &str, p: &Para) -> Vec<Seg> {
    let base = base_look(p.kind);
    if matches!(p.kind, Kind::Code | Kind::Fence | Kind::Labels) || p.content == p.end {
        return vec![Seg { start: p.content, end: p.end, look: base }];
    }
    let mut segs = Vec::new();
    let mut look = base;
    let mut italic_ch = '*';
    let mut run = p.content;
    let mut i = p.content;
    let end = p.end;
    let marker = |segs: &mut Vec<Seg>, run: &mut usize, at: usize, len: usize, look: Look| {
        if at > *run {
            segs.push(Seg { start: *run, end: at, look });
        }
        let mut m = base;
        m.marker = true;
        segs.push(Seg { start: at, end: at + len, look: m });
        *run = at + len;
    };
    while i < end {
        let rest = &text[i..end];
        let c = rest.chars().next().unwrap();
        if look.code {
            if c == '`' {
                marker(&mut segs, &mut run, i, 1, look);
                look.code = false;
            }
            i += c.len_utf8();
            continue;
        }
        if c == '`' && rest[1..].contains('`') {
            marker(&mut segs, &mut run, i, 1, look);
            look.code = true;
            i += 1;
            continue;
        }
        let pair = [("**", 0), ("~~", 1), ("++", 2)].into_iter().find(|(m, _)| rest.starts_with(m));
        if let Some((m, which)) = pair {
            let on = match which { 0 => look.bold, 1 => look.strike, _ => look.underline };
            if on || rest[2..].contains(m) {
                marker(&mut segs, &mut run, i, 2, look);
                match which {
                    0 => look.bold = !look.bold,
                    1 => look.strike = !look.strike,
                    _ => look.underline = !look.underline,
                }
                i += 2;
                continue;
            }
        }
        if c == '*' || c == '_' {
            let next = rest[1..].chars().next();
            let prev = text[..i].chars().next_back();
            let closes = look.italic && c == italic_ch;
            let opens = !look.italic && next.is_some_and(|n| n != ' ' && n != c) && rest[1..].contains(c) &&
                        (c == '*' || !prev.is_some_and(char::is_alphanumeric));
            if closes || opens {
                marker(&mut segs, &mut run, i, 1, look);
                look.italic = !look.italic;
                italic_ch = c;
                i += 1;
                continue;
            }
        }
        i += c.len_utf8();
    }
    if end > run {
        segs.push(Seg { start: run, end, look });
    }
    segs
}

pub trait Measure {
    fn advance(&mut self, look: Look, c: char) -> i32;
    /// (ascent, line height)
    fn line(&mut self, size: Size) -> (i32, i32);
}

/// Geometry of the formatted text, in pixels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Geo {
    pub width: i32,
    // Per nesting level.
    pub indent: i32,
    // Room for the bullet, checkbox or number of list items.
    pub item: i32,
    pub quote: i32,
    pub chip_pad: i32,
    pub chip_gap: i32,
    pub chip_line: i32,
    // Below the title.
    pub title_gap: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VLine {
    pub para: usize,
    pub start: usize,
    pub end: usize,
    pub x: i32,
    pub y: i32,
    pub height: i32,
    pub ascent: i32,
}

#[derive(Default)]
pub struct Layout {
    pub paras: Vec<Para>,
    pub segs: Vec<Vec<Seg>>,
    // (byte index, advance) of each shown char, by paragraph.
    pub widths: Vec<Vec<(usize, i32)>>,
    pub lines: Vec<VLine>,
    pub height: i32,
    // What it was laid out from, for `relayout`.
    text: String,
    geo: Option<Geo>,
}

pub fn layout(text: &str, geo: &Geo, m: &mut dyn Measure) -> Layout {
    relayout(Layout::default(), text, geo, m)
}

/// The layout of `text`, taking from `old` (the layout before an edit) the paragraphs that
/// didn't change, before and after it: a key typed in a long note measures one paragraph.
pub fn relayout(mut old: Layout, text: &str, geo: &Geo, m: &mut dyn Measure) -> Layout {
    let paras = paragraphs(text);
    let (n, was) = (paras.len(), if old.geo.as_ref() == Some(geo) { old.paras.len() } else { 0 });
    // A paragraph's layout comes from its own text, its kind and level, and whether it's last.
    let same = |i: usize, j: usize| {
        let (a, b) = (&old.paras[i], &paras[j]);
        a.kind == b.kind && a.level == b.level && a.content - a.start == b.content - b.start &&
            (i + 1 == was) == (j + 1 == n) && old.text[a.start..a.end] == text[b.start..b.end]
    };
    let most = n.min(was);
    let head = (0..most).take_while(|&i| same(i, i)).count();
    let tail = (0..most - head).take_while(|&k| same(was - 1 - k, n - 1 - k)).count();

    let mut segs = Vec::with_capacity(n);
    let mut widths = Vec::with_capacity(n);
    let mut lines = Vec::with_capacity(old.lines.len() + 1);
    let mut y = 0;
    // The first line of the old layout not looked at yet.
    let mut next = 0;
    for (pi, p) in paras.iter().enumerate() {
        let from = if pi < head { Some(pi) } else if pi >= n - tail { Some(was - (n - pi)) } else { None };
        let first = lines.len();
        match from {
            Some(i) => {
                // The same, some bytes further or back.
                let start = old.paras[i].start;
                let moved = |at: usize| at - start + p.start;
                let mut s = std::mem::take(&mut old.segs[i]);
                let mut w = std::mem::take(&mut old.widths[i]);
                if start != p.start {
                    s.iter_mut().for_each(|s| (s.start, s.end) = (moved(s.start), moved(s.end)));
                    w.iter_mut().for_each(|w| w.0 = moved(w.0));
                }
                segs.push(s);
                widths.push(w);
                while old.lines[next].para < i {
                    next += 1;
                }
                while let Some(l) = old.lines.get(next).filter(|l| l.para == i) {
                    lines.push(VLine { start: moved(l.start), end: moved(l.end), ..l.clone() });
                    next += 1;
                }
            },
            None => {
                let (s, w) = layout_para(text, p, pi + 1 == n, geo, m, &mut lines);
                segs.push(s);
                widths.push(w);
            },
        }
        for l in &mut lines[first..] {
            (l.para, l.y) = (pi, y);
            y += l.height;
        }
        if p.kind == Kind::Title {
            y += geo.title_gap;
        }
    }
    Layout { paras, segs, widths, lines, height: y, text: text.to_string(), geo: Some(geo.clone()) }
}

/// The segments and the widths of a paragraph (`last` of the text or not); its lines go to
/// `lines`, their number and place (`para`, `y`) left to the caller.
fn layout_para(text: &str, p: &Para, last: bool, geo: &Geo, m: &mut dyn Measure,
               lines: &mut Vec<VLine>) -> (Vec<Seg>, Vec<(usize, i32)>) {
    let segs = segments(text, p);
    let mut ws: Vec<(usize, i32, char)> = Vec::new();
    for s in &segs {
        for (i, c) in text[s.start..s.end].char_indices() {
            ws.push((s.start + i, m.advance(s.look, c), c));
        }
    }
    if p.kind == Kind::Labels {
        for k in 0..ws.len() {
            if ws[k].2 == ' ' {
                ws[k].1 = geo.chip_gap;
                continue;
            }
            if k == 0 || ws[k - 1].2 == ' ' {
                ws[k].1 += geo.chip_pad;
            }
            if k + 1 == ws.len() || ws[k + 1].2 == ' ' {
                ws[k].1 += geo.chip_pad;
            }
        }
    }
    let x = match p.kind {
        Kind::Bullet | Kind::Task(_) | Kind::Numbered(..) => geo.indent * p.level as i32 + geo.item,
        Kind::Quote => geo.quote,
        _ => 0,
    };
    let avail = (geo.width - x).max(geo.item);
    let (ascent, height) = if p.kind == Kind::Labels {
        let (a, h) = m.line(Size::Body);
        (a + (geo.chip_line - h) / 2, geo.chip_line)
    } else if p.kind == Kind::Plain && p.content == p.end && !last {
        // Blank lines separate blocks: they're shorter (not the last one, where one types).
        let (a, h) = m.line(Size::Body);
        (a * 3 / 5, h * 3 / 5)
    } else {
        m.line(base_look(p.kind).size)
    };
    let mut push = |start: usize, end: usize| lines.push(VLine { para: 0, start, end, x, y: 0, height, ascent });
    let mut start = p.content;
    let mut width = 0;
    let mut last_break: Option<(usize, i32)> = None;
    for &(i, w, c) in &ws {
        if width + w > avail && i > start && c != ' ' {
            match last_break.filter(|&(b, _)| b > start) {
                Some((b, bw)) => {
                    push(start, b);
                    start = b;
                    width -= bw;
                },
                None => {
                    push(start, i);
                    start = i;
                    width = 0;
                },
            }
            last_break = None;
        }
        width += w;
        if c == ' ' {
            last_break = Some((i + 1, width));
        }
    }
    push(start, p.end);
    (segs, ws.into_iter().map(|(i, w, _)| (i, w)).collect())
}

impl Layout {
    /// The line that shows the cursor: at a wrap point, the cursor goes to the next line.
    pub fn line_of(&self, cursor: usize) -> usize {
        for (i, l) in self.lines.iter().enumerate() {
            let next_continues = self.lines.get(i + 1).is_some_and(|n| n.para == l.para && n.start == cursor);
            if cursor >= l.start && (cursor < l.end || (cursor == l.end && !next_continues)) {
                return i;
            }
        }
        self.lines.len().saturating_sub(1)
    }

    /// The width of the shown chars of line `line` before byte `index`.
    pub fn offset(&self, line: usize, index: usize) -> i32 {
        let l = &self.lines[line];
        self.widths[l.para].iter().filter(|&&(i, _)| i >= l.start && i < index.min(l.end)).map(|&(_, w)| w).sum()
    }

    pub fn x_of(&self, cursor: usize) -> i32 {
        let line = self.line_of(cursor);
        self.lines[line].x + self.offset(line, cursor)
    }

    /// The byte index closest to `x` on line `line`.
    pub fn index_at(&self, line: usize, x: i32) -> usize {
        let l = &self.lines[line];
        let mut acc = l.x;
        for &(i, w) in self.widths[l.para].iter().filter(|&&(i, _)| i >= l.start && i < l.end) {
            if x < acc + w / 2 {
                return i;
            }
            acc += w;
        }
        // Before a wrapping space.
        let wraps = self.lines.get(line + 1).is_some_and(|n| n.para == l.para);
        if wraps && l.end > l.start {
            self.widths[l.para].iter().rev().find(|&&(i, _)| i < l.end).map_or(l.end, |&(i, _)| i)
        } else {
            l.end
        }
    }
}

// ---------------------------------------------------------------- editing

fn current(e: &Editor) -> (Vec<Para>, usize) {
    let paras = paragraphs(&e.text);
    let pi = para_at(&paras, e.cursor);
    (paras, pi)
}

fn replace_marker(e: &mut Editor, p: &Para, marker: &str) {
    let old = p.content - p.start;
    e.text.replace_range(p.start..p.content, marker);
    if e.cursor < p.start {
        // In a paragraph before (a box ticked further down): it stays.
    } else if e.cursor >= p.content {
        e.cursor = e.cursor + marker.len() - old;
    } else {
        e.cursor = p.start + marker.len();
    }
    e.dirty = true;
}

/// Keeps the cursor out of hidden markers.
pub fn normalize(e: &mut Editor) {
    let (paras, pi) = current(e);
    if e.cursor < paras[pi].content {
        e.cursor = paras[pi].content;
    }
}

pub fn move_backward(e: &mut Editor) {
    let (paras, pi) = current(e);
    if e.cursor <= paras[pi].content {
        if pi > 0 {
            e.cursor = paras[pi - 1].end;
        }
    } else {
        e.move_backward();
    }
}

pub fn move_forward(e: &mut Editor) {
    let (paras, pi) = current(e);
    if e.cursor >= paras[pi].end {
        if let Some(next) = paras.get(pi + 1) {
            e.cursor = next.content;
        }
    } else {
        e.move_forward();
    }
}

/// At the start of an item, outdents it, then removes its marker; at the start of a
/// line, joins it to the previous one.
pub fn delete_backward(e: &mut Editor) {
    let (paras, pi) = current(e);
    let p = &paras[pi];
    if e.cursor == p.content && p.content > p.start {
        let marker = &e.text[p.start..p.content];
        let outdented = marker.strip_prefix("  ").or_else(|| marker.strip_prefix('\t')).map(str::to_string);
        match outdented {
            Some(m) if p.kind.is_item() => replace_marker(e, p, &m),
            _ => replace_marker(e, p, ""),
        }
        return;
    }
    if e.cursor == p.start && pi > 0 {
        e.text.replace_range(p.start - 1..p.start, "");
        e.cursor = p.start - 1;
        e.dirty = true;
        return;
    }
    e.delete_backward();
}

/// At the end of a line, joins the next one (without its marker).
pub fn delete_forward(e: &mut Editor) {
    let (paras, pi) = current(e);
    if e.cursor == paras[pi].end {
        if let Some(next) = paras.get(pi + 1) {
            e.text.replace_range(paras[pi].end..next.content, "");
            e.dirty = true;
        }
        return;
    }
    e.delete_forward();
}

/// Return: continues a list or a quote (an empty item ends it).
pub fn submit(e: &mut Editor) {
    let (paras, pi) = current(e);
    let p = &paras[pi];
    let marker = &e.text[p.start..p.content];
    let next = match p.kind {
        Kind::Bullet | Kind::Quote => Some(marker.to_string()),
        Kind::Task(_) => Some(marker.replace("[x]", "[ ]").replace("[X]", "[ ]")),
        Kind::Numbered(n, sep) => {
            let indent = &marker[..marker.len() - marker.trim_start().len()];
            Some(format!("{}{}{} ", indent, n + 1, sep))
        },
        _ => None,
    };
    match next {
        Some(_) if p.content == p.end => replace_marker(e, p, ""),
        Some(m) => {
            let s = format!("\n{}", m);
            e.text.insert_str(e.cursor, &s);
            e.cursor += s.len();
            e.dirty = true;
        },
        None => {
            e.text.insert(e.cursor, '\n');
            e.cursor += 1;
            e.dirty = true;
        },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Block {
    // Plain → H1 → H2 → plain.
    Heading,
    Bullet,
    Numbered,
    Task,
}

/// Turns the cursor's line into a block of kind `b`, or back into plain text.
pub fn toggle_block(e: &mut Editor, b: Block) {
    let (paras, pi) = current(e);
    let p = &paras[pi];
    if matches!(p.kind, Kind::Title | Kind::Code | Kind::Fence | Kind::Labels) {
        return;
    }
    let indent = "  ".repeat(p.level);
    let marker = match b {
        Block::Heading => match p.kind {
            Kind::Heading(1) => "## ".to_string(),
            Kind::Heading(_) => String::new(),
            _ => "# ".to_string(),
        },
        Block::Bullet if p.kind == Kind::Bullet => String::new(),
        Block::Bullet => format!("{}- ", indent),
        Block::Task if matches!(p.kind, Kind::Task(_)) => String::new(),
        Block::Task => format!("{}- [ ] ", indent),
        Block::Numbered if matches!(p.kind, Kind::Numbered(..)) => String::new(),
        Block::Numbered => {
            let n = match pi.checked_sub(1).map(|i| &paras[i]) {
                Some(Para { kind: Kind::Numbered(n, _), level, .. }) if *level == p.level => n + 1,
                _ => 1,
            };
            format!("{}{}. ", indent, n)
        },
    };
    replace_marker(e, p, &marker);
}

/// Ticks or unticks the task of paragraph `pi`.
pub fn toggle_task(e: &mut Editor, pi: usize) {
    let paras = paragraphs(&e.text);
    let Some(p) = paras.get(pi) else { return };
    if let Kind::Task(done) = p.kind {
        let marker = &e.text[p.start..p.content];
        let new = if done { marker.replacen("[x]", "[ ]", 1).replacen("[X]", "[ ]", 1) } else { marker.replacen("[ ]", "[x]", 1) };
        replace_marker(e, p, &new);
    }
}

/// Bold, italic…: puts the selection between two `marker`s (the cursor after them); else
/// steps over a closing `marker` at the cursor, or inserts a pair of them with the cursor
/// in between.
pub fn inline_marker(e: &mut Editor, marker: &str) {
    if let Some(r) = e.selection() {
        // Within one line, and without the spaces around it.
        let line_end = e.text[r.start..r.end].find('\n').map_or(r.end, |i| r.start + i);
        let inner = &e.text[r.start..line_end];
        let start = r.start + (inner.len() - inner.trim_start().len());
        let end = (start + e.text[start..line_end].trim_end().len()).max(start);
        if start < end {
            e.text.insert_str(end, marker);
            e.text.insert_str(start, marker);
            e.cursor = end + 2 * marker.len();
            e.anchor = None;
            e.dirty = true;
            return;
        }
    }
    if e.text[e.cursor..].starts_with(marker) {
        e.cursor += marker.len();
        return;
    }
    e.text.insert_str(e.cursor, &format!("{}{}", marker, marker));
    e.cursor += marker.len();
    e.dirty = true;
}


#[cfg(test)]
mod tests {
    use super::*;

    struct Mono;

    impl Measure for Mono {
        fn advance(&mut self, _: Look, _: char) -> i32 {
            10
        }

        fn line(&mut self, size: Size) -> (i32, i32) {
            match size {
                Size::Title => (30, 40),
                _ => (15, 20),
            }
        }
    }

    fn geo(width: i32) -> Geo {
        Geo { width, indent: 20, item: 30, quote: 20, chip_pad: 5, chip_gap: 10, chip_line: 30, title_gap: 0 }
    }

    fn kinds(text: &str) -> Vec<(Kind, &str)> {
        paragraphs(text).into_iter().map(|p| (p.kind, &text[p.content..p.end])).collect()
    }

    fn editor(text: &str, cursor: &str) -> Editor {
        let mut e = Editor::new(text.to_string(), false);
        e.cursor = text.find(cursor).unwrap();
        e
    }

    #[test]
    fn blocks() {
        let text = "# Tiêu đề\nĐoạn\n- mục\n  - [ ] việc\n- [x] xong\n- [ ]\n3. ba\n> trích\n## Hai\n#java #oop\n```\nx\n```";
        assert_eq!(kinds(text), vec![
            (Kind::Title, "Tiêu đề"), (Kind::Plain, "Đoạn"), (Kind::Bullet, "mục"), (Kind::Task(false), "việc"),
            (Kind::Task(true), "xong"), (Kind::Task(false), ""), (Kind::Numbered(3, '.'), "ba"),
            (Kind::Quote, "trích"), (Kind::Heading(2), "Hai"), (Kind::Labels, "#java #oop"),
            (Kind::Fence, "```"), (Kind::Code, "x"), (Kind::Fence, "```"),
        ]);
        assert_eq!(paragraphs(text)[3].level, 1);
    }

    #[test]
    fn inline_segments() {
        let text = "T\na **b** _c_ ~~d~~ `e*f` snake_case 2 * 3";
        let p = &paragraphs(text)[1];
        let segs: Vec<(&str, bool)> = segments(text, p).iter()
            .filter(|s| !s.look.marker).map(|s| (&text[s.start..s.end], s.look.bold || s.look.italic || s.look.strike || s.look.code))
            .collect();
        assert_eq!(segs, vec![("a ", false), ("b", true), (" ", false), ("c", true), (" ", false), ("d", true),
                              (" ", false), ("e*f", true), (" snake_case 2 * 3", false)]);
    }

    #[test]
    fn wrapping_and_cursor() {
        let text = "T\n- aaa bbb";
        let l = layout(text, &geo(90), &mut Mono);
        // The bullet's text starts at 30: "aaa " fits, "bbb" wraps.
        let shown: Vec<&str> = l.lines.iter().map(|v| &text[v.start..v.end]).collect();
        assert_eq!(shown, vec!["T", "aaa ", "bbb"]);
        assert_eq!(layout("T\n\nx", &geo(90), &mut Mono).lines[1].height, 12);
        assert_eq!(l.lines[1].y, 40);
        let b = text.find("bbb").unwrap();
        assert_eq!(l.line_of(b), 2);
        assert_eq!(l.x_of(b + 1), 40);
        assert_eq!(l.index_at(1, 1000), b - 1);
        assert_eq!(l.index_at(2, 0), b);
    }

    #[test]
    fn lists() {
        let mut e = editor("T\n- [x] một", "một");
        e.cursor = e.text.len();
        submit(&mut e);
        assert_eq!(e.text, "T\n- [x] một\n- [ ] ");
        submit(&mut e);
        assert_eq!(e.text, "T\n- [x] một\n");
        let mut e = editor("T\n1. a", "a");
        e.cursor = e.text.len();
        submit(&mut e);
        assert_eq!(e.text, "T\n1. a\n2. ");
        let mut e = editor("T\n  - a", "a");
        delete_backward(&mut e);
        assert_eq!(e.text, "T\n- a");
        delete_backward(&mut e);
        assert_eq!(e.text, "T\na");
        delete_backward(&mut e);
        assert_eq!((e.text.as_str(), e.cursor), ("Ta", 1));
    }

    #[test]
    fn moving() {
        let mut e = editor("T\n- [ ] ab\nc", "ab");
        move_backward(&mut e);
        assert_eq!(e.cursor, 1);
        move_forward(&mut e);
        assert_eq!(e.cursor, e.text.find("ab").unwrap());
        e.cursor = e.text.find("\nc").unwrap();
        delete_forward(&mut e);
        assert_eq!(e.text, "T\n- [ ] abc");
    }

    #[test]
    fn toggles() {
        let mut e = editor("T\nviệc", "việc");
        toggle_block(&mut e, Block::Task);
        assert_eq!(e.text, "T\n- [ ] việc");
        toggle_task(&mut e, 1);
        assert_eq!(e.text, "T\n- [x] việc");
        toggle_block(&mut e, Block::Bullet);
        assert_eq!(e.text, "T\n- việc");
        toggle_block(&mut e, Block::Heading);
        assert_eq!(e.text, "T\n# việc");
        toggle_block(&mut e, Block::Heading);
        assert_eq!(e.text, "T\n## việc");
        toggle_block(&mut e, Block::Heading);
        assert_eq!(e.text, "T\nviệc");
        assert_eq!(e.cursor, e.text.find("việc").unwrap());
        e.cursor = e.text.len();
        inline_marker(&mut e, "**");
        assert_eq!((e.text.as_str(), e.cursor), ("T\nviệc****", e.text.len() - 2));
        inline_marker(&mut e, "**");
        assert_eq!(e.cursor, e.text.len());
        let mut e = editor("T\nmột hai\nba", "hai");
        // From the space before "hai" into the next line.
        e.cursor = e.text.find("ba").unwrap() + 1;
        e.anchor = Some(e.text.find("hai").unwrap() - 1);
        inline_marker(&mut e, "*");
        assert_eq!(e.text, "T\nmột *hai*\nba");
        assert_eq!(e.cursor, e.text.find("\nba").unwrap());
    }


    /// Counts what is measured; bold is wider, to tell looks apart.
    struct Counting(usize);

    impl Measure for Counting {
        fn advance(&mut self, look: Look, _: char) -> i32 {
            self.0 += 1;
            if look.bold { 12 } else { 10 }
        }

        fn line(&mut self, size: Size) -> (i32, i32) {
            Mono.line(size)
        }
    }

    fn assert_same(a: &Layout, b: &Layout, text: &str) {
        assert_eq!((&a.paras, &a.segs, &a.widths, &a.lines, a.height), (&b.paras, &b.segs, &b.widths, &b.lines, b.height), "{:?}", text);
    }

    #[test]
    fn relayout_is_layout() {
        let pieces = ["a", "é", " ", "\n", "\n\n", "**", "`", "```\n", "- ", "- [ ] việc\n", "# ", "> ", "#nhãn ", "word word word ", "1. "];
        let geo = Geo { title_gap: 7, ..geo(90) };
        let mut text = "Title\n\nSome words here\n- one\n- two **bold**\n```\ncode\n```\n#label".to_string();
        let mut l = layout(&text, &geo, &mut Counting(0));
        // Edits anywhere, from a small generator: always as if laid out from nothing.
        let mut seed: usize = 12345;
        let mut random = |n: usize| {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345) & 0x7fff_ffff;
            (seed >> 8) % n
        };
        for _ in 0..3000 {
            let at = |i: usize, text: &str| (0..=i).rev().find(|&i| text.is_char_boundary(i)).unwrap();
            let start = at(random(text.len() + 1), &text);
            if random(5) < 2 || text.len() > 400 {
                let end = at((start + random(12)).min(text.len()), &text).max(start);
                text.replace_range(start..end, "");
            } else {
                text.insert_str(start, pieces[random(pieces.len())]);
            }
            l = relayout(l, &text, &geo, &mut Counting(0));
            assert_same(&l, &layout(&text, &geo, &mut Counting(0)), &text);
        }
        // Another width: all of it again.
        let wide = Geo { width: 200, ..geo.clone() };
        assert_same(&relayout(l, &text, &wide, &mut Counting(0)), &layout(&text, &wide, &mut Counting(0)), &text);
    }

    #[test]
    fn typing_measures_one_paragraph() {
        let mut text = "Title\n".to_string() + &"a line of a long note\n".repeat(500);
        let geo = geo(300);
        let l = layout(&text, &geo, &mut Counting(0));
        text.insert(6 + 22 * 250, 'x');
        let mut m = Counting(0);
        let again = relayout(l, &text, &geo, &mut m);
        assert_eq!(m.0, 22);
        assert_same(&again, &layout(&text, &geo, &mut Counting(0)), "");
    }
}
