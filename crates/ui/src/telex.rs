//! Telex Vietnamese input, stateless: the word before the cursor is decomposed into
//! letters, marks and a tone, the key is applied, and the word is composed again.
//! Since nothing is remembered between keys, backspace and cursor moves just work.
//!
//! Marks: aa â, ee ê, oo ô, aw ă, ow ơ, uw ư, uow ươ, dd đ, a lone w gives ư.
//! Tones: s sắc, f huyền, r hỏi, x ngã, j nặng, z removes the tone.
//! Typing a mark or a tone key twice undoes it (ass → as, aaa → aa, ww → w).
//! Tones go where the old style puts them: hòa, thủy, toán, người.
//! A letter that makes the word impossible in Vietnamese gives back the keys as typed
//! (book, good), and huyền, hỏi, ngã never go on a syllable ending in c, ch, p or t (catf).
//! The keys come back in the order they were typed (example, not eamxple): [`insert`]
//! remembers them for the word being typed; after an edit they're guessed from the word.

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
enum Mark {
    None,
    Circumflex,
    Breve,
    Horn,
    Stroke,
}

#[derive(Debug, Copy, Clone)]
struct Letter {
    base: char,
    mark: Mark,
    upper: bool,
}

impl Letter {
    fn is_vowel(&self) -> bool {
        matches!(self.base, 'a' | 'e' | 'i' | 'o' | 'u' | 'y')
    }
}

// Rows: base vowel with its mark. Columns: no tone, sắc, huyền, hỏi, ngã, nặng.
const VOWELS: [(char, Mark, [char; 6]); 12] = [
    ('a', Mark::None, ['a', 'á', 'à', 'ả', 'ã', 'ạ']),
    ('a', Mark::Breve, ['ă', 'ắ', 'ằ', 'ẳ', 'ẵ', 'ặ']),
    ('a', Mark::Circumflex, ['â', 'ấ', 'ầ', 'ẩ', 'ẫ', 'ậ']),
    ('e', Mark::None, ['e', 'é', 'è', 'ẻ', 'ẽ', 'ẹ']),
    ('e', Mark::Circumflex, ['ê', 'ế', 'ề', 'ể', 'ễ', 'ệ']),
    ('i', Mark::None, ['i', 'í', 'ì', 'ỉ', 'ĩ', 'ị']),
    ('o', Mark::None, ['o', 'ó', 'ò', 'ỏ', 'õ', 'ọ']),
    ('o', Mark::Circumflex, ['ô', 'ố', 'ồ', 'ổ', 'ỗ', 'ộ']),
    ('o', Mark::Horn, ['ơ', 'ớ', 'ờ', 'ở', 'ỡ', 'ợ']),
    ('u', Mark::None, ['u', 'ú', 'ù', 'ủ', 'ũ', 'ụ']),
    ('u', Mark::Horn, ['ư', 'ứ', 'ừ', 'ử', 'ữ', 'ự']),
    ('y', Mark::None, ['y', 'ý', 'ỳ', 'ỷ', 'ỹ', 'ỵ']),
];

const TONE_KEYS: [char; 5] = ['s', 'f', 'r', 'x', 'j'];

const INITIALS: [&str; 29] = [
    "", "b", "c", "ch", "d", "đ", "g", "gh", "gi", "h", "k", "kh", "l", "m", "n",
    "ng", "ngh", "nh", "p", "ph", "q", "qu", "r", "s", "t", "th", "tr", "v", "x",
];

const FINALS: [&str; 9] = ["", "c", "ch", "m", "n", "ng", "nh", "p", "t"];

fn decompose_char(c: char) -> Option<(Letter, usize)> {
    let lower = c.to_lowercase().next()?;
    let upper = lower != c;
    for &(base, mark, forms) in VOWELS.iter() {
        if let Some(tone) = forms.iter().position(|&f| f == lower) {
            return Some((Letter { base, mark, upper }, tone));
        }
    }
    match lower {
        'đ' => Some((Letter { base: 'd', mark: Mark::Stroke, upper }, 0)),
        'a'..='z' => Some((Letter { base: lower, mark: Mark::None, upper }, 0)),
        _ => None,
    }
}

fn compose_char(letter: &Letter, tone: usize) -> char {
    let c = if letter.mark == Mark::Stroke {
        'đ'
    } else {
        VOWELS.iter()
              .find(|(base, mark, _)| *base == letter.base && *mark == letter.mark)
              .map(|(_, _, forms)| forms[tone])
              .unwrap_or(letter.base)
    };
    if letter.upper {
        c.to_uppercase().next().unwrap_or(c)
    } else {
        c
    }
}

fn spell(letters: &[Letter]) -> String {
    letters.iter().map(|l| if l.mark == Mark::Stroke { 'đ' } else { l.base }).collect()
}

// Split a syllable into initial consonants, vowels and final consonants:
// returns the vowels' range, or `None` if it can't be a Vietnamese syllable.
fn syllable(letters: &[Letter]) -> Option<(usize, usize)> {
    let mut start = letters.iter().position(Letter::is_vowel).unwrap_or(letters.len());
    let end = start + letters[start..].iter().take_while(|l| l.is_vowel()).count();
    if letters[end..].iter().any(Letter::is_vowel) {
        return None;
    }
    // The u of "qu" and the i of "gi" (followed by another vowel) belong to the initial.
    if start == 1 && end > start {
        let (c, v) = (letters[0].base, letters[1]);
        if (c == 'q' && v.base == 'u') ||
           (c == 'g' && v.base == 'i' && v.mark == Mark::None && end - start >= 2) {
            start += 1;
        }
    }
    if !INITIALS.contains(&spell(&letters[..start]).as_str()) ||
       !FINALS.contains(&spell(&letters[end..]).as_str()) {
        return None;
    }
    Some((start, end))
}

// Where the tone goes, old style (hòa, thủy).
fn tone_position(letters: &[Letter], start: usize, end: usize) -> Option<usize> {
    if start == end {
        return None;
    }
    if let Some(i) = (start..end).rev().find(|&i| letters[i].mark != Mark::None) {
        return Some(i);
    }
    match end - start {
        1 => Some(start),
        2 => Some(if end < letters.len() { start + 1 } else { start }),
        _ => Some(start + 1),
    }
}

fn compose_at(letters: &[Letter], tone: usize, position: Option<usize>) -> String {
    letters.iter().enumerate()
           .map(|(i, l)| compose_char(l, if Some(i) == position { tone } else { 0 }))
           .collect()
}

// Composes a word that must be a Vietnamese syllable with this tone.
fn compose(letters: &[Letter], tone: usize) -> Option<String> {
    let (start, end) = syllable(letters)?;
    // Huyền, hỏi and ngã can't go with a stop final.
    if matches!(tone, 2..=4) && matches!(spell(&letters[end..]).as_str(), "c" | "ch" | "p" | "t") {
        return None;
    }
    let position = if tone > 0 { tone_position(letters, start, end) } else { None };
    Some(compose_at(letters, tone, position))
}

// Undoing a mark adds the key as a letter, which rarely leaves a syllable (đá + d → dád,
// ớ + w → ów): the tone stays where it was.
fn undo(mut letters: Vec<Letter>, tone: usize, key: char) -> Option<String> {
    let position = if tone > 0 {
        let (start, end) = syllable(&letters)?;
        tone_position(&letters, start, end)
    } else {
        None
    };
    letters.push(literal(key)?);
    Some(compose_at(&letters, tone, position))
}

// The keys that type `word`: bôk → book. A guess (the tone key goes last): [`insert`] knows
// the keys of the word being typed.
fn keys_of(word: &str) -> Option<String> {
    let mut keys = String::with_capacity(word.len() + 2);
    let mut tone = 0;
    for c in word.chars() {
        let (letter, t) = decompose_char(c)?;
        if t > 0 {
            tone = t;
        }
        let case = |c: char| if letter.upper { c.to_ascii_uppercase() } else { c };
        keys.push(case(letter.base));
        match letter.mark {
            Mark::None => (),
            Mark::Circumflex | Mark::Stroke => keys.push(case(letter.base)),
            Mark::Breve | Mark::Horn => keys.push(case('w')),
        }
    }
    if tone > 0 {
        keys.push(TONE_KEYS[tone - 1]);
    }
    Some(keys)
}

// A letter that doesn't change anything by itself: it may move the tone (hòa + n → hoàn,
// gí + a → giá), or make the word impossible, which gives back the keys (bô + k → book).
fn plain(word: &str, typed: Option<&str>, mut letters: Vec<Letter>, tone: usize, key: char) -> Option<String> {
    // uơ with a letter after it is ươ (`uow` alone gives uơ, for thuở, huơ): muơ + n → mươn.
    let n = letters.len();
    if n >= 2 && letters[n - 1].base == 'o' && letters[n - 1].mark == Mark::Horn &&
       letters[n - 2].base == 'u' && letters[n - 2].mark == Mark::None &&
       syllable(&letters).is_some_and(|(start, _)| n - 2 >= start) {
        letters[n - 2].mark = Mark::Horn;
    }
    letters.push(literal(key)?);
    let mut inserted = word.to_string();
    inserted.push(key);
    let result = match compose(&letters, tone) {
        Some(composed) => composed,
        None => {
            let mut keys = match typed {
                Some(keys) => keys.to_string(),
                None => keys_of(word)?,
            };
            keys.push(key);
            keys
        },
    };
    (result != inserted).then_some(result)
}

fn literal(key: char) -> Option<Letter> {
    decompose_char(key).map(|(l, _)| l).filter(|l| l.mark == Mark::None)
}

/// Applies `key` to `word` (the letters right before the cursor). Returns the word
/// that replaces it, or `None` if the key should just be inserted.
pub fn apply(word: &str, key: char) -> Option<String> {
    apply_typed(word, None, key)
}

// `apply`, knowing the keys that typed `word` as they would be given back (`typed`).
fn apply_typed(word: &str, typed: Option<&str>, key: char) -> Option<String> {
    let k = key.to_lowercase().next()?;
    if !k.is_ascii_lowercase() {
        return None;
    }

    let mut letters = Vec::with_capacity(word.len() + 1);
    let mut tone = 0;
    for c in word.chars() {
        let (letter, t) = decompose_char(c)?;
        if t > 0 {
            tone = t;
        }
        letters.push(letter);
    }

    let (start, end) = syllable(&letters)?;

    if let Some(t) = TONE_KEYS.iter().position(|&c| c == k).map(|i| i + 1) {
        if start == end {
            return None;
        }
        if tone == t {
            return undo(letters, 0, key);
        }
        return compose(&letters, t);
    }

    match k {
        'z' if tone > 0 => compose(&letters, 0),
        'a' | 'e' | 'o' => {
            let Some(i) = (start..end).rev().find(|&i| letters[i].base == k) else {
                return plain(word, typed, letters, tone, key);
            };
            if letters[i].mark == Mark::Circumflex {
                letters[i].mark = Mark::None;
                return undo(letters, tone, key);
            }
            letters[i].mark = Mark::Circumflex;
            compose(&letters, tone).or_else(|| plain(word, typed, letters_of(word)?, tone, key))
        },
        'w' => {
            let pair = (start..end.saturating_sub(1))
                           .find(|&i| letters[i].base == 'u' && letters[i + 1].base == 'o');
            let targets: Vec<usize> = if let Some(i) = pair.filter(|&i| i + 2 == letters.len()) {
                // At the end of the word, the o alone: thuở, huơ. The u follows with the
                // next letter (`plain`): thuơ + n → thươn(g).
                vec![i + 1]
            } else if let Some(i) = pair {
                vec![i, i + 1]
            } else if let Some(i) = (start..end).rev().find(|&i| matches!(letters[i].base, 'o' | 'u' | 'a')) {
                vec![i]
            } else if start == end && end == letters.len() && letters.first().is_none_or(|l| l.base != 'q') {
                // A lone w: ư (but not after qu: quw stays).
                letters.push(Letter { base: 'u', mark: Mark::Horn, upper: key.is_uppercase() });
                return compose(&letters, tone);
            } else {
                return plain(word, typed, letters, tone, key);
            };
            let mark_of = |l: &Letter| if l.base == 'a' { Mark::Breve } else { Mark::Horn };
            if targets.iter().all(|&i| letters[i].mark == mark_of(&letters[i])) {
                // A lone ư at the end came from a w: ww → w, nhww → nhw.
                if let [i] = targets[..] {
                    if letters[i].base == 'u' && i == start && i + 1 == letters.len() {
                        letters.remove(i);
                        return undo(letters, tone, key);
                    }
                }
                for &i in &targets {
                    letters[i].mark = Mark::None;
                }
                return undo(letters, tone, key);
            }
            for &i in &targets {
                letters[i].mark = mark_of(&letters[i]);
            }
            compose(&letters, tone).or_else(|| plain(word, typed, letters_of(word)?, tone, key))
        },
        'd' if letters.first().is_some_and(|l| l.base == 'd') => {
            if letters[0].mark == Mark::Stroke {
                letters[0].mark = Mark::None;
                return undo(letters, tone, key);
            }
            letters[0].mark = Mark::Stroke;
            compose(&letters, tone).or_else(|| plain(word, typed, letters_of(word)?, tone, key))
        },
        _ => plain(word, typed, letters, tone, key),
    }
}

fn letters_of(word: &str) -> Option<Vec<Letter>> {
    word.chars().map(|c| decompose_char(c).map(|(l, _)| l)).collect()
}

thread_local! {
    // The word last typed through `insert` and its keys as they'd be given back (`ass`
    // gave `as`: `as`), so that `example` doesn't come back as `eamxple`.
    static TYPED: std::cell::RefCell<(String, String)> = const { std::cell::RefCell::new((String::new(), String::new())) };
}

/// Types `c` at `cursor` (a byte index, moved past what was typed): with `telex`, a
/// letter may change the word before the cursor instead of being added.
pub fn insert(text: &mut String, cursor: &mut usize, c: char, telex: bool) {
    if telex && c.is_ascii_alphabetic() {
        let start = word_start(text, *cursor);
        let word = &text[start..*cursor];
        // The keys of this word, if it's the one being typed (not after a backspace or a
        // cursor move: then they're guessed).
        let typed = TYPED.with(|t| {
            let t = t.borrow();
            (t.0 == word).then(|| t.1.clone())
        }).or_else(|| if word.is_ascii() { Some(word.to_string()) } else { keys_of(word) });
        let result = apply_typed(word, typed.as_deref(), c);
        let mut keys = typed.unwrap_or_default();
        keys.push(c);
        let end = match result {
            Some(composed) => {
                text.replace_range(start..*cursor, &composed);
                start + composed.len()
            },
            None => {
                text.insert(*cursor, c);
                *cursor + c.len_utf8()
            },
        };
        let composed = &text[start..end];
        // Plain letters (a mark or a tone undone, a word given back) are their own keys.
        if composed.is_ascii() {
            keys = composed.to_string();
        }
        TYPED.with(|t| *t.borrow_mut() = (composed.to_string(), keys));
        *cursor = end;
        return;
    }
    text.insert(*cursor, c);
    *cursor += c.len_utf8();
}

/// The start (byte index) of the word that ends at `cursor`.
pub fn word_start(text: &str, cursor: usize) -> usize {
    text[..cursor].char_indices().rev()
                  .take_while(|(_, c)| c.is_alphabetic())
                  .last()
                  .map(|(i, _)| i)
                  .unwrap_or(cursor)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(keys: &str) -> String {
        let mut text = String::new();
        for key in keys.chars() {
            let start = word_start(&text, text.len());
            match apply(&text[start..], key) {
                Some(word) => text.replace_range(start.., &word),
                None => text.push(key),
            }
        }
        text
    }

    #[test]
    fn words() {
        let cases = [
            ("vieetj", "việt"), ("Vieetj Nam", "Việt Nam"), ("nguwowif", "người"),
            ("nguowif", "người"), ("dduwowngf", "đường"), ("hoaf", "hòa"), ("thuyr", "thủy"),
            ("toans", "toán"), ("hoafn", "hoàn"), ("quas", "quá"), ("gif", "gì"),
            ("giaf", "già"), ("tieengs", "tiếng"), ("tieesng", "tiếng"), ("nhw", "như"),
            ("khuyeenr", "khuyển"), ("chuwa", "chưa"), ("muoons", "muốn"), ("ddi", "đi"),
            ("did", "đi"), ("gwir", "gửi"), ("cuwus", "cứu"), ("ngoaif", "ngoài"),
            ("xoays", "xoáy"), ("trawng", "trăng"), ("DDUWOWNGF", "ĐƯỜNG"), ("quoocs", "quốc"),
        ];
        for (keys, expected) in cases {
            assert_eq!(typed(keys), expected, "keys: {}", keys);
        }
    }

    #[test]
    fn undo() {
        assert_eq!(typed("ass"), "as");
        assert_eq!(typed("aaa"), "aa");
        assert_eq!(typed("oww"), "ow");
        assert_eq!(typed("asz"), "a");
        assert_eq!(typed("ddd"), "dd");
        assert_eq!(typed("ddasd"), "dád");
        assert_eq!(typed("owsw"), "ów");
        assert_eq!(typed("aasa"), "áa");
        assert_eq!(typed("ww"), "w");
        assert_eq!(typed("nhww"), "nhw");
        // uơ at the end of the word (thuở, huơ); ươ once a letter follows.
        assert_eq!(typed("uow"), "uơ");
        assert_eq!(typed("uown"), "ươn");
        assert_eq!(typed("thuowr"), "thuở");
        assert_eq!(typed("huow"), "huơ");
        assert_eq!(typed("thuoww"), "thuow");
        assert_eq!(typed("nguowif"), "người");
        assert_eq!(typed("thuowng"), "thương");
        assert_eq!(typed("dduwowngf"), "đường");
        assert_eq!(typed("nuowcs"), "nước");
        assert_eq!(typed("quow"), "quơ");
    }

    #[test]
    fn tone_moves() {
        assert_eq!(typed("gisa"), "giá");
        assert_eq!(typed("hoafn"), "hoàn");
        assert_eq!(typed("quw"), "quw");
        assert_eq!(typed("quowr"), "quở");
    }

    #[test]
    fn english_survives() {
        for word in ["class", "bank", "the", "http", "x", "fix", "Linux", "book", "good",
                     "catf", "Book", "books", "feed", "seed", "hello"] {
            assert_eq!(typed(word), word);
        }
    }

    // Typed key by key through `insert`, as the fields do.
    fn inserted(keys: &str) -> String {
        let mut text = String::new();
        let mut cursor = 0;
        for key in keys.chars() {
            insert(&mut text, &mut cursor, key, true);
        }
        text
    }

    // English words Telex gives back as typed, in the order they were typed: a tone key
    // that came before more letters stays where it was ("example", not "eamxple").
    #[test]
    fn given_back_in_typed_order() {
        for word in ["example", "example.com", "express", "Example", "lexicon", "isolate"] {
            assert_eq!(inserted(word), word);
        }
    }

    // A doubled tone key undoes the tone, as in every Telex: "pass" is "pas"
    // (the second s takes back the first), a third s types it.
    #[test]
    fn doubled_tone_keys() {
        assert_eq!(inserted("pass"), "pas");
        assert_eq!(inserted("passs"), "pass");
        assert_eq!(inserted("less"), "les");
        assert_eq!(inserted("lesss"), "less");
    }

    // After a backspace the keys are guessed (tone last), as before.
    #[test]
    fn edited_words_are_guessed() {
        let mut text = String::new();
        let mut cursor = 0;
        for key in "exam".chars() {
            insert(&mut text, &mut cursor, key, true);
        }
        assert_eq!(text, "eãm");
        text.pop();
        cursor = text.len();
        insert(&mut text, &mut cursor, 'p', true);
        assert_eq!(text, "eaxp");
    }

    #[test]
    fn telex_still_applies() {
        assert_eq!(inserted("too"), "tô");
        assert_eq!(inserted("tooo"), "too");
        assert_eq!(inserted("w"), "ư");
        assert_eq!(inserted("ass"), "as");
        assert_eq!(inserted("vieetj nam"), "việt nam");
    }

    #[test]
    fn punctuation_ends_words() {
        assert_eq!(typed("tooi, banj."), "tôi, bạn.");
        assert_eq!(word_start("ab cd", 5), 3);
        assert_eq!(word_start("ab ", 3), 3);
    }
}
