//! A chapter as BookOrbit's reader sees it: XHTML first, HTML when that fails, so positions count the same nodes.

use html5ever::tendril::TendrilSink;
use markup5ever_rcdom::{Handle, NodeData, RcDom};

const XLINK: &str = "http://www.w3.org/1999/xlink";

pub enum Kind {
    Element { tag: String, id: Option<String>, image: Option<Image> },
    Text(String),
}

/// What an `img`, or an `image` in a drawing, shows.
pub struct Image {
    pub src: String,
    pub alt: String,
}

fn image(tag: &str, src: Option<String>, alt: Option<String>) -> Option<Image> {
    let src = src.filter(|s| matches!(tag, "img" | "image") && !s.is_empty())?;
    Some(Image { src, alt: alt.unwrap_or_default() })
}

pub struct Node {
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub kind: Kind,
    /// One past the last node of this subtree; nodes are stored in document order.
    pub end: usize,
}

/// Elements and character data only: a position counts nothing else.
pub struct Dom {
    pub nodes: Vec<Node>,
    /// The language the chapter says it is in.
    pub lang: Option<String>,
}

pub fn utf16(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

impl Dom {
    pub fn parse(source: &str) -> Dom {
        let source = source.trim_start_matches('\u{feff}');
        Self::xhtml(source).unwrap_or_else(|| Self::html(source))
    }

    fn xhtml(source: &str) -> Option<Dom> {
        let text = resolve_entities(source);
        let options = roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        };
        let doc = roxmltree::Document::parse_with_options(&text, options).ok()?;
        doc.root_element().tag_name().namespace()?;
        let mut dom = Dom { nodes: Vec::new(), lang: None };
        let lang = |n: &roxmltree::Node| n.attribute((roxmltree::NS_XML_URI, "lang")).or(n.attribute("lang")).map(Into::into);
        dom.lang = doc.root_element().descendants().filter(|n| n.is_element()).take(3).find_map(|n| lang(&n));
        dom.add_xml(doc.root_element(), None);
        Some(dom)
    }

    fn html(source: &str) -> Dom {
        let doc = html5ever::parse_document(RcDom::default(), Default::default()).one(source);
        let mut dom = Dom { nodes: Vec::new(), lang: None };
        let root = doc.document.children.borrow().iter().find(|n| matches!(n.data, NodeData::Element { .. })).cloned();
        if let Some(root) = root {
            if let NodeData::Element { attrs, .. } = &root.data {
                dom.lang = attrs.borrow().iter().find(|a| matches!(&*a.name.local, "lang" | "xml:lang")).map(|a| a.value.to_string());
            }
            dom.add_html(&root, None);
        }
        dom
    }

    fn push(&mut self, parent: Option<usize>, kind: Kind) -> usize {
        let at = self.nodes.len();
        self.nodes.push(Node { parent, children: Vec::new(), kind, end: at + 1 });
        if let Some(parent) = parent {
            self.nodes[parent].children.push(at);
        }
        at
    }

    fn add_xml(&mut self, node: roxmltree::Node, parent: Option<usize>) {
        if node.is_text() {
            self.push(parent, Kind::Text(node.text().unwrap_or_default().into()));
        } else if node.is_element() {
            let tag = node.tag_name().name().to_lowercase();
            let src = node.attribute("src").or(node.attribute((XLINK, "href"))).or(node.attribute("href"));
            let at = self.push(
                parent,
                Kind::Element {
                    image: image(&tag, src.map(Into::into), node.attribute("alt").map(Into::into)),
                    tag,
                    id: node.attribute("id").filter(|id| !id.is_empty()).map(Into::into),
                },
            );
            for child in node.children() {
                self.add_xml(child, Some(at));
            }
            self.nodes[at].end = self.nodes.len();
        }
    }

    fn add_html(&mut self, node: &Handle, parent: Option<usize>) {
        match &node.data {
            NodeData::Text { contents } => {
                self.push(parent, Kind::Text(contents.borrow().to_string()));
            }
            NodeData::Element { name, attrs, .. } => {
                let attribute = |name: &str| attrs.borrow().iter().find(|a| &*a.name.local == name).map(|a| a.value.to_string());
                let (id, tag) = (attribute("id"), name.local.to_string());
                let src = attribute("src").or(attribute("href")).or(attribute("xlink:href"));
                let at = self.push(
                    parent,
                    Kind::Element { image: image(&tag, src, attribute("alt")), tag, id: id.filter(|id| !id.is_empty()) },
                );
                for child in node.children.borrow().iter() {
                    self.add_html(child, Some(at));
                }
                self.nodes[at].end = self.nodes.len();
            }
            _ => {}
        }
    }

    pub fn tag(&self, at: usize) -> Option<&str> {
        match &self.nodes[at].kind {
            Kind::Element { tag, .. } => Some(tag),
            Kind::Text(_) => None,
        }
    }

    pub fn id(&self, at: usize) -> Option<&str> {
        match &self.nodes[at].kind {
            Kind::Element { id, .. } => id.as_deref(),
            Kind::Text(_) => None,
        }
    }

    pub fn image(&self, at: usize) -> Option<&Image> {
        match &self.nodes[at].kind {
            Kind::Element { image, .. } => image.as_ref(),
            Kind::Text(_) => None,
        }
    }

    pub fn by_id(&self, id: &str) -> Option<usize> {
        (0..self.nodes.len()).find(|&at| self.id(at) == Some(id))
    }
}

/// Browsers know the named entities only behind a public XHTML doctype; elsewhere they are an XML error.
fn resolve_entities(source: &str) -> String {
    let Some(start) = source.find("<!DOCTYPE") else {
        return source.into();
    };
    let Some(length) = source[start..].find('>') else {
        return source.into();
    };
    let doctype = &source[start..start + length];
    if doctype.contains('[') {
        return source.into();
    }
    let (before, after) = (&source[..start], &source[start + length + 1..]);
    if !doctype.contains("//DTD XHTML") {
        return format!("{before}{after}");
    }
    let mut out = String::with_capacity(source.len());
    out.push_str(before);
    let mut rest = after;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let name = rest[1..].split_once(';').map(|(name, _)| name).filter(|n| n.len() < 32);
        let known = name
            .filter(|n| !matches!(*n, "amp" | "lt" | "gt" | "quot" | "apos"))
            .and_then(|n| html5ever::data::NAMED_ENTITIES.get(format!("{n};").as_str()));
        match (name, known) {
            (Some(name), Some(&(first, second))) => {
                out.extend([first, second].into_iter().filter(|&c| c != 0).filter_map(char::from_u32));
                rest = &rest[name.len() + 2..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}
