//! What is flashed at once: small tokens that belong together stay together, long words come in syllables, and
//! brackets stand faintly around every word between them.

use crate::dom::{utf16, Dom, Kind};
use crate::position::{Point, Word};
use hypher::Lang;

/// Longer words are parted, so that none has to be drawn small.
const LONGEST: usize = 14;
const PART: usize = 11;
const SHORTEST_PART: usize = 4;
/// A part that ends where a word ends inside a German compound may be a little longer.
const LONGEST_STEM: usize = 16;
/// Endings after which a compound mostly goes on with its next word.
const STEMS: &[&str] = &[
    "ungs", "heits", "keits", "schafts", "ions", "täts", "fahrts", "lings", "tums", "ung", "heit", "keit", "schaft", "arbeits", "geschäfts", "lebens", "staats",
    "berufs", "wirtschafts",
];
/// Joined tokens are no longer than this.
const TOGETHER: usize = 14;
/// Web addresses and the like have no syllables.
const RUN: usize = 26;
const RUN_PART: usize = 16;
/// A bracket that closes later than this is taken for a slip.
const LONGEST_ASIDE: usize = 60;

const UNITS: &[&str] = &[
    "%", "‰", "€", "$", "£", "°", "°C", "°F", "km", "m", "cm", "mm", "kg", "g", "t", "l", "ml", "h", "Uhr", "Euro", "Mark", "Mio", "Mrd", "km/h", "kWh",
    "am", "pm", "BC", "AD",
];
const BEFORE_NUMBERS: &[&str] = &[
    "§", "§§", "Nr.", "No.", "S.", "p.", "pp.", "Abs.", "Art.", "Kap.", "Abb.", "Bd.", "Vol.", "Tab.", "Fig.", "ca.", "Ziff.", "€", "$", "£", "+", "-", "−",
];

pub fn language(dom: &Dom, words: &[Word]) -> Lang {
    let named = dom.lang.as_deref().and_then(|l| l.get(..2)).and_then(|l| {
        let l = l.to_ascii_lowercase();
        Lang::from_iso([l.as_bytes()[0], l.as_bytes()[1]])
    });
    let count = |list: &[&str]| words.iter().filter(|w| list.contains(&w.text.as_str())).count();
    named.unwrap_or_else(|| {
        if count(&["the", "and", "of", "to", "is"]) > count(&["der", "die", "das", "und", "ist"]) {
            Lang::English
        } else {
            Lang::German
        }
    })
}

/// Whether nothing but white space lies between two words of one text node.
fn close(dom: &Dom, a: &Word, b: &Word) -> bool {
    a.paragraph == b.paragraph
        && a.at.node == b.at.node
        && !b.joined
        && matches!(&dom.nodes[a.at.node].kind, Kind::Text(t) if utf16(t) >= b.at.offset + utf16(&b.text))
}

fn together(a: &str, b: &str) -> bool {
    let bare = |t: &str| t.trim_matches(|c: char| "()[]{}„“”\"»«‚‘’'.,;:!?".contains(c)).to_string();
    let last = a.rsplit(' ').next().unwrap_or(a);
    let number = |t: &str| t.starts_with(|c: char| c.is_ascii_digit()) && t.chars().all(|c| c.is_ascii_digit() || ".,:/–-".contains(c));
    let ends = |t: &str| t.ends_with(['.', ',', ';', ':', '!', '?', ')', ']']);
    let single = |t: &str| {
        let mut c = t.trim_start_matches(['(', '[']).chars();
        c.next().is_some_and(char::is_alphabetic) && c.next() == Some('.') && c.next().is_none()
    };
    let digits = |t: &str| t.chars().count() == 3 && t.chars().all(|c| c.is_ascii_digit());
    if a.chars().count() + 1 + b.chars().count() > TOGETHER {
        // A dash alone is a pause of the word before it, however long that is.
        return matches!(b, "–" | "—" | "-");
    }
    matches!(b, "–" | "—" | "-" | "…" | "...")
        || (number(&bare(last)) && !ends(last) && UNITS.contains(&bare(b).as_str()))
        || (BEFORE_NUMBERS.contains(&last.trim_start_matches(['(', '['])) && b.starts_with(|c: char| c.is_ascii_digit()))
        || (single(last) && single(b))
        // "12 000", but not "1914 000".
        || (last.trim_start_matches(['(', '[']).len() <= 3 && number(last.trim_start_matches(['(', '['])) && !ends(last) && digits(&bare(b)))
        || (a.contains(' ') && digits(last) && digits(&bare(b)))
}

/// The words as they are shown.
pub fn tokens(dom: &Dom, words: Vec<Word>) -> Vec<Word> {
    let lang = language(dom, &words);
    let mut out: Vec<Word> = Vec::with_capacity(words.len());
    // Where the word last added ends in the source.
    let mut previous: Option<Word> = None;
    for word in words {
        let joins = previous.as_ref().is_some_and(|p| close(dom, p, &word)) && out.last().is_some_and(|l| together(&l.text, &word.text));
        previous = Some(word.clone());
        match out.last_mut().filter(|_| joins) {
            Some(last) => {
                last.text.push(' ');
                last.text.push_str(&word.text);
            }
            None => out.push(word),
        }
    }
    let mut out: Vec<Word> = out.into_iter().flat_map(|word| parts(dom, lang, word)).collect();
    brackets(&mut out);
    out
}

/// Splits an overlong word that lies in one text node, so every part keeps an exact position.
fn parts(dom: &Dom, lang: Lang, word: Word) -> Vec<Word> {
    let letters = word.text.chars().filter(|c| c.is_alphanumeric()).count();
    let whole = matches!(&dom.nodes[word.at.node].kind, Kind::Text(t) if utf16(t) >= word.at.offset + utf16(&word.text));
    if letters <= LONGEST || !whole || word.text.contains(' ') {
        return vec![word];
    }
    let run = word.text.contains(['@', '_', '\\']) || word.text.contains("://") || word.text.contains("www.") || word.text.chars().any(|c| c.is_ascii_digit());
    let pieces: Vec<(String, bool)> = if run {
        let chars: Vec<char> = word.text.chars().collect();
        if chars.len() <= RUN {
            return vec![word];
        }
        chars.chunks(RUN_PART).map(|c| (c.iter().collect(), false)).collect()
    } else {
        syllables(&word.text, lang)
    };
    let mut offset = word.at.offset;
    pieces
        .into_iter()
        .enumerate()
        .map(|(i, (text, hyphen))| {
            let at = Point { offset, ..word.at };
            offset += utf16(&text);
            Word { text, at, joined: word.joined || i > 0, hyphen, ..word.clone() }
        })
        .collect()
}

/// A long word in parts of about equal length, each with whether it needs a hyphen.
fn syllables(text: &str, lang: Lang) -> Vec<(String, bool)> {
    // Byte offsets a part may end at, and whether the word has its own mark there.
    let mut breaks: Vec<(usize, bool)> = Vec::new();
    let mut start = 0;
    let ends = text.char_indices().filter(|(_, c)| !c.is_alphabetic() && *c != '\u{ad}').map(|(i, c)| (i, i + c.len_utf8()));
    for (end, next) in ends.chain([(text.len(), text.len())]) {
        let mut at = start;
        for syllable in hypher::hyphenate(&text[start..end], lang) {
            at += syllable.len();
            if at < end {
                breaks.push((at, false));
            }
        }
        if text[end..next].starts_with(['-', '/', '‐', '–', '—']) {
            breaks.push((next, true));
        }
        start = next;
    }
    let count = |from: usize, to: usize| text[from..to].chars().filter(|c| c.is_alphanumeric()).count();
    let mut out = Vec::new();
    let mut from = 0;
    loop {
        let left = count(from, text.len());
        if left <= LONGEST {
            break;
        }
        let goal = left / left.div_ceil(PART);
        let stem = |at: usize| STEMS.iter().any(|s| text[from..at].to_lowercase().ends_with(s));
        let fits = |&&(at, own): &&(usize, bool)| {
            at > from
                && count(at, text.len()) >= SHORTEST_PART
                && (SHORTEST_PART..=if own { LONGEST } else if stem(at) { LONGEST_STEM } else { PART + 1 }).contains(&count(from, at))
        };
        // Its own hyphen or the end of a stem is the better place, unless it is far off.
        let best = breaks.iter().filter(fits).min_by_key(|&&(at, own)| count(from, at).abs_diff(goal) * 2 + if own || stem(at) { 0 } else { 11 });
        let Some(&(at, own)) = best else { break };
        out.push((text[from..at].to_string(), !own));
        from = at;
    }
    out.push((text[from..].to_string(), false));
    out
}

fn partner(open: char) -> char {
    match open {
        '(' => ')',
        '[' => ']',
        _ => '}',
    }
}

/// Moves brackets around whole words out of them and marks every word between a pair.
fn brackets(words: &mut [Word]) {
    let mut at = 0;
    while at < words.len() {
        let Some(open) = words[at].text.chars().next().filter(|c| "([{".contains(*c)) else {
            at += 1;
            continue;
        };
        let shut = partner(open);
        // The bracket that closes this one, by depth.
        let mut depth = 0i32;
        let mut found = None;
        'search: for (n, word) in words[at..].iter().enumerate().take(LONGEST_ASIDE) {
            if word.paragraph != words[at].paragraph {
                break;
            }
            for (i, c) in word.text.char_indices() {
                depth += i32::from(c == open) - i32::from(c == shut);
                if depth == 0 {
                    found = Some((at + n, i));
                    break 'search;
                }
            }
        }
        // "(Haus)tür" keeps its brackets, as they are part of the word.
        let clean = |&(end, i): &(usize, usize)| {
            let after = &words[end].text[i + shut.len_utf8()..];
            !after.contains(char::is_alphanumeric) && words[at..=end].iter().any(|w| w.text.contains(char::is_alphanumeric))
        };
        let Some((end, i)) = found.filter(clean).filter(|&(end, i)| words[at].text.len() > 1 && if end > at { i > 0 } else { i > 1 }) else {
            at += 1;
            continue;
        };
        for word in &mut words[at..=end] {
            word.lead = open.into();
            word.trail = shut.into();
        }
        // What follows the bracket, such as a comma, stays behind it.
        words[end].trail = words[end].text.split_off(i);
        words[at].text.remove(0);
        (words[at].opens, words[end].closes) = (true, true);
        at = end + 1;
    }
}

#[cfg(test)]
mod tests {
    use crate::chapter::Chapter;

    fn shown(body: &str) -> Vec<String> {
        let c = Chapter::parse(&format!("<html xmlns='http://www.w3.org/1999/xhtml' lang='de'><body><p>{body}</p></body></html>"));
        c.words.iter().map(|w| format!("{}{}{}{}", w.lead, w.text, if w.hyphen { "-" } else { "" }, w.trail)).collect()
    }

    #[test]
    fn brackets_stand_around_every_word_between_them() {
        assert_eq!(shown("Er ging (wie immer), dann"), ["Er", "ging", "(wie)", "(immer),", "dann"]);
        assert_eq!(shown("siehe [12]. Autor(in) (Haus)tür"), ["siehe", "[12].", "Autor(in)", "(Haus)tür"]);
        assert_eq!(shown("(eins (zwei) drei) vier"), ["(eins)", "((zwei))", "(drei)", "vier"]);
        assert_eq!(shown("offen (nie zu"), ["offen", "(nie", "zu"]);
        assert_eq!(shown("a) erstens :) gut"), ["a)", "erstens", ":)", "gut"]);
    }

    #[test]
    fn long_words_come_in_syllables() {
        assert_eq!(shown("Verantwortungsbewusstsein").concat().replace('-', ""), "Verantwortungsbewusstsein");
        for word in ["Verantwortungsbewusstsein", "Donaudampfschifffahrtsgesellschaft", "Geschwindigkeitsbegrenzung", "Lebensversicherungsgesellschaft"] {
            let parts = shown(word);
            println!("{parts:?}");
            assert!(parts.len() > 1 && parts.iter().all(|p| (4..=17).contains(&p.chars().count())), "{parts:?}");
        }
        assert_eq!(shown("Baden-Württemberg-Ticket"), ["Baden-", "Württemberg-", "Ticket"]);
        assert_eq!(shown("Verwandlung Aufmerksamkeit"), ["Verwandlung", "Aufmerksamkeit"]);
    }

    #[test]
    fn numbers_keep_their_company() {
        assert_eq!(shown("etwa 10 % von 12 000 000 Mark, 1914–1918"), ["etwa", "10 %", "von", "12 000 000", "Mark,", "1914–1918"]);
        assert_eq!(shown("nach § 12 Abs. 3 um 8 Uhr, 3,5 km weit"), ["nach", "§ 12", "Abs. 3", "um", "8 Uhr,", "3,5 km", "weit"]);
        assert_eq!(shown("z. B. im Jahr 1848. Danach – ja"), ["z. B.", "im", "Jahr", "1848.", "Danach –", "ja"]);
        assert_eq!(shown("Kapitel 4, 5 Männer 1914 200"), ["Kapitel", "4,", "5", "Männer", "1914", "200"]);
    }

    #[test]
    fn sentences_go_on_after_abbreviations() {
        let c = Chapter::parse("<html xmlns='http://www.w3.org/1999/xhtml'><body><p>Tiere, z. B. Hunde, am 7. Mai 1848. Danach (kurz.) Ende.</p></body></html>");
        let starts: Vec<_> = c.sentences.iter().map(|&i| c.words[i].text.as_str()).collect();
        assert_eq!(starts, ["Tiere,", "Danach", "Ende."]);
    }
}
