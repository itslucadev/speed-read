//! Words of a chapter and the EPUB CFI BookOrbit stores for each, compatible with foliate-js in its reader.

use crate::dom::{utf16, Dom, Kind};
use crate::figure::{self, Content, Figure};
use crate::token;

pub const BLOCKS: &[&str] = &[
    "address", "article", "aside", "blockquote", "body", "br", "dd", "div", "dl", "dt", "figcaption", "figure", "footer",
    "h1", "h2", "h3", "h4", "h5", "h6", "header", "hr", "li", "main", "nav", "ol", "p", "pre", "section", "table", "td",
    "th", "tr", "ul",
];
pub const HIDDEN: &[&str] = &["script", "style", "head", "svg", "math", "rt", "rp"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Point {
    pub node: usize,
    /// UTF-16 units into the text node, as the DOM counts.
    pub offset: usize,
}

#[derive(Clone, Debug)]
pub struct Word {
    pub text: String,
    pub at: Point,
    pub paragraph: usize,
    /// No space before it: the rest of a word shown in parts.
    pub joined: bool,
    /// It goes on in the next part, at a place where only a line break would put a hyphen.
    pub hyphen: bool,
    /// Brackets around it, or around the words it stands among, which are not in `text`.
    pub lead: String,
    pub trail: String,
    /// The first and the last word between its brackets.
    pub opens: bool,
    pub closes: bool,
}

impl Word {
    /// As it stands in the book.
    pub fn written(&self) -> String {
        let part = |on: bool, bracket: &str| if on { bracket.to_string() } else { String::new() };
        part(self.opens, &self.lead) + &self.text + &part(self.closes, &self.trail)
    }
}

/// JavaScript's `\s`.
fn is_space(c: char) -> bool {
    c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace())
}

/// Whether a word ending in a dash is over before this character.
fn parts(text: &str, next: char) -> bool {
    text.strip_suffix(['—', '–']).is_some_and(|t| !(next.is_ascii_digit() && t.ends_with(|c: char| c.is_ascii_digit())))
}

struct Reader<'a> {
    dom: &'a Dom,
    words: Vec<Word>,
    figures: Vec<Figure>,
    /// The caption of the `figure` being visited.
    caption: Option<String>,
    open: bool,
    joined: bool,
    paragraph: usize,
}

impl Reader<'_> {
    fn block(&mut self) {
        self.open = false;
        self.joined = false;
        if self.words.last().is_some_and(|w| w.paragraph == self.paragraph) {
            self.paragraph += 1;
        }
    }

    fn text(&mut self, node: usize, text: &str) {
        let mut offset = 0;
        for c in text.chars() {
            if is_space(c) {
                self.open = false;
                self.joined = false;
            } else {
                // "daughters—though" is two words to a reader.
                // "1914–1918" is one number.
                if self.open && c.is_alphanumeric() && self.words.last().is_some_and(|w| parts(&w.text, c)) {
                    self.open = false;
                    self.joined = true;
                }
                if self.open {
                    self.words.last_mut().expect("an open word").text.push(c);
                } else {
                    self.words.push(Word {
                        text: c.into(),
                        at: Point { node, offset },
                        paragraph: self.paragraph,
                        joined: self.joined,
                        hyphen: false,
                        lead: String::new(),
                        trail: String::new(),
                        opens: false,
                        closes: false,
                    });
                    self.open = true;
                }
            }
            offset += c.len_utf16();
        }
    }

    fn figure(&mut self, node: usize, content: Content, caption: String) {
        self.figures.push(Figure { node, at: 0, content, caption });
    }

    fn picture(&mut self, at: usize) {
        if let Some(image) = self.dom.image(at) {
            let (src, alt) = (image.src.clone(), image.alt.clone());
            self.figure(at, Content::Picture { src, alt, inline: figure::inline(self.dom, at) }, String::new());
        }
    }

    fn visit(&mut self, at: usize) {
        let dom = self.dom;
        match &dom.nodes[at].kind {
            Kind::Text(text) => self.text(at, text),
            Kind::Element { tag, .. } => {
                if tag == "svg" {
                    // A cover or plate is often a picture inside a drawing.
                    (at..dom.nodes[at].end).for_each(|n| self.picture(n));
                }
                if HIDDEN.contains(&tag.as_str()) || (tag == "figcaption" && self.caption.is_some()) {
                    return;
                }
                self.picture(at);
                if tag == "table" {
                    if let Some(lines) = figure::table(dom, at) {
                        let title = dom.nodes[at].children.iter().find(|&&c| dom.tag(c) == Some("caption"));
                        self.block();
                        self.figure(at, Content::Table(lines), title.map(|&c| figure::text(dom, c)).unwrap_or_default());
                        return;
                    }
                }
                let first = self.figures.len();
                let outer = (tag == "figure" && self.caption.is_none() && figure::shows(dom, at)).then(|| figure::caption(dom, at));
                let captioned = outer.is_some();
                if captioned {
                    self.caption = outer;
                }
                let block = BLOCKS.contains(&tag.as_str());
                if block {
                    self.block();
                }
                for &child in &dom.nodes[at].children {
                    self.visit(child);
                }
                if captioned {
                    let caption = self.caption.take().unwrap_or_default();
                    if let Some(last) = self.figures[first..].last_mut().filter(|_| !caption.is_empty()) {
                        last.caption = caption;
                    }
                }
                if block {
                    self.block();
                }
            }
        }
    }
}

#[cfg(test)]
pub fn words(dom: &Dom) -> Vec<Word> {
    read(dom).0
}

/// A chapter's words, and the pictures and tables between them.
pub fn read(dom: &Dom) -> (Vec<Word>, Vec<Figure>) {
    let Some(body) = (0..dom.nodes.len()).find(|&at| dom.tag(at) == Some("body")) else {
        return Default::default();
    };
    let mut reader = Reader { dom, words: Vec::new(), figures: Vec::new(), caption: None, open: false, joined: false, paragraph: 0 };
    reader.visit(body);
    let words = token::tokens(dom, reader.words);
    figure::place(&mut reader.figures, &words);
    (words, reader.figures)
}

fn escape(id: &str) -> String {
    let mut out = String::new();
    for c in id.chars() {
        if "^[](),;=".contains(c) {
            out.push('^');
        }
        out.push(c);
    }
    out
}

/// Elements have even steps, the text before, between and after them odd ones.
fn step(dom: &Dom, parent: usize, child: usize) -> (usize, usize) {
    let (mut elements, mut before) = (0, 0);
    for &sibling in &dom.nodes[parent].children {
        let text = match &dom.nodes[sibling].kind {
            Kind::Text(text) => Some(text),
            Kind::Element { .. } => None,
        };
        if sibling == child {
            return if text.is_some() { (elements * 2 + 1, before) } else { (elements * 2 + 2, 0) };
        }
        match text {
            Some(text) => before += utf16(text),
            None => (elements, before) = (elements + 1, 0),
        }
    }
    unreachable!("a node is one of its parent's children")
}

pub fn cfi(dom: &Dom, section: usize, point: Point) -> String {
    let mut steps = Vec::new();
    let mut at = point.node;
    while let Some(parent) = dom.nodes[at].parent {
        let (index, before) = step(dom, parent, at);
        steps.push(match (&dom.nodes[at].kind, dom.id(at)) {
            (Kind::Text(_), _) => format!("/{index}:{}", before + point.offset),
            (_, Some(id)) => format!("/{index}[{}]", escape(id)),
            _ => format!("/{index}"),
        });
        at = parent;
    }
    steps.reverse();
    format!("epubcfi(/6/{}!{})", (section + 1) * 2, steps.concat())
}

#[derive(Debug, Default, Clone, PartialEq)]
struct Step {
    index: usize,
    id: Option<String>,
    offset: usize,
}

/// The start of a CFI as one list of steps per document.
fn steps(cfi: &str) -> Option<Vec<Vec<Step>>> {
    let inner = cfi.trim().strip_prefix("epubcfi(")?.strip_suffix(')')?;
    let (mut documents, mut chars, mut commas) = (vec![Vec::<Step>::new()], inner.chars().peekable(), 0);
    // Brackets right after a step hold its id, after an offset quoted text.
    let mut named = false;
    let number = |chars: &mut std::iter::Peekable<std::str::Chars>| {
        let mut n = 0usize;
        while let Some(d) = chars.peek().and_then(|c| c.to_digit(10)) {
            n = n.saturating_mul(10).saturating_add(d as usize);
            chars.next();
        }
        n
    };
    while let Some(c) = chars.next() {
        match c {
            '/' => {
                let index = number(&mut chars);
                documents.last_mut()?.push(Step { index, ..Default::default() });
                named = true;
            }
            ':' => {
                let offset = number(&mut chars);
                documents.last_mut()?.last_mut()?.offset = offset;
                named = false;
            }
            '!' => documents.push(Vec::new()),
            '[' => {
                let (mut text, mut parameter) = (String::new(), false);
                loop {
                    match chars.next()? {
                        '^' => text.push(chars.next()?),
                        ']' => break,
                        ';' | ',' => parameter = true,
                        c if !parameter => text.push(c),
                        _ => {}
                    }
                }
                if named && !text.is_empty() {
                    documents.last_mut()?.last_mut()?.id = Some(text);
                }
            }
            // A range is "parent,start,end".
            ',' => {
                commas += 1;
                if commas == 2 {
                    break;
                }
            }
            _ => {}
        }
    }
    Some(documents)
}

pub fn section(cfi: &str) -> Option<usize> {
    (steps(cfi)?.first()?.last()?.index / 2).checked_sub(1)
}

fn resolve(dom: &Dom, path: &[Step]) -> Point {
    let start = |node| Point { node, offset: 0 };
    if let Some(at) = path.last().and_then(|s| s.id.as_deref()).and_then(|id| dom.by_id(id)) {
        return start(at);
    }
    let mut at = 0;
    for step in path {
        let children = &dom.nodes[at].children;
        if step.index % 2 == 0 {
            if step.index == 0 {
                return start(at);
            }
            match children.iter().filter(|&&c| dom.tag(c).is_some()).nth(step.index / 2 - 1) {
                Some(&child) => at = child,
                None => return start(dom.nodes[at].end),
            }
        } else {
            let (mut elements, mut left, mut last) = (0, step.offset, None);
            for &child in children {
                match &dom.nodes[child].kind {
                    Kind::Element { .. } => {
                        elements += 1;
                        if elements * 2 > step.index {
                            return last.unwrap_or(start(child));
                        }
                    }
                    Kind::Text(text) if elements * 2 + 1 == step.index => {
                        let length = utf16(text);
                        if left <= length {
                            return Point { node: child, offset: left };
                        }
                        left -= length;
                        last = Some(Point { node: child, offset: length });
                    }
                    Kind::Text(_) => {}
                }
            }
            return last.unwrap_or(start(dom.nodes[at].end));
        }
    }
    start(at)
}

/// The word a point lies in, else the next one.
fn word_at(words: &[Word], point: Point) -> usize {
    let after = words.partition_point(|w| w.at <= point);
    let inside = after.checked_sub(1).filter(|&i| {
        words[i].at.node == point.node && point.offset < words[i].at.offset + utf16(&words[i].text)
    });
    inside.unwrap_or(after.min(words.len().saturating_sub(1)))
}

pub fn index(dom: &Dom, words: &[Word], cfi: &str) -> Option<usize> {
    let path = steps(cfi)?.into_iter().nth(1)?;
    Some(word_at(words, resolve(dom, &path)))
}

/// The first word at or after the element a link's `#fragment` names.
pub fn anchor(dom: &Dom, words: &[Word], id: &str) -> Option<usize> {
    Some(word_at(words, Point { node: dom.by_id(id)?, offset: 0 }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = r#"<?xml version="1.0"?><!DOCTYPE html PUBLIC "-//W3C//DTD XHTML 1.1//EN" "http://www.w3.org/TR/xhtml11/DTD/xhtml11.dtd">
<html xmlns="http://www.w3.org/1999/xhtml"><head><title>No</title></head><body id="b[1]">
<h1 id="t">Kapitel&nbsp;1</h1><p><span>A</span>ls Gregor<!-- x --> Samsa &amp; 𝒜lles—doch <em>eines</em> Morgens</p></body></html>"#;

    fn text(words: &[Word]) -> Vec<&str> {
        words.iter().map(|w| w.text.as_str()).collect()
    }

    #[test]
    fn words_span_elements_and_entities_and_split_at_dashes() {
        let dom = Dom::parse(PAGE);
        let words = words(&dom);
        assert_eq!(text(&words), ["Kapitel", "1", "Als", "Gregor", "Samsa", "&", "𝒜lles—", "doch", "eines", "Morgens"]);
        assert!(words[7].joined && !words[8].joined);
        assert_ne!(words[1].paragraph, words[2].paragraph);
    }

    #[test]
    fn every_word_survives_the_round_trip() {
        let dom = Dom::parse(PAGE);
        let words = words(&dom);
        for (i, word) in words.iter().enumerate() {
            let cfi = cfi(&dom, 3, word.at);
            assert_eq!(section(&cfi), Some(3));
            assert_eq!(index(&dom, &words, &cfi), Some(i), "{} {cfi}", word.text);
        }
        assert_eq!(cfi(&dom, 0, words[7].at), "epubcfi(/6/2!/4[b^[1^]]/4/3:25)");
    }

    #[test]
    fn ranges_ids_and_missing_nodes_resolve() {
        let dom = Dom::parse(PAGE);
        let words = words(&dom);
        let at = |cfi| index(&dom, &words, cfi).map(|i| words[i].text.as_str());
        assert_eq!(at("epubcfi(/6/2!/4/4,/3:4,/5:3)"), Some("Gregor"));
        assert_eq!(at("epubcfi(/6/2!/4/99[t])"), Some("Kapitel"));
        assert_eq!(at("epubcfi(/6/2!/4/98)"), Some("Morgens"));
        assert_eq!(at("nonsense"), None);
        assert_eq!(anchor(&dom, &words, "t"), Some(0));
    }

    #[test]
    fn broken_xhtml_is_read_as_html() {
        let dom = Dom::parse("<html xmlns='http://www.w3.org/1999/xhtml'><body><p>Eins&nbsp;zwei<br>drei</p></body></html>");
        assert_eq!(text(&words(&dom)), ["Eins", "zwei", "drei"]);
    }

    #[test]
    fn overlong_words_come_in_exact_pieces() {
        let dom = Dom::parse("<html xmlns='http://www.w3.org/1999/xhtml'><body>x https://example.org/a/very/long/address y</body></html>");
        let words = words(&dom);
        assert_eq!(text(&words), ["x", "https://example.", "org/a/very/long/", "address", "y"]);
        assert_eq!(index(&dom, &words, &cfi(&dom, 0, words[3].at)), Some(3));
    }

    /// Against foliate-js in WebKit: `SPEED_READ_REF` names a folder of chapters, each beside its `[word, cfi]` list.
    #[test]
    fn matches_the_browser() {
        let Some(folder) = std::env::var_os("SPEED_READ_REF") else { return };
        let mut compared = 0;
        for file in std::fs::read_dir(folder).unwrap().map(|f| f.unwrap().path()) {
            if file.extension().is_none_or(|e| e != "xhtml") {
                continue;
            }
            let name = file.file_stem().unwrap().to_str().unwrap();
            let section: usize = name.rsplit('-').next().unwrap().parse().unwrap();
            let expected: Vec<(String, String)> =
                serde_json::from_slice(&std::fs::read(file.with_extension("json")).unwrap()).unwrap();
            let dom = Dom::parse(&std::fs::read_to_string(&file).unwrap());
            let words = words(&dom);
            // The browser code neither splits words nor joins tokens nor leaves captions out: ours are some of its words,
            // in its order and at its places.
            let mut theirs = expected.iter();
            for ours in words.iter().filter(|w| !w.joined) {
                let place = cfi(&dom, section, ours.at);
                let (text, _) = theirs.find(|(_, c)| *c == place).unwrap_or_else(|| panic!("{name}: {} {place}", ours.text));
                assert!(text.contains(ours.text.split(' ').next().unwrap()), "{name}: {} {text}", ours.text);
                compared += 1;
            }
            for (i, word) in words.iter().enumerate().step_by(7) {
                assert_eq!(index(&dom, &words, &cfi(&dom, section, word.at)), Some(i), "{name}: {}", word.text);
            }
            println!("{name}: {} of {} words", words.iter().filter(|w| !w.joined).count(), expected.len());
        }
        println!("{compared} words match");
    }
}
