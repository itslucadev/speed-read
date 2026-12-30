//! What BookOrbit sends and what the app keeps on the phone.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BookPage {
    pub items: Vec<ServerBook>,
    pub total: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerBook {
    id: u64,
    #[serde(default)]
    library_id: u64,
    title: Option<String>,
    #[serde(default)]
    authors: Vec<String>,
    #[serde(default)]
    files: Vec<ServerFile>,
    reading_progress: Option<f64>,
    read_status: Option<ReadStatus>,
    #[serde(default)]
    has_cover: bool,
    cover_version: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ServerFile {
    id: u64,
    format: Option<String>,
    role: Option<String>,
    #[serde(default)]
    size_bytes: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReadStatus {
    status: Option<String>,
    source: Option<String>,
    updated_at: Option<String>,
}

/// One of BookOrbit's libraries.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Library {
    pub id: u64,
    pub name: String,
}

/// The libraries that hold a book for this app, in the server's order.
pub fn stocked<'a>(libraries: &'a [Library], books: &[Book]) -> Vec<&'a Library> {
    libraries.iter().filter(|l| books.iter().any(|b| b.library == l.id)).collect()
}

/// The library to show: the wanted one, else the first; `None`, for every book, when none is known.
pub fn chosen(libraries: &[Library], books: &[Book], wanted: u64) -> Option<u64> {
    let stocked = stocked(libraries, books);
    stocked.iter().find(|l| l.id == wanted).or(stocked.first()).map(|l| l.id)
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Book {
    pub id: u64,
    /// The library it belongs to; 0 in a list kept by an earlier version.
    #[serde(default)]
    pub library: u64,
    pub file: u64,
    /// The file's size: a replaced file is another copy, with other positions.
    pub size: u64,
    pub title: String,
    pub author: String,
    pub percent: f64,
    pub finished: bool,
    /// When it was last read, as sortable ISO text.
    pub read_at: String,
    /// Names the cover image, or is empty.
    pub cover: String,
}

impl Book {
    pub fn folder(&self) -> String {
        format!("app:/data/books/{}-{}", self.file, self.size)
    }

    pub fn cover_path(&self) -> String {
        format!("app:/data/covers/{}-{}", self.id, self.cover)
    }

    /// The cover in full size, for the book's own page.
    pub fn art_path(&self) -> String {
        format!("{}-art", self.cover_path())
    }
}

impl ServerBook {
    /// `None` for a book without an EPUB, such as an audiobook.
    pub fn into_book(self) -> Option<Book> {
        let epub = |f: &&ServerFile| f.format.as_deref() == Some("epub");
        let file = self
            .files
            .iter()
            .filter(epub)
            .max_by_key(|f| f.role.as_deref() == Some("primary"))?;
        let status = self.read_status.as_ref();
        let cover = self.cover_version.unwrap_or_default();
        let percent = self.reading_progress.unwrap_or(0.0);
        // BookOrbit keeps its automatic "read" when a finished book is started again.
        let again = percent > 0.0 && percent < 90.0;
        Some(Book {
            id: self.id,
            library: self.library_id,
            file: file.id,
            size: file.size_bytes,
            title: self.title.filter(|t| !t.trim().is_empty()).unwrap_or_else(|| "Ohne Titel".into()),
            author: self.authors.join(", "),
            percent,
            finished: status.is_some_and(|s| s.status.as_deref() == Some("read") && !(again && s.source.as_deref() == Some("auto"))),
            read_at: status.and_then(|s| s.updated_at.clone()).unwrap_or_default(),
            cover: if self.has_cover {
                format!("v{}", cover.chars().filter(char::is_ascii_alphanumeric).collect::<String>())
            } else {
                String::new()
            },
        })
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Info {
    pub spine: Vec<SpineItem>,
    pub manifest: Vec<ManifestItem>,
    pub toc: Option<TocItem>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct SpineItem {
    pub href: String,
    #[serde(default = "yes")]
    pub linear: bool,
}

fn yes() -> bool {
    true
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ManifestItem {
    pub href: String,
    #[serde(default)]
    pub size: u64,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct TocItem {
    #[serde(default)]
    pub label: String,
    pub href: Option<String>,
    #[serde(default)]
    pub children: Vec<TocItem>,
}

impl Info {
    /// The size of each section, which BookOrbit's percentage is weighted by.
    pub fn sizes(&self) -> Vec<f64> {
        let size: BTreeMap<_, _> = self.manifest.iter().map(|m| (m.href.as_str(), m.size)).collect();
        self.spine
            .iter()
            .map(|s| if s.linear { size.get(s.href.as_str()).copied().unwrap_or(0) as f64 } else { 0.0 })
            .collect()
    }

    pub fn percent(&self, section: usize, fraction: f64) -> f64 {
        let sizes = self.sizes();
        let total: f64 = sizes.iter().sum();
        if total == 0.0 {
            return 0.0;
        }
        let before: f64 = sizes.iter().take(section).sum();
        (before + sizes.get(section).copied().unwrap_or(0.0) * fraction) / total * 100.0
    }

    /// The section and the fraction of it a whole-book percentage falls on.
    pub fn at_percent(&self, percent: f64) -> (usize, f64) {
        let sizes = self.sizes();
        let mut left = percent.clamp(0.0, 100.0) / 100.0 * sizes.iter().sum::<f64>();
        for (section, &size) in sizes.iter().enumerate() {
            if size > 0.0 && left < size {
                return (section, left / size);
            }
            left -= size;
        }
        (sizes.iter().rposition(|&s| s > 0.0).unwrap_or(0), 1.0)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Position {
    pub cfi: String,
    pub percent: f64,
    pub edited_at: String,
    /// Not on the server yet.
    pub pending: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Session {
    pub file: u64,
    pub started_at: u64,
    pub ended_at: u64,
    pub active_ms: u64,
    pub from: f64,
    pub to: f64,
    /// Still being read: sent once it is over.
    pub open: bool,
}

/// Everything read on this phone, so it survives being offline.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Reading {
    pub positions: BTreeMap<u64, Position>,
    pub sessions: Vec<Session>,
    /// Folders of books whose every chapter and picture is here.
    #[serde(rename = "whole", default)]
    pub complete: Vec<String>,
}

/// The pictures of a book on this phone.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Album {
    /// The sections whose pictures have all been fetched.
    pub done: BTreeSet<usize>,
    /// By their address in the book.
    pub pictures: BTreeMap<String, Picture>,
}

/// Without a file for one the server does not have or no phone can show.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Picture {
    pub file: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Deserialize)]
pub struct ServerProgress {
    pub items: Vec<ServerPosition>,
}

#[derive(Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerPosition {
    pub percentage: Option<f64>,
    pub updated_at: Option<String>,
    pub text: Option<ServerText>,
}

#[derive(Clone, Deserialize)]
pub struct ServerText {
    pub cfi: Option<String>,
}

/// Milliseconds since 1970 as ISO 8601 in UTC.
pub fn iso(ms: u64) -> String {
    let (days, rest) = ((ms / 86_400_000) as i64, ms % 86_400_000);
    // Howard Hinnant's days-to-civil algorithm.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (day, month) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let year = yoe + era * 400 + i64::from(month <= 2);
    let (h, m, s) = (rest / 3_600_000, rest / 60_000 % 60, rest / 1000 % 60);
    format!("{year:04}-{month:02}-{day:02}T{h:02}:{m:02}:{s:02}.{:03}Z", rest % 1000)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn libraries_stay_apart() {
        let library = |id, name: &str| Library { id, name: name.into() };
        let libraries = [library(1, "Hörbücher"), library(4, "Artikel"), library(2, "Bücher")];
        let book = |id: u64, library: u64| -> Book {
            let book = serde_json::json!({ "id": id, "libraryId": library, "files": [{ "id": id, "format": "epub" }] });
            serde_json::from_value::<ServerBook>(book).unwrap().into_book().unwrap()
        };
        let books = [book(7, 2), book(8, 4)];
        assert_eq!(stocked(&libraries, &books).iter().map(|l| l.id).collect::<Vec<_>>(), [4, 2]);
        assert_eq!(chosen(&libraries, &books, 2), Some(2));
        assert_eq!(chosen(&libraries, &books, 1), Some(4), "a library without EPUBs falls back to the first");
        assert_eq!(chosen(&[], &books, 2), None);
    }

    #[test]
    fn iso_dates() {
        assert_eq!(iso(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(iso(1_709_164_800_123), "2024-02-29T00:00:00.123Z");
        assert_eq!(iso(1_798_552_661_178), "2026-12-29T13:57:41.178Z");
    }

    #[test]
    fn percent_and_back() {
        let info: Info = serde_json::from_str(
            r#"{"spine":[{"href":"a"},{"href":"n","linear":false},{"href":"b"}],
                "manifest":[{"href":"a","size":100},{"href":"n","size":999},{"href":"b","size":300}],"toc":null}"#,
        )
        .unwrap();
        assert_eq!(info.percent(2, 0.5), 62.5);
        assert_eq!(info.at_percent(62.5), (2, 0.5));
        assert_eq!(info.at_percent(100.0), (2, 1.0));
    }

    fn finished(source: &str, percent: f64) -> bool {
        let book = format!(
            r#"{{"id":1,"files":[{{"id":1,"format":"epub"}}],"readingProgress":{percent},"readStatus":{{"status":"read","source":"{source}"}}}}"#
        );
        serde_json::from_str::<ServerBook>(&book).unwrap().into_book().unwrap().finished
    }

    #[test]
    fn a_finished_book_started_again_is_being_read() {
        assert!(!finished("auto", 10.9));
        assert!(finished("auto", 100.0));
        assert!(finished("auto", 0.0));
        assert!(finished("manual", 10.9));
    }
}
