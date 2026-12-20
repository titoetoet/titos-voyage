//! "Explain": asks an AI what a selected word or passage means, in Vietnamese.
//!
//! The provider (Anthropic, OpenAI, Gemini, OpenRouter or another OpenAI-compatible server),
//! its API key and model are chosen in Settings → Reading → Explain and kept in `ai.toml` next to
//! Titos (`/var/local/titos/ai.toml` on the Kindle); see `ui::ai`.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;
use anyhow::{Error, format_err};
use lazy_static::lazy_static;
use ui::ai::Config;

/// Selections of at most this many words are explained like dictionary entries,
/// longer ones are translated.
const MAX_LOOKUP_WORDS: usize = 4;

const SYSTEM_PROMPT: &str = "You help a Vietnamese reader understand an English book on an e-reader. \
The reader selected some text and wants to know what it means. \
Always answer in Vietnamese. Write plain text only: no Markdown, no asterisks, no headings, no bullet symbols. \
Be brief, the answer is shown in a small popup on an e-ink screen.";

lazy_static! {
    // Answers already given during this run, by (selection, context).
    static ref CACHE: Mutex<HashMap<(String, String), String>> = Mutex::new(HashMap::new());
}

/// Number of words in `text`.
pub fn word_count(text: &str) -> usize {
    text.split_whitespace().count()
}

fn instruction(selection: &str) -> &'static str {
    if word_count(selection) <= MAX_LOOKUP_WORDS {
        "Explain the selected word or phrase as it is used in this context.\n\
         First line: the word or phrase, its IPA pronunciation between slashes (for a phrase too), \
         its part of speech in parentheses (in Vietnamese), then \" — \" and its Vietnamese meaning in this context, \
         e.g. \"ubiquitous /juːˈbɪkwɪtəs/ (tính từ) — có mặt khắp nơi\".\n\
         Then one to three short lines: what it means here, and say so if it is part of an idiom or a phrasal verb \
         (explain the whole expression) or if it has a different common meaning. At most 80 words in total."
    } else {
        "Translate the selected passage into natural Vietnamese.\n\
         Then, after an empty line, list at most three difficult words, idioms or grammar points from it, \
         one per line, as \"word: meaning\". Skip the list if nothing is difficult. At most 150 words in total."
    }
}

/// Asks the model to explain `selection`, which appears in `context` (the surrounding
/// sentence or sentences) of the book `title`. Blocking: call it from a thread.
pub fn explain(selection: &str, context: &str, title: &str) -> Result<String, Error> {
    let key = (selection.to_string(), context.to_string());
    if let Some(answer) = CACHE.lock().unwrap().get(&key) {
        return Ok(answer.clone());
    }

    // Read each time: Settings may have changed it since.
    let config = Config::load(Path::new("."));
    let provider = config.current();
    let resolved = config.resolved(provider.id).ok_or_else(|| format_err!("No AI provider."))?;

    let mut prompt = String::new();
    if !title.is_empty() {
        prompt += &format!("Book: {}\n", title);
    }
    prompt += &format!("Context: {}\nSelected: \"{}\"\n\n{}", context, selection, instruction(selection));

    let text = ui::ai::complete(&resolved, SYSTEM_PROMPT, &prompt, 4000).map_err(|e| format_err!("{}", e))?;
    let text = clean(&text);
    if text.is_empty() {
        return Err(format_err!("{} gave no answer.", provider.name));
    }

    CACHE.lock().unwrap().insert(key, text.clone());
    Ok(text)
}

/// The pronunciation and the meaning in an answer, for a flashcard. A word's answer starts
/// with "word /IPA/ (part of speech) — meaning": that line gives both (the part of speech
/// stays with the meaning). Otherwise (a translated passage) the meaning is the first paragraph.
pub fn split_answer(answer: &str) -> (Option<String>, String) {
    let first = answer.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    let ipa = ['/', '['].iter().find_map(|&open| {
        let close = if open == '[' { ']' } else { '/' };
        let start = first.find(open)?;
        let len = first[start + 1..].find(close)?;
        let inner = first[start + 1..start + 1 + len].trim();
        (!inner.is_empty()).then(|| (format!("{}{}{}", open, inner, close), start + 1 + len + 1))
    });
    let dash = [" — ", " – ", " - "].iter().find_map(|d| first.find(d).map(|i| (i, d.len())));
    match dash {
        Some((i, len)) => {
            let meaning = first[i + len..].trim();
            let pos = match ipa {
                Some((_, end)) if end <= i => first[end..i].trim(),
                _ => "",
            };
            let meaning = if pos.is_empty() { meaning.to_string() } else { format!("{} {}", pos, meaning) };
            (ipa.filter(|(_, end)| *end <= i).map(|(ipa, _)| ipa), meaning)
        },
        None => {
            let paragraph = answer.trim().split("\n\n").next().unwrap_or("").trim().to_string();
            (None, paragraph)
        },
    }
}

/// Removes the Markdown the model may still use.
fn clean(text: &str) -> String {
    text.lines()
        .map(|line| {
            let line = line.trim_end().replace("**", "").replace("__", "");
            let line = line.trim_start_matches('#').trim_start();
            match line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
                Some(rest) => format!("• {}", rest),
                None => line.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_markdown() {
        assert_eq!(clean("## **run** /rʌn/\n- one\n\nplain  "), "run /rʌn/\n• one\n\nplain");
    }

    #[test]
    fn splits_answers() {
        assert_eq!(split_answer("run /rʌn/ (động từ) — điều hành\nNghĩa là…"),
                   (Some("/rʌn/".to_string()), "(động từ) điều hành".to_string()));
        assert_eq!(split_answer("give up [ɡɪv ʌp] — từ bỏ"), (Some("[ɡɪv ʌp]".to_string()), "từ bỏ".to_string()));
        assert_eq!(split_answer("run — chạy"), (None, "chạy".to_string()));
        assert_eq!(split_answer("Cô ấy quyết định ra tranh cử.\n\nrun for office: tranh cử"),
                   (None, "Cô ấy quyết định ra tranh cử.".to_string()));
    }

    #[test]
    fn picks_instruction() {
        assert!(instruction("run for office").starts_with("Explain"));
        assert!(instruction("She decided to run for office next year.").starts_with("Translate"));
    }
}
