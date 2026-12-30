//! What the app does: the shelf, opening a book, moving through it, keeping positions and reading time.

use crate::chapter::{focus, Chapter};
use crate::figure::{self, Content};
use crate::flow::Host;
use crate::model::*;
use crate::position;
use crate::server::{self, encode_path, Fault, Server};
use crate::shapes::*;
use serde_json::json;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt::Write;
use std::ops::Range;
use std::rc::Rc;

const LIBRARY: &str = "app:/data/library.json";
const LIBRARIES: &str = "app:/data/libraries.json";
const READING: &str = "app:/data/reading.json";
const BOOKS: &str = "app:/data/books";
const COVERS: &str = "app:/data/covers";
/// Words handed to the view at a time.
const PAGE: usize = 400;
/// A page shorter than this runs on into the next chapter.
const SHORT_PAGE: usize = 60;
/// A new wave is drawn every this many words.
const WAVE_CHUNK: usize = 100;
/// How many words a wave shows beyond its chunk on either side: more than half the widest screen.
const WAVE_MARGIN: usize = 130;
/// The width of one word in the wave, and the wave's height.
const WAVE_STEP: usize = 6;
const WAVE_HEIGHT: f64 = 58.0;
/// Words per byte of chapter source, where a chapter is too short to tell.
const WORDS_PER_BYTE: f64 = 0.13;
/// How many words may stand before the sentence being read in its paragraph.
const LONG_LEAD: usize = 40;
const COVERS_AT_ONCE: usize = 6;
/// Less reading than this is a look, not a session.
const SHORTEST_SESSION_MS: u64 = 10_000;

#[derive(Default)]
pub struct State {
    pub server: Option<Server>,
    /// The server to keep in the Keychain once this turn ends; `Some(None)` forgets it.
    pub keep: Option<Option<Server>>,
    loaded: bool,
    known: bool,
    books: Vec<Book>,
    libraries: Vec<Library>,
    reading: Reading,
    covers: BTreeSet<String>,
    failed_covers: BTreeSet<String>,
    infos: Vec<(String, Rc<Info>)>,
    chapters: VecDeque<((String, usize), Rc<Chapter>)>,
    albums: BTreeMap<String, Album>,
    /// The server did not answer last time: pictures are not waited for again until it does.
    away: bool,
}

impl State {
    fn started(&self, book: &Book) -> bool {
        let percent = self.reading.positions.get(&book.file).map_or(book.percent, |p| p.percent);
        !book.finished && percent > 0.0 && percent < 99.0
    }

    fn saved(&self, book: &Book) -> bool {
        self.reading.complete.contains(&book.folder())
    }
}

#[derive(Clone)]
pub struct App {
    pub host: Host,
    pub state: Rc<RefCell<State>>,
}

type Result<T> = std::result::Result<T, Fault>;

pub fn reply(result: Result<()>) -> Reply {
    Reply { ok: result.is_ok(), error: result.err().map(|e| e.to_string()).unwrap_or_default() }
}

impl App {
    fn server(&self) -> Result<Server> {
        self.state.borrow().server.clone().ok_or(Fault::NotConnected)
    }

    async fn load(&self) {
        if self.state.borrow().loaded {
            return;
        }
        let library = server::read(&self.host, LIBRARY).await;
        let libraries = server::read(&self.host, LIBRARIES).await;
        let reading = server::read(&self.host, READING).await;
        let covers = server::list(&self.host, COVERS).await;
        let mut state = self.state.borrow_mut();
        if state.loaded {
            return;
        }
        state.loaded = true;
        if let Some(books) = library.and_then(|b| serde_json::from_slice(&b).ok()) {
            state.books = books;
            state.known = true;
        }
        state.libraries = libraries.and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        state.reading = reading.and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        state.covers = covers.into_iter().map(|name| format!("{COVERS}/{name}")).collect();
    }

    async fn store_reading(&self) -> Result<()> {
        let text = serde_json::to_string(&self.state.borrow().reading).expect("plain data");
        server::write(&self.host, READING, &text).await
    }

    fn book(&self, id: u64) -> Result<Book> {
        self.state.borrow().books.iter().find(|b| b.id == id).cloned().ok_or(Fault::Status(404))
    }

    pub async fn connect(&self, url: &str, key: &str) -> Result<()> {
        let server = Server { url: Server::address(url), key: key.trim().into() };
        if server.url.is_empty() || server.key.is_empty() {
            return Err(Fault::NotConnected);
        }
        self.admit(server).await
    }

    /// Another key for the same server; everything on the phone stays.
    pub async fn change_key(&self, key: &str) -> Result<()> {
        let server = Server { key: key.trim().into(), ..self.server()? };
        self.admit(server).await
    }

    /// Takes a server whose key may read and write.
    async fn admit(&self, server: Server) -> Result<()> {
        server.json::<serde_json::Value>(&self.host, "GET", "/libraries", None).await?;
        // Writes nothing: BookOrbit checks what the key may do before it looks at the list.
        let nothing = json!({ "writes": [] });
        match server.bytes(&self.host, "PUT", "/reading-progress", Some(nothing)).await {
            Err(Fault::Status(403)) => return Err(Fault::KeyWithoutWriting),
            Err(Fault::Unreachable) => return Err(Fault::Unreachable),
            _ => {}
        }
        let mut state = self.state.borrow_mut();
        state.server = Some(server.clone());
        state.keep = Some(Some(server));
        Ok(())
    }

    /// Forgets the server, its books and what was read here.
    pub async fn disconnect(&self) -> Result<()> {
        {
            let mut state = self.state.borrow_mut();
            *state = State { keep: Some(None), loaded: true, ..Default::default() };
        }
        for name in server::list(&self.host, BOOKS).await {
            server::remove_folder(&self.host, &format!("{BOOKS}/{name}")).await;
        }
        server::remove_folder(&self.host, COVERS).await;
        server::write(&self.host, LIBRARY, "[]").await?;
        server::write(&self.host, LIBRARIES, "[]").await?;
        self.store_reading().await
    }

    fn row(&self, book: &Book) -> Row {
        let state = self.state.borrow();
        let (cover, art) = (book.cover_path(), book.art_path());
        let cover = if state.covers.contains(&cover) { cover } else { String::new() };
        let local = state.reading.positions.get(&book.file);
        Row {
            id: book.id.to_string(),
            title: book.title.clone(),
            author: book.author.clone(),
            art: if state.covers.contains(&art) { art } else { cover.clone() },
            cover,
            percent: local.map_or(book.percent, |p| p.percent).round(),
            finished: book.finished,
            saved: state.saved(book),
        }
    }

    /// Of the library `wanted`: the books in progress, newest first, and all of `kind` (`all`, `started`, `saved`) that match `query`, the
    /// first `limit` of them, with how many there are.
    fn shown(&self, wanted: u64, query: &str, kind: &str, limit: usize) -> (Vec<Book>, Vec<Book>, usize) {
        let state = self.state.borrow();
        let query = query.trim().to_lowercase();
        let library = chosen(&state.libraries, &state.books, wanted);
        let here = |b: &&Book| library.is_none_or(|l| b.library == l);
        let read_at = |b: &Book| {
            let local = state.reading.positions.get(&b.file).map(|p| p.edited_at.clone()).unwrap_or_default();
            local.max(b.read_at.clone())
        };
        let mut current: Vec<Book> = state.books.iter().filter(here).filter(|b| query.is_empty() && state.started(b)).cloned().collect();
        current.sort_by_key(|b| std::cmp::Reverse(read_at(b)));
        current.truncate(5);
        let matching: Vec<&Book> = state
            .books
            .iter()
            .filter(here)
            .filter(|b| match kind {
                "started" => state.started(b),
                "saved" => state.saved(b),
                _ => true,
            })
            .filter(|b| b.title.to_lowercase().contains(&query) || b.author.to_lowercase().contains(&query))
            .collect();
        let total = matching.len();
        (current, matching.into_iter().take(limit).cloned().collect(), total)
    }

    pub async fn shelf(&self, wanted: u64, query: &str, kind: &str, limit: usize) -> Shelf {
        self.load().await;
        let (current, books, total) = self.shown(wanted, query, kind, limit);
        let state = self.state.borrow();
        let library = chosen(&state.libraries, &state.books, wanted);
        let here: Vec<&Book> = state.books.iter().filter(|b| library.is_none_or(|l| b.library == l)).collect();
        Shelf {
            known: state.known,
            library: library.map(|l| l.to_string()).unwrap_or_default(),
            libraries: stocked(&state.libraries, &state.books)
                .into_iter()
                .map(|l| Collection { id: l.id.to_string(), name: l.name.clone() })
                .collect(),
            all: here.len() as f64,
            started: here.iter().filter(|b| state.started(b)).count() as f64,
            saved: here.iter().filter(|b| state.saved(b)).count() as f64,
            current: current.iter().map(|b| self.row(b)).collect(),
            books: books.iter().map(|b| self.row(b)).collect(),
            total: total as f64,
        }
    }

    pub async fn detail(&self, id: u64) -> Option<Row> {
        self.load().await;
        self.book(id).ok().map(|b| self.row(&b))
    }

    /// Sends what was read offline and fetches the list of books. A refused write does not keep new books away.
    pub async fn sync(&self) -> Result<()> {
        self.load().await;
        // A session still open here was cut off when the app ended.
        self.state.borrow_mut().reading.sessions.iter_mut().for_each(|s| s.open = false);
        let sent = match self.flush().await {
            Err(Fault::Unreachable) => return Err(Fault::Unreachable),
            Err(Fault::Status(403)) => Err(Fault::ReadOnly),
            sent => sent,
        };
        let server = self.server()?;
        let libraries: Vec<Library> = server.json(&self.host, "GET", "/libraries", None).await?;
        let (mut books, mut seen, mut page) = (Vec::new(), 0, 0);
        loop {
            let body = json!({ "pagination": { "page": page, "size": 200 }, "sort": [{ "field": "title", "dir": "asc" }] });
            let reply: BookPage = server.json(&self.host, "POST", "/books/query", Some(body)).await?;
            let count = reply.items.len();
            seen += count;
            books.extend(reply.items.into_iter().filter_map(ServerBook::into_book));
            page += 1;
            if count == 0 || seen >= reply.total {
                break;
            }
        }
        let text = serde_json::to_string(&books).expect("plain data");
        let names = serde_json::to_string(&libraries).expect("plain data");
        let folders: BTreeSet<String> = books.iter().map(Book::folder).collect();
        {
            let mut state = self.state.borrow_mut();
            let State { reading, .. } = &mut *state;
            // Read on elsewhere since: the place kept here is no longer the last one.
            reading.positions.retain(|file, p| {
                p.pending || books.iter().any(|b| b.file == *file && (b.percent - p.percent).abs() < 0.01)
            });
            reading.complete.retain(|f| folders.contains(f));
            state.books = books;
            state.libraries = libraries;
            state.known = true;
        }
        server::write(&self.host, LIBRARY, &text).await?;
        server::write(&self.host, LIBRARIES, &names).await?;
        self.store_reading().await?;
        for name in server::list(&self.host, BOOKS).await {
            let folder = format!("{BOOKS}/{name}");
            if !folders.contains(&folder) {
                server::remove_folder(&self.host, &folder).await;
            }
        }
        sent
    }

    /// Fetches the next few missing covers of what is on screen; answers whether more are missing.
    pub async fn fetch_covers(&self, library: u64, query: &str, kind: &str, limit: usize) -> Result<bool> {
        self.load().await;
        let server = self.server()?;
        let (current, books, _) = self.shown(library, query, kind, limit);
        let missing: Vec<Book> = {
            let state = self.state.borrow();
            current
                .into_iter()
                .chain(books)
                .filter(|b| !b.cover.is_empty())
                .filter(|b| !state.covers.contains(&b.cover_path()) && !state.failed_covers.contains(&b.cover_path()))
                .collect()
        };
        if missing.is_empty() {
            return Ok(false);
        }
        server::make_folder(&self.host, COVERS).await?;
        for book in missing.iter().take(COVERS_AT_ONCE) {
            let file = book.cover_path();
            match server.save(&self.host, &format!("/books/{}/thumbnail", book.id), &file).await {
                Ok(()) => self.state.borrow_mut().covers.insert(file),
                Err(Fault::Status(_)) => self.state.borrow_mut().failed_covers.insert(file),
                Err(fault) => return Err(fault),
            };
        }
        Ok(missing.len() > COVERS_AT_ONCE)
    }

    /// Fetches the book's cover in full size, once.
    pub async fn fetch_art(&self, id: u64) -> Result<()> {
        self.load().await;
        let book = self.book(id)?;
        let file = book.art_path();
        if book.cover.is_empty() || self.state.borrow().covers.contains(&file) {
            return Ok(());
        }
        server::make_folder(&self.host, COVERS).await?;
        self.server()?.save(&self.host, &format!("/books/{id}/cover"), &file).await?;
        self.state.borrow_mut().covers.insert(file);
        Ok(())
    }

    async fn info(&self, book: &Book) -> Result<Rc<Info>> {
        let folder = book.folder();
        if let Some((_, info)) = self.state.borrow().infos.iter().find(|(f, _)| *f == folder) {
            return Ok(info.clone());
        }
        let file = format!("{folder}/info.json");
        let kept = server::read(&self.host, &file).await.and_then(|b| serde_json::from_slice::<Info>(&b).ok());
        let info = match kept {
            Some(info) => info,
            None => {
                let path = format!("/epub/{}/info?fileId={}", book.id, book.file);
                let info: Info = self.server()?.json(&self.host, "GET", &path, None).await?;
                server::make_folder(&self.host, &folder).await?;
                server::write(&self.host, &file, &serde_json::to_string(&info).expect("plain data")).await?;
                info
            }
        };
        let info = Rc::new(info);
        self.state.borrow_mut().infos.push((folder, info.clone()));
        Ok(info)
    }

    /// The chapter's source, from the phone or else from the server, which then stays here.
    async fn source(&self, book: &Book, info: &Info, section: usize) -> Result<Vec<u8>> {
        let file = format!("{}/{section}.xhtml", book.folder());
        if let Some(bytes) = server::read(&self.host, &file).await {
            return Ok(bytes);
        }
        let href = &info.spine.get(section).ok_or(Fault::Status(404))?.href;
        let path = format!("/epub/{}/file/{}?fileId={}", book.id, encode_path(href), book.file);
        let bytes = self.server()?.bytes(&self.host, "GET", &path, None).await?;
        server::write(&self.host, &file, &String::from_utf8_lossy(&bytes)).await?;
        Ok(bytes)
    }

    async fn chapter(&self, book: &Book, info: &Info, section: usize) -> Result<Rc<Chapter>> {
        let key = (book.folder(), section);
        if let Some((_, chapter)) = self.state.borrow().chapters.iter().find(|(k, _)| *k == key) {
            return Ok(chapter.clone());
        }
        let source = self.source(book, info, section).await?;
        let chapter = Rc::new(Chapter::parse(&String::from_utf8_lossy(&source)));
        let mut state = self.state.borrow_mut();
        state.chapters.push_back((key, chapter.clone()));
        if state.chapters.len() > 4 {
            state.chapters.pop_front();
        }
        Ok(chapter)
    }

    /// Fetches the next chapter that is not on the phone yet; answers how many are, of how many.
    pub async fn fetch_next(&self, id: u64) -> Result<(usize, usize)> {
        self.load().await;
        let book = self.book(id)?;
        let info = self.info(&book).await?;
        let total = info.spine.len();
        let folder = book.folder();
        let here: BTreeSet<String> = server::list(&self.host, &folder).await.into_iter().collect();
        self.open_album(&folder).await;
        let missing: Vec<usize> = {
            let state = self.state.borrow();
            let album = &state.albums[&folder];
            (0..total).filter(|s| !here.contains(&format!("{s}.xhtml")) || !album.done.contains(s)).collect()
        };
        if let Some(&next) = missing.first() {
            self.state.borrow_mut().away = false;
            let source = self.source(&book, &info, next).await?;
            for figure in Chapter::parse(&String::from_utf8_lossy(&source)).figures {
                if let Content::Picture { src, .. } = &figure.content {
                    self.picture(&book, &info, next, src).await?;
                }
            }
            self.state.borrow_mut().albums.entry(folder.clone()).or_default().done.insert(next);
            self.store_album(&folder).await?;
        }
        let left = missing.len().saturating_sub(1);
        if left == 0 && !self.state.borrow().reading.complete.contains(&folder) {
            self.state.borrow_mut().reading.complete.push(folder);
            self.store_reading().await?;
        }
        Ok((total - left, total))
    }

    async fn open_album(&self, folder: &str) {
        if self.state.borrow().albums.contains_key(folder) {
            return;
        }
        let kept = server::read(&self.host, &format!("{folder}/album.json")).await;
        let album = kept.and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        self.state.borrow_mut().albums.entry(folder.into()).or_insert(album);
    }

    async fn store_album(&self, folder: &str) -> Result<()> {
        let text = serde_json::to_string(&self.state.borrow().albums[folder]).expect("plain data");
        server::write(&self.host, &format!("{folder}/album.json"), &text).await
    }

    /// A picture of a chapter, from the phone or else from the server; `None` when there is nothing to show.
    async fn picture(&self, book: &Book, info: &Info, section: usize, src: &str) -> Result<Option<Picture>> {
        let Some(href) = info.spine.get(section).and_then(|s| figure::resolve(&s.href, src)) else {
            return Ok(None);
        };
        let folder = book.folder();
        self.open_album(&folder).await;
        if let Some(picture) = self.state.borrow().albums[&folder].pictures.get(&href) {
            return Ok(Some(picture.clone()).filter(|p| !p.file.is_empty()));
        }
        if self.state.borrow().away {
            return Err(Fault::Unreachable);
        }
        // Named by its address (FNV-1a), whose own characters a file name may not hold.
        let name = href.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
        let file = format!("{folder}/{name:016x}");
        let path = format!("/epub/{}/file/{}?fileId={}", book.id, encode_path(&href), book.file);
        let picture = match self.server()?.save(&self.host, &path, &file).await {
            Ok(()) => match server::read(&self.host, &file).await.and_then(|bytes| figure::size(&bytes)) {
                Some((width, height)) => Picture { file, width, height },
                None => Picture::default(),
            },
            Err(fault) if fault.is_final() => Picture::default(),
            Err(fault) => {
                self.state.borrow_mut().away = fault == Fault::Unreachable;
                return Err(fault);
            }
        };
        self.state.borrow_mut().albums.entry(folder.clone()).or_default().pictures.insert(href, picture.clone());
        self.store_album(&folder).await?;
        Ok(Some(picture).filter(|p| !p.file.is_empty()))
    }

    /// What to stop for before the words `at` of a section, each with the word it stands before.
    async fn figures(&self, book: &Book, info: &Info, section: usize, at: Range<usize>) -> Result<Vec<(usize, Figure)>> {
        let chapter = self.chapter(book, info, section).await?;
        let mut out = Vec::new();
        for (n, found) in chapter.figures.iter().enumerate().filter(|(_, f)| at.contains(&f.at)) {
            let mut figure = Figure {
                id: format!("{section}-{n}"),
                path: String::new(),
                width: 0.0,
                height: 0.0,
                alt: String::new(),
                caption: found.caption.clone(),
                columns: 0.0,
                lines: Vec::new(),
            };
            match &found.content {
                Content::Picture { src, alt, inline } => {
                    let picture = self.picture(book, info, section, src).await;
                    let size = picture.as_ref().ok().and_then(Option::as_ref).map(|p| (p.width, p.height));
                    // One the book lacks has nothing to show but its caption.
                    if !figure::worth(alt, *inline, &found.caption, size) || (matches!(picture, Ok(None)) && found.caption.is_empty()) {
                        continue;
                    }
                    if let Ok(Some(picture)) = picture {
                        figure.path = picture.file;
                        (figure.width, figure.height) = (picture.width.into(), picture.height.into());
                    }
                    figure.alt = alt.clone();
                }
                Content::Table(lines) => {
                    figure.columns = lines.iter().map(|l| l.cells.len()).max().unwrap_or(0) as f64;
                    figure.lines = lines
                        .iter()
                        .enumerate()
                        .map(|(i, l)| Line { id: i.to_string(), head: l.head, cells: l.cells.clone() })
                        .collect();
                }
            }
            out.push((found.at, figure));
        }
        Ok(out)
    }

    /// What stands between the word `from` of a section and the next section with words, and that section.
    async fn onward(&self, book: &Book, info: &Info, section: usize, from: usize) -> Result<(Vec<Figure>, Option<usize>)> {
        let mut between = self.figures(book, info, section, from..usize::MAX).await?;
        for next in section + 1..info.spine.len() {
            if !info.spine[next].linear {
                continue;
            }
            if !self.chapter(book, info, next).await?.words.is_empty() {
                return Ok((between.into_iter().map(|(_, f)| f).collect(), Some(next)));
            }
            between.extend(self.figures(book, info, next, 0..usize::MAX).await?);
        }
        Ok((between.into_iter().map(|(_, f)| f).collect(), None))
    }

    /// Where to go on reading: the newest of the server's position and this phone's.
    async fn resume(&self, book: &Book, info: &Info) -> Result<(usize, usize)> {
        let path = format!("/reading-progress?fileId={}", book.file);
        // A write the server found outdated has already become its newer position here.
        let sent = self.send_position(book.file).await;
        if sent.is_ok() {
            if let Ok(server) = self.server() {
                match server.json::<ServerProgress>(&self.host, "GET", &path, None).await {
                    Ok(progress) => {
                        self.state.borrow_mut().away = false;
                        self.adopt(book.file, progress.items.into_iter().next());
                    }
                    Err(Fault::Unreachable) => self.state.borrow_mut().away = true,
                    Err(fault) => return Err(fault),
                }
            }
        }
        let position = self.state.borrow().reading.positions.get(&book.file).cloned();
        let percent = position.as_ref().map_or(book.percent, |p| p.percent);
        if let Some(cfi) = position.map(|p| p.cfi).filter(|c| !c.is_empty()) {
            if let Some(section) = position::section(&cfi).filter(|&s| s < info.spine.len()) {
                let chapter = self.chapter(book, info, section).await?;
                if let Some(index) = position::index(&chapter.dom, &chapter.words, &cfi) {
                    return Ok((section, index));
                }
            }
        }
        if percent <= 0.0 {
            return Ok((0, 0));
        }
        let (section, fraction) = info.at_percent(percent);
        let count = self.chapter(book, info, section).await?.words.len();
        Ok((section, ((fraction * count as f64) as usize).min(count.saturating_sub(1))))
    }

    /// Takes over the server's position unless this phone holds one it has not sent.
    fn adopt(&self, file: u64, position: Option<ServerPosition>) {
        let mut state = self.state.borrow_mut();
        let Some(position) = position else { return };
        if state.reading.positions.get(&file).is_some_and(|p| p.pending) {
            return;
        }
        state.reading.positions.insert(
            file,
            Position {
                cfi: position.text.and_then(|t| t.cfi).unwrap_or_default(),
                percent: position.percentage.unwrap_or(0.0),
                edited_at: position.updated_at.unwrap_or_default(),
                pending: false,
            },
        );
    }

    async fn readable_before(&self, book: &Book, info: &Info, section: usize) -> Result<Option<usize>> {
        for section in (0..section).rev() {
            if info.spine[section].linear && !self.chapter(book, info, section).await?.words.is_empty() {
                return Ok(Some(section));
            }
        }
        Ok(None)
    }

    /// The words from where `how` leads, seen from a word: `open`, `at`, `next`, `sentence`, `back`, `forward` or
    /// `link` to `href`.
    pub async fn seek(&self, id: u64, from: (usize, usize), how: &str, href: &str) -> Result<Page> {
        self.load().await;
        let book = self.book(id)?;
        let info = self.info(&book).await?;
        let (section, index) = if how == "open" { self.resume(&book, &info).await? } else { from };
        let mut target = (section, index);
        match how {
            "link" => {
                let (path, anchor) = href.split_once('#').unwrap_or((href, ""));
                let section = info.spine.iter().position(|s| s.href == path).ok_or(Fault::Status(404))?;
                let chapter = self.chapter(&book, &info, section).await?;
                target = (section, position::anchor(&chapter.dom, &chapter.words, anchor).unwrap_or(0));
            }
            "next" => target.1 += 1,
            "sentence" | "back" | "forward" => {
                let chapter = self.chapter(&book, &info, section).await?;
                let at = chapter.sentence(index);
                let start = chapter.sentences.get(at).copied().unwrap_or(0);
                target = match how {
                    "forward" => (section, chapter.sentences.get(at + 1).copied().unwrap_or(chapter.words.len())),
                    "back" if index - start <= 3 && at > 0 => (section, chapter.sentences[at - 1]),
                    "back" if index - start <= 3 => match self.readable_before(&book, &info, section).await? {
                        Some(before) => {
                            let chapter = self.chapter(&book, &info, before).await?;
                            (before, chapter.sentences.last().copied().unwrap_or(0))
                        }
                        None => (section, start),
                    },
                    _ => (section, start),
                };
            }
            _ => {}
        }
        self.page(&book, &info, target, how == "open").await
    }

    async fn page(&self, book: &Book, info: &Info, (mut section, mut index): (usize, usize), open: bool) -> Result<Page> {
        let mut page = Page {
            ok: true,
            error: String::new(),
            book: book.id.to_string(),
            title: book.title.clone(),
            words: Vec::new(),
            last: false,
            tail: Vec::new(),
        };
        let mut between = Vec::new();
        // Past the last word of a chapter, or in one without words such as a cover, the next chapter begins.
        if index >= self.chapter(book, info, section).await?.words.len() {
            let (passed, next) = self.onward(book, info, section, index).await?;
            let Some(next) = next else {
                (page.last, page.tail) = (true, passed);
                return Ok(page);
            };
            // A book opens at its first word: its cover has just been seen.
            if !open {
                between = passed;
            }
            (section, index) = (next, 0);
        }
        loop {
            let chapter = self.chapter(book, info, section).await?;
            let count = chapter.words.len();
            let end = (index + PAGE).min(count);
            let first = page.words.len();
            page.words.extend((index..end).map(|i| flash(info, &chapter, section, i)));
            page.words[first].figures.append(&mut between);
            for (at, figure) in self.figures(book, info, section, index..end).await? {
                page.words[first + at - index].figures.push(figure);
            }
            if end < count {
                return Ok(page);
            }
            match self.onward(book, info, section, count).await {
                Ok((passed, None)) => {
                    (page.last, page.tail) = (true, passed);
                    return Ok(page);
                }
                Ok((passed, Some(next))) if page.words.len() < SHORT_PAGE => (between, section, index) = (passed, next, 0),
                // A chapter that cannot be fetched is a failure once it is reached.
                _ => return Ok(page),
            }
        }
    }

    /// The paragraphs around a word, for reading on the page while paused.
    pub async fn passage(&self, id: u64, section: usize, index: usize) -> Result<Vec<Paragraph>> {
        self.load().await;
        let book = self.book(id)?;
        let info = self.info(&book).await?;
        let chapter = self.chapter(&book, &info, section).await?;
        let Some(here) = chapter.words.get(index).map(|w| w.paragraph) else {
            return Ok(Vec::new());
        };
        let bound = |p: usize| chapter.words.partition_point(|w| w.paragraph < p);
        let last = chapter.words.last().map_or(0, |w| w.paragraph);
        let gap = |i: usize| if chapter.words.get(i).is_some_and(|w| !w.joined) { " " } else { "" };
        let mut out = Vec::new();
        let shown = here.saturating_sub(3)..=(here + 12).min(last);
        let to = bound(shown.end() + 1);
        let mut figures = self.figures(&book, &info, section, bound(*shown.start())..to).await?;
        for p in shown {
            let (mut start, end) = (bound(p), bound(p + 1));
            let first = out.len();
            let current = p == here;
            if current {
                // The screen scrolls to a paragraph, so a long one is parted at the sentence being read.
                let sentence = chapter.sentences.get(chapter.sentence(index)).copied().unwrap_or(start);
                if sentence > start + LONG_LEAD {
                    out.push(whole(section, start, chapter.text(start..sentence)));
                    start = sentence;
                }
                let mut before = chapter.text(start..index);
                if !before.is_empty() {
                    before.push_str(gap(index));
                }
                let mut after = chapter.text(index + 1..end);
                if !after.is_empty() {
                    after.insert_str(0, gap(index + 1));
                }
                let word = chapter.words[index].written();
                out.push(Paragraph { before, word, after, here: true, ..whole(section, start, String::new()) });
            } else {
                out.push(whole(section, start, chapter.text(start..end)));
            }
            let later = figures.split_off(figures.partition_point(|(at, _)| *at < end));
            out[first].figures = std::mem::replace(&mut figures, later).into_iter().map(|(_, f)| f).collect();
        }
        if to == chapter.words.len() {
            let (figures, _) = self.onward(&book, &info, section, to).await.unwrap_or_default();
            if !figures.is_empty() {
                out.push(Paragraph { id: format!("{section}-end"), figures, ..whole(section, to, String::new()) });
            }
        }
        Ok(out)
    }

    /// The words around the `chunk`th hundred of a section as bars, each as tall as its word is long.
    pub async fn wave(&self, id: u64, section: usize, chunk: usize) -> Result<Wave> {
        self.load().await;
        let book = self.book(id)?;
        let info = self.info(&book).await?;
        let chapter = self.chapter(&book, &info, section).await?;
        let count = chapter.words.len();
        let from = (chunk * WAVE_CHUNK).saturating_sub(WAVE_MARGIN).min(count);
        let to = ((chunk + 1) * WAVE_CHUNK + WAVE_MARGIN).min(count);
        let mut path = String::new();
        for (n, word) in chapter.words[from..to].iter().enumerate() {
            let tall = (word.text.chars().count() as f64 * 2.7 + 3.0).clamp(6.0, 40.0);
            let _ = write!(path, "M{} {:.1}v{tall:.1}", n * WAVE_STEP + WAVE_STEP / 2, (WAVE_HEIGHT - tall) / 2.0);
        }
        // Where the headings of this section begin; those of earlier sections all lie before it.
        let headings = headings(&info);
        let starts = headings
            .iter()
            .filter(|h| h.section == section as f64)
            .map(|h| h.href.split_once('#').and_then(|(_, anchor)| position::anchor(&chapter.dom, &chapter.words, anchor)).unwrap_or(0) as f64)
            .collect();
        let sizes = info.sizes();
        let size = sizes.get(section).copied().unwrap_or(0.0);
        let density = if count >= 300 && size > 0.0 { count as f64 / size } else { WORDS_PER_BYTE };
        Ok(Wave {
            section: section as f64,
            from: from as f64,
            path,
            before: headings.iter().filter(|h| h.section >= 0.0 && h.section < section as f64).count() as f64,
            starts,
            words: (from..to).map(|i| flash(&info, &chapter, section, i)).collect(),
            total: (sizes.iter().sum::<f64>() * density).round(),
        })
    }

    pub async fn contents(&self, id: u64) -> Result<Vec<Heading>> {
        self.load().await;
        Ok(headings(&*self.info(&self.book(id)?).await?))
    }

    /// Keeps the position and the reading time here first, then sends the position.
    pub async fn save(&self, id: u64, at: (usize, usize), now: u64, started_at: u64, active_ms: u64, from: f64) -> Result<()> {
        self.load().await;
        let book = self.book(id)?;
        let info = self.info(&book).await?;
        let chapter = self.chapter(&book, &info, at.0).await?;
        let word = chapter.words.get(at.1).ok_or(Fault::Status(404))?;
        let percent = info.percent(at.0, at.1 as f64 / chapter.words.len() as f64);
        let position = Position {
            cfi: position::cfi(&chapter.dom, at.0, word.at),
            percent,
            edited_at: iso(now),
            pending: true,
        };
        {
            let reading = &mut self.state.borrow_mut().reading;
            reading.positions.insert(book.file, position);
            let session = Session { file: book.file, started_at, ended_at: now, active_ms, from, to: percent, open: true };
            match reading.sessions.iter_mut().find(|s| s.file == book.file && s.started_at == started_at) {
                Some(kept) => *kept = session,
                None => reading.sessions.push(session),
            }
        }
        self.store_reading().await?;
        self.send_position(book.file).await
    }

    /// Ends the reading sessions and sends everything that waits.
    pub async fn finish(&self) -> Result<()> {
        self.load().await;
        self.state.borrow_mut().reading.sessions.iter_mut().for_each(|s| s.open = false);
        self.flush().await
    }

    async fn send_position(&self, file: u64) -> Result<()> {
        let Some(position) = self.state.borrow().reading.positions.get(&file).filter(|p| p.pending).cloned() else {
            return Ok(());
        };
        let body = json!({ "writes": [{
            "fileId": file,
            "percentage": (position.percent * 1000.0).round() / 1000.0,
            "editedAt": position.edited_at,
            "text": { "cfi": position.cfi },
        }] });
        #[derive(serde::Deserialize)]
        struct Written {
            results: Vec<WriteResult>,
        }
        #[derive(serde::Deserialize)]
        struct WriteResult {
            status: String,
            progress: Option<ServerPosition>,
        }
        let written = self.server()?.json::<Written>(&self.host, "PUT", "/reading-progress", Some(body)).await;
        let superseded = match written {
            Ok(reply) => reply.results.into_iter().next().filter(|r| r.status == "superseded").and_then(|r| r.progress),
            Err(fault) if fault.is_final() => None,
            Err(fault) => return Err(fault),
        };
        {
            let mut state = self.state.borrow_mut();
            match state.reading.positions.get_mut(&file) {
                Some(kept) if *kept == position => kept.pending = false,
                // Read on while this was under way: the newer position is sent next.
                _ => return Ok(()),
            }
        }
        if superseded.is_some() {
            self.adopt(file, superseded);
        }
        self.store_reading().await
    }

    async fn flush(&self) -> Result<()> {
        let files: Vec<u64> = self.state.borrow().reading.positions.keys().copied().collect();
        for file in files {
            self.send_position(file).await?;
        }
        let sessions: Vec<Session> = self.state.borrow().reading.sessions.iter().filter(|s| !s.open).cloned().collect();
        for session in sessions {
            if session.active_ms >= SHORTEST_SESSION_MS {
                let body = json!({
                    // The server keeps one session per id, so sending again is safe.
                    "sessionId": format!("speed-read-{}-{}", session.file, session.started_at),
                    "startedAt": iso(session.started_at),
                    "endedAt": iso(session.ended_at),
                    "durationSeconds": session.active_ms / 1000,
                    "progressDelta": session.to - session.from,
                    "endProgress": session.to,
                    "sessionType": "read",
                });
                let path = format!("/books/files/{}/sessions", session.file);
                match self.server()?.bytes(&self.host, "POST", &path, Some(body)).await {
                    Err(fault) if !fault.is_final() => return Err(fault),
                    _ => {}
                }
            }
            self.state.borrow_mut().reading.sessions.retain(|s| *s != session);
            self.store_reading().await?;
        }
        Ok(())
    }
}

/// The table of contents in one row, outermost first.
fn headings(info: &Info) -> Vec<Heading> {
    fn add(info: &Info, items: &[TocItem], depth: usize, out: &mut Vec<Heading>) {
        for item in items {
            if let Some(href) = item.href.as_ref().filter(|_| !item.label.trim().is_empty()) {
                let label = item.label.split_whitespace().collect::<Vec<_>>().join(" ");
                let path = href.split('#').next().unwrap_or_default();
                let section = info.spine.iter().position(|s| s.href == path).map_or(-1.0, |s| s as f64);
                out.push(Heading { id: out.len().to_string(), label, href: href.clone(), depth: depth as f64, section });
            }
            add(info, &item.children, depth + 1, out);
        }
    }
    let mut out = Vec::new();
    add(info, info.toc.as_ref().map(|t| t.children.as_slice()).unwrap_or_default(), 0, &mut out);
    out
}

fn flash(info: &Info, chapter: &Chapter, section: usize, index: usize) -> Flash {
    let word = &chapter.words[index];
    let (before, focal, mut after) = focus(&word.text);
    if word.hyphen {
        after.push('-');
    }
    Flash {
        section: section as f64,
        index: index as f64,
        lead: word.lead.clone(),
        before,
        focal,
        after,
        trail: word.trail.clone(),
        beat: chapter.beats[index],
        percent: info.percent(section, index as f64 / chapter.words.len() as f64),
        figures: Vec::new(),
    }
}

fn whole(section: usize, start: usize, before: String) -> Paragraph {
    Paragraph { id: format!("{section}-{start}"), index: start as f64, before, word: String::new(), after: String::new(), here: false, figures: Vec::new() }
}
