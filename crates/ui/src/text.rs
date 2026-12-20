//! Text helpers.

/// Lowercase, without accents, for searching: "Đà Nẵng" → "da nang".
/// [`fold`] of one character, its folded characters given to `emit`: no allocation.
pub fn fold_char(c: char, mut emit: impl FnMut(char)) {
    use unicode_normalization::char::{decompose_canonical, is_combining_mark};
    decompose_canonical(c, |d| {
        if !is_combining_mark(d) {
            let d = match d { 'đ' | 'Đ' => 'd', _ => d };
            d.to_lowercase().for_each(&mut emit);
        }
    });
}

pub fn fold(text: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    use unicode_normalization::char::is_combining_mark;
    text.nfd().filter(|c| !is_combining_mark(*c))
        .map(|c| match c { 'đ' | 'Đ' => 'd', _ => c })
        .flat_map(char::to_lowercase)
        .collect()
}
