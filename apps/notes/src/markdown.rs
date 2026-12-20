//! A small Markdown subset, line by line (notes keep their line breaks):
//! headings, bullets, numbered items, tasks (`- [ ]`, `- [x]`), quotes, code fences,
//! rules, and inline `**bold**`, `*italic*`, `~~strike~~`, `++underline++`, `` `code` ``
//! and `[links](url)`.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockKind {
    Heading(u8),
    Paragraph,
    Bullet,
    Numbered(String),
    Task { done: bool, line: usize },
    Quote,
    Code,
    Rule,
    Blank,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SpanStyle {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strike: bool,
    pub underline: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub style: SpanStyle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub kind: BlockKind,
    // Nesting level of list items (two spaces or a tab per level).
    pub indent: usize,
    pub spans: Vec<Span>,
}

fn indent_of(line: &str) -> (usize, &str) {
    let mut width = 0;
    for (i, c) in line.char_indices() {
        match c {
            ' ' => width += 1,
            '\t' => width += 2,
            _ => return (width / 2, &line[i..]),
        }
    }
    (width / 2, "")
}

fn task_of(rest: &str) -> Option<(bool, &str)> {
    let rest = rest.strip_prefix('[')?;
    let mut chars = rest.chars();
    let done = match chars.next()? {
        ' ' => false,
        'x' | 'X' => true,
        _ => return None,
    };
    let rest = chars.as_str().strip_prefix(']')?;
    Some((done, rest.trim_start()))
}

fn numbered(line: &str) -> Option<(String, &str)> {
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if digits == 0 || digits > 3 {
        return None;
    }
    let rest = &line[digits..];
    let rest = rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") "))?;
    Some((format!("{}.", &line[..digits]), rest))
}

fn is_rule(line: &str) -> bool {
    let t: String = line.chars().filter(|c| !c.is_whitespace()).collect();
    t.len() >= 3 && (t.chars().all(|c| c == '-') || t.chars().all(|c| c == '*') || t.chars().all(|c| c == '_'))
}

pub fn parse(text: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut in_code = false;
    for (n, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_code = !in_code;
            continue;
        }
        if in_code {
            blocks.push(Block { kind: BlockKind::Code, indent: 0,
                                spans: vec![Span { text: line.replace('\t', "    "),
                                                   style: SpanStyle { code: true, ..Default::default() } }] });
            continue;
        }
        if trimmed.is_empty() {
            blocks.push(Block { kind: BlockKind::Blank, indent: 0, spans: Vec::new() });
            continue;
        }
        let (indent, rest) = indent_of(line);
        let (kind, content) = if is_rule(trimmed) {
            (BlockKind::Rule, "")
        } else if let Some(level) = heading_level(trimmed) {
            (BlockKind::Heading(level), trimmed[level as usize..].trim())
        } else if let Some(item) = rest.strip_prefix("- ").or_else(|| rest.strip_prefix("* "))
                                       .or_else(|| rest.strip_prefix("+ ")) {
            match task_of(item) {
                Some((done, content)) => (BlockKind::Task { done, line: n }, content),
                None => (BlockKind::Bullet, item.trim_start()),
            }
        } else if let Some((label, content)) = numbered(rest) {
            (BlockKind::Numbered(label), content.trim_start())
        } else if let Some(quote) = trimmed.strip_prefix('>') {
            (BlockKind::Quote, quote.trim_start())
        } else {
            (BlockKind::Paragraph, trimmed)
        };
        let indent = match kind {
            BlockKind::Bullet | BlockKind::Numbered(_) | BlockKind::Task { .. } => indent,
            _ => 0,
        };
        blocks.push(Block { kind, indent, spans: inline(content) });
    }
    blocks
}

fn heading_level(line: &str) -> Option<u8> {
    let level = line.chars().take_while(|&c| c == '#').count();
    if (1..=6).contains(&level) && line[level..].starts_with(' ') {
        Some(level as u8)
    } else {
        None
    }
}

/// Inline styles. Unbalanced markers are kept as they are.
pub fn inline(text: &str) -> Vec<Span> {
    let mut spans: Vec<Span> = Vec::new();
    let mut style = SpanStyle::default();
    let mut current = String::new();
    let mut rest = text;

    let flush = |current: &mut String, spans: &mut Vec<Span>, style: SpanStyle| {
        if !current.is_empty() {
            spans.push(Span { text: std::mem::take(current), style });
        }
    };

    while let Some(c) = rest.chars().next() {
        if style.code {
            if c == '`' {
                flush(&mut current, &mut spans, style);
                style.code = false;
            } else {
                current.push(c);
            }
            rest = &rest[c.len_utf8()..];
            continue;
        }
        if c == '`' && rest[1..].contains('`') {
            flush(&mut current, &mut spans, style);
            style.code = true;
            rest = &rest[1..];
            continue;
        }
        if let Some(m) = ["**", "~~", "++"].into_iter().find(|m| rest.starts_with(m)) {
            let on = match m { "**" => style.bold, "~~" => style.strike, _ => style.underline };
            if on || rest[2..].contains(m) {
                flush(&mut current, &mut spans, style);
                match m {
                    "**" => style.bold = !style.bold,
                    "~~" => style.strike = !style.strike,
                    _ => style.underline = !style.underline,
                }
            } else {
                current.push_str(m);
            }
            rest = &rest[2..];
            continue;
        }
        if c == '*' && (style.italic || (!rest[1..].starts_with(' ') && rest[1..].contains('*'))) {
            flush(&mut current, &mut spans, style);
            style.italic = !style.italic;
            rest = &rest[1..];
            continue;
        }
        if c == '[' {
            if let Some(close) = rest.find("](") {
                if let Some(end) = rest[close..].find(')') {
                    current.push_str(&rest[1..close]);
                    rest = &rest[close + end + 1..];
                    continue;
                }
            }
        }
        current.push(c);
        rest = &rest[c.len_utf8()..];
    }
    flush(&mut current, &mut spans, style);
    spans
}

/// Ticks or unticks the task on line `line`: only its marker's state, where `parse` found it
/// (a `[ ]` further on the line is the task's text), the rest of the line as it was.
pub fn toggle_task(text: &str, line: usize) -> String {
    let mut out = String::with_capacity(text.len());
    for (n, l) in text.split_inclusive('\n').enumerate() {
        if n == line {
            let (_, rest) = indent_of(l);
            let start = l.len() - rest.len();
            let is_item = rest.starts_with("- ") || rest.starts_with("* ") || rest.starts_with("+ ");
            if let Some((done, _)) = is_item.then(|| task_of(&rest[2..])).flatten() {
                // "- [" then the state, one byte.
                let at = start + 3;
                out.push_str(&l[..at]);
                out.push(if done { ' ' } else { 'x' });
                out.push_str(&l[at + 1..]);
                continue;
            }
        }
        out.push_str(l);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(spans: &[Span]) -> Vec<(&str, bool, bool, bool)> {
        spans.iter().map(|s| (s.text.as_str(), s.style.bold, s.style.italic, s.style.code)).collect()
    }

    #[test]
    fn blocks() {
        let text = "# Tiêu đề\nĐoạn văn\n\n- mục\n  - [ ] việc\n- [x] xong\n1. một\n> trích\n---\n```\nlet x = 1;\n```";
        let kinds: Vec<_> = parse(text).into_iter().map(|b| (b.kind, b.indent)).collect();
        assert_eq!(kinds, vec![
            (BlockKind::Heading(1), 0), (BlockKind::Paragraph, 0), (BlockKind::Blank, 0),
            (BlockKind::Bullet, 0), (BlockKind::Task { done: false, line: 4 }, 1),
            (BlockKind::Task { done: true, line: 5 }, 0), (BlockKind::Numbered("1.".into()), 0),
            (BlockKind::Quote, 0), (BlockKind::Rule, 0), (BlockKind::Code, 0),
        ]);
    }

    #[test]
    fn inline_styles() {
        assert_eq!(plain(&inline("a **b** *c* `d*e` [f](g) 2 * 3")),
                   vec![("a ", false, false, false), ("b", true, false, false), (" ", false, false, false),
                        ("c", false, true, false), (" ", false, false, false), ("d*e", false, false, true),
                        (" f 2 * 3", false, false, false)]);
        assert_eq!(plain(&inline("**không đóng")), vec![("**không đóng", false, false, false)]);
        let spans = inline("a ~~b~~ ++c++");
        assert!(spans[1].style.strike && spans[3].style.underline);
    }

    #[test]
    fn toggling() {
        let text = "- [ ] a\n- [x] b\n";
        assert_eq!(toggle_task(text, 0), "- [x] a\n- [x] b\n");
        assert_eq!(toggle_task(text, 1), "- [ ] a\n- [ ] b\n");
        assert_eq!(toggle_task("- [ ] c", 0), "- [x] c");
        // The marker, not a "[ ]" in the task's text; the line ending as it was.
        assert_eq!(toggle_task("- [x] Xem ví dụ [ ]\r\n", 0), "- [ ] Xem ví dụ [ ]\r\n");
        assert_eq!(toggle_task("  * [ ] a [x]", 0), "  * [x] a [x]");
        assert_eq!(toggle_task("not a task [ ]", 0), "not a task [ ]");
    }
}
