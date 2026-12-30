//! The pictures and tables of a chapter: where each one stands among its words, and which ones are worth stopping for.

use crate::dom::{Dom, Kind};
use crate::position::{Word, BLOCKS, HIDDEN};

/// A picture smaller than this on its short side is an ornament.
const SMALLEST: u32 = 150;
/// One inside a line of text is an initial or a sign unless it is clearly bigger.
const SMALLEST_INLINE: u32 = 250;
/// A table with a longer cell holds running text, laid out by a table.
const LONGEST_CELL: usize = 40;
const LONGEST_TABLE: usize = 400;

#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    Picture { src: String, alt: String, inline: bool },
    Table(Vec<Line>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub head: bool,
    pub cells: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Figure {
    pub node: usize,
    /// The word it stands before; the number of words when it closes the chapter.
    pub at: usize,
    pub content: Content,
    pub caption: String,
}

/// The text below a node, its white space folded.
pub fn text(dom: &Dom, at: usize) -> String {
    let mut out = String::new();
    for node in &dom.nodes[at..dom.nodes[at].end] {
        match &node.kind {
            Kind::Text(text) => out.push_str(text),
            Kind::Element { tag, .. } if BLOCKS.contains(&tag.as_str()) => out.push(' '),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn below<'a>(dom: &'a Dom, at: usize, tags: &'a [&str]) -> impl Iterator<Item = usize> + 'a {
    (at + 1..dom.nodes[at].end).filter(move |&n| dom.tag(n).is_some_and(|t| tags.contains(&t)))
}

/// The rows of a table of short entries; `None` for one that only lays out text.
pub fn table(dom: &Dom, at: usize) -> Option<Vec<Line>> {
    if below(dom, at, &["table", "img", "image"]).next().is_some() {
        return None;
    }
    let lines: Vec<Line> = below(dom, at, &["tr"])
        .map(|row| {
            let cells: Vec<usize> = dom.nodes[row].children.iter().copied().filter(|&c| matches!(dom.tag(c), Some("td" | "th"))).collect();
            Line {
                head: !cells.is_empty() && cells.iter().all(|&c| dom.tag(c) == Some("th")),
                cells: cells.into_iter().map(|c| text(dom, c)).collect(),
            }
        })
        .filter(|line| line.cells.iter().any(|c| !c.is_empty()))
        .collect();
    let count = |cell: &String| cell.split(' ').count();
    let columns = lines.iter().map(|l| l.cells.len()).max().unwrap_or(0);
    let cells = || lines.iter().flat_map(|l| &l.cells);
    (lines.len() >= 2 && columns >= 2 && cells().all(|c| count(c) <= LONGEST_CELL) && cells().map(count).sum::<usize>() <= LONGEST_TABLE)
        .then_some(lines)
}

/// Whether this `figure` shows something its caption belongs to.
pub fn shows(dom: &Dom, at: usize) -> bool {
    below(dom, at, &["img", "image"]).next().is_some() || below(dom, at, &["table"]).any(|t| table(dom, t).is_some())
}

/// The text of the figure's caption, which is shown with it instead of word by word.
pub fn caption(dom: &Dom, at: usize) -> String {
    below(dom, at, &["figcaption"]).map(|c| text(dom, c)).collect::<Vec<_>>().join(" ")
}

/// Whether the picture stands in a line of text.
pub fn inline(dom: &Dom, at: usize) -> bool {
    fn letters(dom: &Dom, at: usize) -> bool {
        dom.nodes[at].children.iter().any(|&child| match &dom.nodes[child].kind {
            Kind::Text(text) => text.chars().any(char::is_alphanumeric),
            Kind::Element { tag, .. } if HIDDEN.contains(&tag.as_str()) => false,
            Kind::Element { tag, .. } => (!BLOCKS.contains(&tag.as_str()) || tag == "br") && letters(dom, child),
        })
    }
    let mut block = at;
    while let Some(parent) = dom.nodes[block].parent {
        block = parent;
        if dom.tag(block).is_some_and(|t| BLOCKS.contains(&t)) {
            break;
        }
    }
    letters(dom, block)
}

/// Fills in the word each figure stands before.
pub fn place(figures: &mut [Figure], words: &[Word]) {
    for figure in figures {
        figure.at = words.partition_point(|w| w.at.node < figure.node);
    }
}

/// Whether a picture is worth stopping for; `size` is unknown for one that could not be fetched.
pub fn worth(alt: &str, inline: bool, caption: &str, size: Option<(u32, u32)>) -> bool {
    if !caption.is_empty() {
        return true;
    }
    // An initial drawn as a picture names its letter.
    if (1..=2).contains(&alt.trim().chars().count()) {
        return false;
    }
    match size {
        Some((width, height)) => width.min(height) >= if inline { SMALLEST_INLINE } else { SMALLEST },
        None => !inline,
    }
}

/// A picture's address as the book lists it, seen from the chapter at `base`; `None` for one outside the book.
pub fn resolve(base: &str, src: &str) -> Option<String> {
    let src = src.trim().split(['#', '?']).next().unwrap_or_default();
    if src.is_empty() || src.starts_with("//") || src.split('/').next().is_some_and(|first| first.contains(':')) {
        return None;
    }
    let mut parts: Vec<String> = if src.starts_with('/') {
        Vec::new()
    } else {
        base.rsplit_once('/').map(|(folder, _)| folder.split('/').map(Into::into).collect()).unwrap_or_default()
    };
    for part in decode(src).split('/') {
        match part {
            "" | "." => {}
            ".." => drop(parts.pop()),
            part => parts.push(part.into()),
        }
    }
    Some(parts.join("/"))
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let code = (bytes[at] == b'%').then(|| text.get(at + 1..at + 3)).flatten().and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(code.unwrap_or(bytes[at]));
        at += if code.is_some() { 3 } else { 1 };
    }
    String::from_utf8(out).unwrap_or_else(|_| text.into())
}

/// Width and height from the head of a PNG, JPEG, GIF, WebP or SVG file.
pub fn size(bytes: &[u8]) -> Option<(u32, u32)> {
    let le = |at: usize, n: usize| bytes.get(at..at + n).map(|b| b.iter().rev().fold(0u32, |v, &b| v << 8 | u32::from(b)));
    let be = |at: usize, n: usize| bytes.get(at..at + n).map(|b| b.iter().fold(0u32, |v, &b| v << 8 | u32::from(b)));
    let found = if bytes.starts_with(b"\x89PNG") {
        (be(16, 4)?, be(20, 4)?)
    } else if bytes.starts_with(b"GIF8") {
        (le(6, 2)?, le(8, 2)?)
    } else if bytes.starts_with(b"\xff\xd8") {
        let mut at = 2;
        loop {
            while *bytes.get(at + 1)? == 0xff {
                at += 1;
            }
            match (bytes[at], bytes[at + 1]) {
                (0xff, 0xc4 | 0xc8 | 0xcc) => {}
                (0xff, 0xc0..=0xcf) => break (be(at + 7, 2)?, be(at + 5, 2)?),
                (0xff, _) => {}
                _ => return None,
            }
            at += 2 + be(at + 2, 2)? as usize;
        }
    } else if bytes.starts_with(b"RIFF") && bytes.get(8..12)? == b"WEBP" {
        match bytes.get(12..16)? {
            b"VP8X" => (le(24, 3)? + 1, le(27, 3)? + 1),
            b"VP8L" => {
                let bits = le(21, 4)?;
                ((bits & 0x3fff) + 1, (bits >> 14 & 0x3fff) + 1)
            }
            _ => (le(26, 2)? & 0x3fff, le(28, 2)? & 0x3fff),
        }
    } else {
        let head = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]).into_owned();
        let tag = &head[head.find("<svg")?..];
        let tag = &tag[..tag.find('>')?];
        let value = |name: &str| {
            let rest = tag.split_once(&format!(" {name}="))?.1;
            rest.get(1..)?.split(['"', '\'']).next().map(str::to_string)
        };
        let number = |name| value(name)?.trim_end_matches("px").trim().parse::<f64>().ok();
        let sides = match (number("width"), number("height")) {
            (Some(width), Some(height)) => (width, height),
            _ => {
                let view = value("viewBox")?;
                let mut n = view.split([' ', ',']).filter_map(|n| n.parse::<f64>().ok()).skip(2);
                (n.next()?, n.next()?)
            }
        };
        (sides.0 as u32, sides.1 as u32)
    };
    (found.0 > 0 && found.1 > 0).then_some(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chapter::Chapter;

    fn chapter(body: &str) -> Chapter {
        Chapter::parse(&format!(
            "<html xmlns='http://www.w3.org/1999/xhtml' xmlns:xlink='http://www.w3.org/1999/xlink'><body>{body}</body></html>"
        ))
    }

    fn all(chapter: &Chapter) -> String {
        chapter.text(0..chapter.words.len())
    }

    #[test]
    fn pictures_stand_before_the_word_after_them() {
        let c = chapter(
            "<p>Eins zwei.</p><figure><img src='a.jpg' alt='Ein Haus'/><figcaption>Das <i>Haus</i>\n am See</figcaption></figure>\
             <p>Drei <img src='b.png'/> vier</p><svg><image xlink:href='c.jpg'/><text>Nein</text></svg>",
        );
        assert_eq!(all(&c), "Eins zwei. Drei vier");
        let seen: Vec<_> = c.figures.iter().map(|f| (f.at, f.caption.as_str(), f.content.clone())).collect();
        let picture = |src: &str, alt: &str, inline| Content::Picture { src: src.into(), alt: alt.into(), inline };
        assert_eq!(
            seen,
            [
                (2, "Das Haus am See", picture("a.jpg", "Ein Haus", false)),
                (3, "", picture("b.png", "", true)),
                (4, "", picture("c.jpg", "", false)),
            ]
        );
    }

    #[test]
    fn broken_xhtml_has_its_pictures_too() {
        let c = Chapter::parse("<html><body><p>Eins<br><svg><image xlink:href='c.jpg'></image></svg><img src='d.jpg'><p>zwei</body></html>");
        assert_eq!(c.figures.len(), 2);
    }

    #[test]
    fn a_table_of_entries_is_shown_and_one_of_text_is_read() {
        let c = chapter("<p>Vor</p><table><caption>Preise</caption><tr><th>Ware</th><th>Preis</th></tr><tr><td>Brot</td><td>2 <b>Mark</b></td></tr></table><p>nach</p>");
        assert_eq!(all(&c), "Vor nach");
        assert_eq!((c.figures[0].at, c.figures[0].caption.as_str()), (1, "Preise"));
        let Content::Table(lines) = &c.figures[0].content else { panic!("a table") };
        assert!(lines[0].head && !lines[1].head);
        assert_eq!(lines[1].cells, ["Brot", "2 Mark"]);
        let long = "wort ".repeat(60);
        let c = chapter(&format!("<table><tr><td>1</td><td>{long}</td></tr><tr><td>2</td><td>b</td></tr></table>"));
        assert_eq!((c.words.len(), c.figures.len()), (63, 0));
        let c = chapter("<table><tr><td>Nur</td></tr><tr><td>Zeilen</td></tr></table>");
        assert_eq!(all(&c), "Nur Zeilen");
    }

    #[test]
    fn ornaments_and_initials_are_passed_over() {
        assert!(worth("", false, "", Some((800, 600))));
        assert!(!worth("", false, "", Some((800, 60))));
        assert!(!worth("", true, "", Some((200, 200))));
        assert!(!worth("I", false, "", Some((800, 800))));
        assert!(worth("", false, "Vignette", Some((90, 60))));
        assert!(worth("Karte", false, "", None));
    }

    #[test]
    fn addresses_are_the_books_own() {
        assert_eq!(resolve("OEBPS/text/a.xhtml", "../img/x%20y.jpg#z").as_deref(), Some("OEBPS/img/x y.jpg"));
        assert_eq!(resolve("a.xhtml", "./x.jpg").as_deref(), Some("x.jpg"));
        assert_eq!(resolve("a.xhtml", "https://example.org/x.jpg"), None);
        assert_eq!(resolve("a.xhtml", "data:image/png;base64,AAAA"), None);
    }

    #[test]
    fn sizes_of_every_format() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend([0, 0, 3, 0x20, 0, 0, 2, 0x58]);
        assert_eq!(size(&png), Some((800, 600)));
        assert_eq!(size(b"GIF89a\x20\x03\x58\x02"), Some((800, 600)));
        let jpeg = [&[0xff, 0xd8, 0xff, 0xe0, 0, 4, 1, 2, 0xff, 0xc4, 0, 3, 9, 0xff, 0xc2, 0, 17, 8][..], &[2, 0x58, 3, 0x20]].concat();
        assert_eq!(size(&jpeg), Some((800, 600)));
        assert_eq!(size(&jpeg[..14]), None);
        let webp = [&b"RIFF\0\0\0\0WEBPVP8X\x0a\0\0\0\0\0\0\0"[..], &[0x1f, 3, 0, 0x57, 2, 0]].concat();
        assert_eq!(size(&webp), Some((800, 600)));
        assert_eq!(size(b"<?xml version='1.0'?><svg xmlns='x' viewBox='0 0 800 600'><path/></svg>"), Some((800, 600)));
        assert_eq!(size(b"<svg width=\"30px\" height='20'>"), Some((30, 20)));
        assert_eq!(size(b"nothing"), None);
    }
}
