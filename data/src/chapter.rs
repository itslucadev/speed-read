//! One chapter ready to flash: each word's focal letter, its share of the time, its sentence.

use crate::dom::Dom;
use crate::figure::Figure;
use crate::position::{self, Word};

pub struct Chapter {
    pub dom: Dom,
    pub words: Vec<Word>,
    pub figures: Vec<Figure>,
    /// The first word of each sentence, ascending.
    pub sentences: Vec<usize>,
    /// Time per word relative to the chapter's mean, so 300 words a minute are 300.
    pub beats: Vec<f64>,
}

const TITLES: &[&str] = &[
    "Abs.", "Art.", "Kap.", "Abb.", "Bd.", "Mio.", "Mrd.", "Jh.", "evtl.", "ggf.", "inkl.", "sog.", "geb.", "gest.", "Str.", "No.", "Vol.", "vs.", "e.g.", "i.e.",
    "Mr.", "Mrs.", "Ms.", "Dr.", "St.", "Hr.", "Fr.", "Prof.", "Nr.", "bzw.", "ca.", "vgl.", "usw.", "etc.", "z.B.", "d.h.", "u.a.",
];

fn is_closing(c: char) -> bool {
    "”’\"»«“‘)]›‹*".contains(c)
}

fn ends_sentence(text: &str) -> bool {
    let core = text.trim_end_matches(is_closing);
    let bare = core.trim_start_matches(|c: char| !c.is_alphanumeric());
    let bare = bare.rsplit(' ').next().unwrap_or(bare);
    // "7. Mai", "z. B." and "J. R. Smith" go on; "1848." ends.
    let short = bare.strip_suffix('.').is_some_and(|n| {
        !n.is_empty() && ((n.len() <= 2 && n.chars().all(|c| c.is_ascii_digit())) || (n.chars().count() == 1 && n.chars().all(char::is_alphabetic)))
    });
    core.ends_with(['.', '!', '?', '…']) && !short && !TITLES.contains(&bare)
}

fn weight(word: &Word, last_of_paragraph: bool) -> f64 {
    let text = &format!("{}{}", word.text, word.trail);
    // Digits are read out one by one or as whole words.
    let digits = (text.chars().filter(char::is_ascii_digit).count() as f64 * 0.15).min(1.2);
    let aside = if word.trail.is_empty() { 0.0 } else { 0.1 };
    let letters = text.chars().filter(|c| c.is_alphanumeric()).count();
    let long = letters.saturating_sub(7) as f64 * 0.08;
    let pause = if ends_sentence(text) {
        1.2
    } else if text.trim_end_matches(is_closing).ends_with([',', ';', ':', '—', '–']) || word.closes {
        0.5
    } else {
        0.0
    };
    1.0 + long + digits + aside + pause + if last_of_paragraph { 0.8 } else { 0.0 }
}

/// Splits a word at the letter the eye rests on, a little left of the middle.
pub fn focus(text: &str) -> (String, String, String) {
    let chars: Vec<char> = text.chars().collect();
    let letters = chars.iter().filter(|c| c.is_alphanumeric()).count();
    let nth = match letters {
        0 | 1 => 0,
        2..=5 => 1,
        6..=9 => 2,
        10..=13 => 3,
        _ => 4,
    };
    // Counted in letters, so that a dot or space inside never becomes the focus.
    let at = chars.iter().enumerate().filter(|(_, c)| c.is_alphanumeric()).nth(nth).map_or(0, |(i, _)| i);
    (
        chars[..at].iter().collect(),
        chars.get(at).map(char::to_string).unwrap_or_default(),
        chars.get(at + 1..).unwrap_or_default().iter().collect(),
    )
}

impl Chapter {
    pub fn parse(source: &str) -> Chapter {
        let dom = Dom::parse(source);
        let (words, figures) = position::read(&dom);
        let mut sentences = Vec::new();
        let mut beats = Vec::with_capacity(words.len());
        let mut new = true;
        for (i, word) in words.iter().enumerate() {
            if new {
                sentences.push(i);
            }
            let last = words.get(i + 1).is_none_or(|next| next.paragraph != word.paragraph);
            beats.push(weight(word, last));
            new = last || ends_sentence(&format!("{}{}", word.text, word.trail));
        }
        let mean = beats.iter().sum::<f64>() / beats.len().max(1) as f64;
        beats.iter_mut().for_each(|b| *b /= mean);
        Chapter { dom, words, figures, sentences, beats }
    }

    /// The position in `sentences` of the sentence holding `word`.
    pub fn sentence(&self, word: usize) -> usize {
        self.sentences.partition_point(|&s| s <= word).saturating_sub(1)
    }

    pub fn text(&self, words: std::ops::Range<usize>) -> String {
        let mut out = String::new();
        for (n, word) in self.words[words].iter().enumerate() {
            if n > 0 && !word.joined {
                out.push(' ');
            }
            out.push_str(&word.written());
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focal_letter_ignores_punctuation() {
        let split = |t| {
            let (a, b, c) = focus(t);
            format!("{a}|{b}|{c}")
        };
        assert_eq!(split("I"), "|I|");
        assert_eq!(split("„Haus“"), "„H|a|us“");
        assert_eq!(split("Verwandlung"), "Ver|w|andlung");
        assert_eq!(split("—"), "|—|");
    }

    #[test]
    fn sentences_and_mean_time() {
        let chapter = Chapter::parse(
            "<html xmlns='http://www.w3.org/1999/xhtml'><body><h1>Eins</h1><p>Am 7. Mai kam Dr. Samsa. „Ja!“ sagte er, leise.</p></body></html>",
        );
        let starts: Vec<_> = chapter.sentences.iter().map(|&i| chapter.words[i].text.as_str()).collect();
        assert_eq!(starts, ["Eins", "Am", "„Ja!“", "sagte"]);
        assert_eq!(chapter.sentence(3), 1);
        let mean = chapter.beats.iter().sum::<f64>() / chapter.beats.len() as f64;
        assert!((mean - 1.0).abs() < 1e-9);
        assert_eq!(chapter.text(1..5), "Am 7. Mai kam");
    }
}
