//! List rows in the style of Settings: an icon, a bold title with a grey subtitle, a value
//! on the right, then a chevron and/or a control (switch, radio, check, box); dimmed when
//! disabled, highlighted when selected, a thin grey separator below. Re-exported by `ui`.
//!
//! Like the header, a [`ListRow`] is built at each use from the app's state and drawn in
//! the rectangle the app laid out; [`ListRow::layout`] says where its parts are, for hit
//! tests (a control's tap zone) and for an app that draws its own lead (a cover, a file
//! badge) in [`Lead::Slot`].
//!
//! ```ignore
//! ListRow::new("Wi-Fi").icon("wifi").value(essid).chevron().draw(fb, fonts, &r);
//! ListRow::new("SSH").icon("terminal").subtitle("Remote access").control(Control::Switch(on)).draw(fb, fonts, &r);
//! ```

use crate::color::{Color, BLACK, WHITE, GRAY06, GRAY08, GRAY12, GRAY13};
use crate::font::{Fonts, Style};
use crate::framebuffer::Framebuffer;
use crate::geom::{Point, Rectangle};
use crate::widgets::*;

/// The rows' side margin: their icons line up with the header's.
pub const LIST_MARGIN: f32 = HEADER_MARGIN;
/// A row with a title alone, at 300 DPI.
pub const LIST_ROW_HEIGHT: f32 = 136.0;
/// A row with a subtitle.
pub const LIST_ROW_SUB_HEIGHT: f32 = 164.0;
/// A [`RowSize::Big`] row (the main pages of Settings).
pub const LIST_ROW_BIG_HEIGHT: f32 = 180.0;
/// A [`RowSize::Small`] row (details in a sheet).
pub const LIST_ROW_SMALL_HEIGHT: f32 = 84.0;
pub const LIST_TITLE_STYLE: Style = bold(80);
/// The title of a choice (radio) or of a label/value row: regular, like the values.
pub const LIST_CHOICE_STYLE: Style = sans(80);
pub const LIST_SUBTITLE_STYLE: Style = sans(64);
pub const LIST_VALUE_STYLE: Style = sans(68);
pub const LIST_SECTION_STYLE: Style = bold(72);
const SMALL_TITLE_STYLE: Style = sans(72);
const BIG_TITLE_STYLE: Style = bold(88);

/// What goes at the left of a row.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Lead<'a> {
    /// Nothing: the title starts at the margin.
    None,
    /// An icon (`icons/ui-<name>.svg`).
    Icon(&'a str),
    /// The icon's place, left empty for the app to draw in ([`ListRowLayout::lead`]).
    Slot,
}

/// What goes at the right of a row, after the value and the chevron.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Control<'a> {
    None,
    /// An on/off switch.
    Switch(bool),
    /// A ring, filled when chosen: one choice among several.
    Radio(bool),
    /// A round check, as when selecting files.
    Check(bool),
    /// A square check box.
    Box(bool),
    /// An icon (more, info…).
    Icon(&'a str),
}

/// Where the separator below a row starts.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum Separator {
    None,
    /// Under the text, after the icon (rows that lead to a page).
    Text,
    /// From margin to margin.
    Full,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum RowSize {
    /// Details in a sheet: icon 46, regular title, narrow icon column.
    Small,
    Normal,
    /// The main list of a screen: a bigger icon and title.
    Big,
}

/// Where a [`ListRow`]'s parts are.
#[derive(Debug, Copy, Clone)]
pub struct ListRowLayout {
    /// The center of the lead (icon or slot) and its size.
    pub lead: Point,
    pub lead_size: i32,
    /// Where the title starts, and where it must stop.
    pub text_x: i32,
    pub text_max_x: i32,
    /// The control's tap zone, from the divider (or the control's left) to the row's right
    /// edge: taps there toggle, taps elsewhere open.
    pub control: Option<Rectangle>,
}

/// One row of a list. See the module's documentation.
#[derive(Clone)]
pub struct ListRow<'a> {
    pub lead: Lead<'a>,
    pub title: &'a str,
    pub subtitle: Option<&'a str>,
    pub value: Option<&'a str>,
    pub chevron: bool,
    pub control: Control<'a>,
    /// A regular title (choices, label/value rows) instead of a bold one.
    pub regular: bool,
    pub size: RowSize,
    /// Greyed out: disabled, or not there yet.
    pub dim: bool,
    /// On a light grey card (selected, or open in a sheet); no separator then.
    pub highlight: bool,
    pub separator: Separator,
    pub margin: i32,
    /// Overrides of the title's and subtitle's styles (Audiobooks' serif).
    pub styles: Option<(&'a Style, &'a Style)>,
}

impl<'a> ListRow<'a> {
    pub fn new(title: &'a str) -> ListRow<'a> {
        ListRow {
            lead: Lead::None, title, subtitle: None, value: None, chevron: false, control: Control::None,
            regular: false, size: RowSize::Normal, dim: false, highlight: false, separator: Separator::Text,
            margin: px(LIST_MARGIN), styles: None,
        }
    }

    pub fn icon(mut self, name: &'a str) -> Self {
        self.lead = Lead::Icon(name);
        self
    }

    pub fn lead(mut self, lead: Lead<'a>) -> Self {
        self.lead = lead;
        self
    }

    pub fn subtitle(mut self, sub: impl Into<Option<&'a str>>) -> Self {
        self.subtitle = sub.into();
        self
    }

    pub fn value(mut self, value: impl Into<Option<&'a str>>) -> Self {
        self.value = value.into();
        self
    }

    pub fn chevron(mut self) -> Self {
        self.chevron = true;
        self
    }

    pub fn control(mut self, control: Control<'a>) -> Self {
        self.control = control;
        self
    }

    pub fn regular(mut self) -> Self {
        self.regular = true;
        self
    }

    pub fn size(mut self, size: RowSize) -> Self {
        self.size = size;
        self
    }

    pub fn dim(mut self, dim: bool) -> Self {
        self.dim = dim;
        self
    }

    pub fn highlight(mut self, on: bool) -> Self {
        self.highlight = on;
        self
    }

    pub fn separator(mut self, separator: Separator) -> Self {
        self.separator = separator;
        self
    }

    pub fn margin(mut self, margin: i32) -> Self {
        self.margin = margin;
        self
    }

    pub fn styles(mut self, title: &'a Style, subtitle: &'a Style) -> Self {
        self.styles = Some((title, subtitle));
        self
    }

    /// The height this row wants.
    pub fn height(&self) -> i32 {
        px(match self.size {
            RowSize::Small => LIST_ROW_SMALL_HEIGHT,
            RowSize::Big => LIST_ROW_BIG_HEIGHT,
            RowSize::Normal if self.subtitle.is_some() => LIST_ROW_SUB_HEIGHT,
            RowSize::Normal => LIST_ROW_HEIGHT,
        })
    }

    fn icon_size(&self) -> i32 {
        px(match self.size { RowSize::Small => 46.0, RowSize::Normal => 60.0, RowSize::Big => 66.0 })
    }

    fn title_style(&self) -> &'a Style {
        if let Some((t, _)) = self.styles {
            return t;
        }
        match (self.size, self.regular) {
            (RowSize::Small, _) => &SMALL_TITLE_STYLE,
            (RowSize::Big, false) => &BIG_TITLE_STYLE,
            (_, true) => &LIST_CHOICE_STYLE,
            _ => &LIST_TITLE_STYLE,
        }
    }

    fn control_size(&self) -> (i32, i32) {
        match self.control {
            Control::None => (0, 0),
            Control::Switch(_) => (px(112.0), px(62.0)),
            Control::Radio(_) | Control::Box(_) => (px(54.0), px(54.0)),
            Control::Check(_) => (px(48.0), px(48.0)),
            Control::Icon(_) => (px(56.0), px(56.0)),
        }
    }

    pub fn layout(&self, r: &Rectangle) -> ListRowLayout {
        let left = r.min.x + self.margin;
        let right = r.max.x - self.margin;
        let cy = r.center().y;
        let lead_size = self.icon_size();
        // The icon's left edge lines up with the margin, like the header's icons.
        let column = if self.size == RowSize::Small { px(80.0) } else { px(112.0) };
        let (lead, text_x) = match self.lead {
            Lead::None => (pt!(left, cy), left),
            _ => (pt!(left + px(30.0).max(lead_size / 2), cy), left + column),
        };
        let mut x = right;
        let mut control = None;
        let (cw, _) = self.control_size();
        if cw > 0 {
            x -= cw;
            // With a chevron too, the control has its own tap zone, behind a divider.
            let zone = if self.chevron { x - px(40.0) } else { x - px(24.0) };
            control = Some(rect![zone, r.min.y, r.max.x, r.max.y]);
            x = zone - if self.chevron { px(16.0) } else { 0 };
        }
        if self.chevron {
            x -= px(64.0);
        }
        ListRowLayout { lead, lead_size, text_x, text_max_x: x, control }
    }

    /// Draws the row in `r` (white below it is the app's business) and says where its parts are.
    pub fn draw(&self, fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: &Rectangle) -> ListRowLayout {
        let l = self.layout(r);
        let left = r.min.x + self.margin;
        let right = r.max.x - self.margin;
        let cy = r.center().y;
        if self.highlight {
            let hl = rect![left - px(22.0), r.min.y + px(6.0), right + px(22.0), r.max.y - px(6.0)];
            rounded(fb, &hl, px(18.0), GRAY13, None);
        }
        let ink = if self.dim { GRAY08 } else { BLACK };
        if let Lead::Icon(name) = self.lead {
            draw_icon(fb, name, l.lead_size, l.lead, ink);
        }

        // From the right: the control, the divider, the chevron, the value.
        let (cw, ch) = self.control_size();
        let mut x = right;
        if cw > 0 {
            let c = rect![right - cw, cy - ch / 2, right, cy + ch - ch / 2];
            match self.control {
                Control::Switch(on) => draw_switch(fb, &c, on),
                Control::Radio(on) => draw_radio(fb, c.center(), cw, on),
                Control::Check(on) => draw_check(fb, c.center(), cw, on, if self.highlight { GRAY13 } else { WHITE }),
                Control::Box(on) => draw_checkbox(fb, &c, on),
                Control::Icon(name) => draw_icon(fb, name, cw, c.center(), ink),
                Control::None => (),
            }
            x = l.control.map_or(c.min.x, |z| z.min.x);
            if self.chevron {
                vline(fb, x, cy - px(36.0), cy + px(36.0), px(2.0), GRAY12);
                x -= px(16.0);
            }
        }
        if self.chevron {
            draw_icon(fb, "chevron-right", px(44.0), pt!(x - px(22.0), cy), if self.highlight { GRAY06 } else { ink });
        }
        let mut max_x = l.text_max_x;
        if let Some(v) = self.value {
            let w = text_width(fonts, &LIST_VALUE_STYLE, v).min((right - l.text_x) * 3 / 5);
            let color = if self.dim { GRAY08 } else if self.chevron || self.regular || self.control != Control::None { GRAY06 } else { BLACK };
            draw_label(fb, fonts, &LIST_VALUE_STYLE, v, &rect![max_x - w, r.min.y, max_x, r.max.y], max_x - w, color);
            max_x -= w + px(24.0);
        }

        // The title, and the subtitle under it, centered as a block.
        let ts = self.title_style();
        let ss = self.styles.map_or(&LIST_SUBTITLE_STYLE, |s| s.1);
        let tm = metrics(fonts, ts);
        let width = Some((max_x - l.text_x).max(px(40.0)));
        match self.subtitle {
            Some(sub) => {
                let sm = metrics(fonts, ss);
                let gap = px(16.0);
                let block = tm.x_height + gap + sm.ascender + tm.ascender - tm.x_height;
                let base = cy - block / 2 + tm.ascender;
                draw_text(fb, fonts, ts, self.title, l.text_x, base, width, ink);
                draw_text(fb, fonts, ss, sub, l.text_x, base + gap + sm.ascender + px(6.0), width, if self.dim { GRAY08 } else { GRAY06 });
            },
            None => {
                draw_text(fb, fonts, ts, self.title, l.text_x, cy + tm.x_height / 2, width, ink);
            },
        }

        let from = match self.separator {
            Separator::None => None,
            _ if self.highlight => None,
            Separator::Text => Some(l.text_x),
            Separator::Full => Some(left),
        };
        if let Some(from) = from {
            let line = px(2.0).max(1);
            hline(fb, from, right, r.max.y - line, line, GRAY12);
        }
        l
    }
}

/// A section's title over a group of rows: bold, near the bottom of `r`.
pub fn draw_section(fb: &mut dyn Framebuffer, fonts: &mut Fonts, r: &Rectangle, title: &str) {
    let left = r.min.x + px(LIST_MARGIN);
    draw_text(fb, fonts, &LIST_SECTION_STYLE, title, left, r.max.y - px(24.0), Some(r.width() as i32 - 2 * px(LIST_MARGIN)), BLACK);
}

/// A switch: a black pill with the knob on the right when on, an outlined one when off.
pub fn draw_switch(fb: &mut dyn Framebuffer, r: &Rectangle, on: bool) {
    let h = r.height() as i32;
    let pad = px(7.0);
    if on {
        rounded(fb, r, h / 2, BLACK, None);
        let k = rect![r.max.x - h + pad, r.min.y + pad, r.max.x - pad, r.max.y - pad];
        rounded(fb, &k, (h - 2 * pad) / 2, WHITE, None);
    } else {
        rounded(fb, r, h / 2, WHITE, None);
        outline(fb, r, h / 2, px(3.5), GRAY06);
        let k = rect![r.min.x + pad, r.min.y + pad, r.min.x + h - pad, r.max.y - pad];
        rounded(fb, &k, (h - 2 * pad) / 2, WHITE, None);
        outline(fb, &k, (h - 2 * pad) / 2, px(3.5), GRAY06);
    }
}

/// A ring of diameter `size`, with a black dot inside when chosen.
pub fn draw_radio(fb: &mut dyn Framebuffer, center: Point, size: i32, on: bool) {
    let ring = rect![center.x - size / 2, center.y - size / 2, center.x + size / 2, center.y + size / 2];
    outline(fb, &ring, size / 2, px(4.0), BLACK);
    if on {
        let dot = size / 2 - px(12.0);
        rounded(fb, &rect![center.x - dot, center.y - dot, center.x + dot, center.y + dot], dot, BLACK, None);
    }
}

/// A round check of diameter `size`: black with a white tick when on, a grey ring on `bg` when off.
pub fn draw_check(fb: &mut dyn Framebuffer, center: Point, size: i32, on: bool, bg: Color) {
    if on {
        disk(fb, center, size / 2, BLACK, None);
        draw_icon(fb, "check", size * 34 / 48, center, WHITE);
    } else {
        disk(fb, center, size / 2, bg, Some((px(3.0), GRAY08)));
    }
}

/// A square check box: black with a white tick when on, outlined when off.
pub fn draw_checkbox(fb: &mut dyn Framebuffer, r: &Rectangle, on: bool) {
    if on {
        rounded(fb, r, px(8.0), BLACK, None);
        draw_icon(fb, "check", r.width() as i32 * 48 / 58, r.center(), WHITE);
    } else {
        outline(fb, r, px(8.0), px(3.0), BLACK);
    }
}
