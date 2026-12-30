//! Requests to BookOrbit and to the phone's storage, with failures a person can read.

use crate::flow::Host;
use base64::prelude::*;
use exact_data::storage;
use exact_runner::{FailureKind, Outcome, Request};
use serde::de::DeserializeOwned;
use serde_json::{json, Value as Json};

const TIMEOUT_MS: u32 = 15_000;
const MAX_REPLY: u32 = 32 << 20;

#[derive(Debug, Clone, PartialEq)]
pub enum Fault {
    Unreachable,
    Status(u16),
    Reply,
    Storage(String),
    NotConnected,
    /// The key may read but not write.
    ReadOnly,
    /// Such a key, offered for connecting.
    KeyWithoutWriting,
}

impl std::fmt::Display for Fault {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Fault::Unreachable => f.write_str("BookOrbit ist nicht erreichbar."),
            Fault::Status(401) => f.write_str("BookOrbit akzeptiert den API-Key nicht."),
            Fault::Status(403) => f.write_str("Der API-Key hat dafür keine Berechtigung."),
            Fault::Status(404) => f.write_str("BookOrbit findet das nicht."),
            Fault::Status(status) => write!(f, "BookOrbit meldet Fehler {status}."),
            Fault::Reply => f.write_str("BookOrbit antwortet in einem unbekannten Format."),
            Fault::Storage(why) => write!(f, "Der Speicher meldet: {why}"),
            Fault::ReadOnly => f.write_str("Dein API-Schlüssel darf nur lesen. Dein Lesestand bleibt auf dem iPhone."),
            Fault::KeyWithoutWriting => f.write_str("Dieser Schlüssel darf nur lesen. Leg in BookOrbit einen mit Schreibrecht an."),
            Fault::NotConnected => f.write_str("Die App ist nicht mit BookOrbit verbunden."),
        }
    }
}

impl Fault {
    /// Asking again later cannot help: the server refuses this very write.
    pub fn is_final(&self) -> bool {
        matches!(self, Fault::Status(400 | 404 | 409 | 410 | 422))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Server {
    pub url: String,
    pub key: String,
}

impl Server {
    /// What a person types as an address, as an origin and path without a trailing slash.
    pub fn address(typed: &str) -> String {
        let typed = typed.trim().trim_end_matches('/');
        let typed = typed.strip_suffix("/api/v1").unwrap_or(typed).trim_end_matches('/');
        if typed.contains("://") || typed.is_empty() {
            typed.into()
        } else {
            format!("https://{typed}")
        }
    }

    pub fn host(&self) -> &str {
        self.url.split_once("://").map_or(self.url.as_str(), |(_, host)| host)
    }

    fn request(&self, method: &str, path: &str, body: Option<Json>) -> Request {
        let url = format!("{}/api/v1{path}", self.url);
        let mut request = match body {
            Some(body) => Request::post_json(&url, &body.to_string()),
            None => Request::get(&url),
        };
        request.method = method.into();
        // A redirect would carry the key to another address.
        request.redirect = exact_runner::Redirect::Error;
        request.header("X-Api-Key", &self.key).timeout(TIMEOUT_MS).independent_http(MAX_REPLY)
    }

    pub async fn bytes(&self, host: &Host, method: &str, path: &str, body: Option<Json>) -> Result<Vec<u8>, Fault> {
        match host.run(self.request(method, path, body)).await {
            Outcome::Response(reply) if (200..300).contains(&reply.status) => Ok(reply.body),
            Outcome::Response(reply) => Err(Fault::Status(reply.status)),
            Outcome::Failed { kind: FailureKind::Network | FailureKind::Timeout, .. } => Err(Fault::Unreachable),
            Outcome::Failed { message, .. } => Err(Fault::Storage(message)),
            _ => Err(Fault::Reply),
        }
    }

    /// Downloads to a file of the app.
    pub async fn save(&self, host: &Host, path: &str, file: &str) -> Result<(), Fault> {
        match host.run(self.request("GET", path, None).body_to(file)).await {
            Outcome::Response(reply) if reply.body_written().is_some() => Ok(()),
            Outcome::Response(reply) => Err(Fault::Status(reply.status)),
            Outcome::Failed { kind: FailureKind::Network | FailureKind::Timeout, .. } => Err(Fault::Unreachable),
            Outcome::Failed { message, .. } => Err(Fault::Storage(message)),
            _ => Err(Fault::Reply),
        }
    }

    pub async fn json<T: DeserializeOwned>(
        &self,
        host: &Host,
        method: &str,
        path: &str,
        body: Option<Json>,
    ) -> Result<T, Fault> {
        serde_json::from_slice(&self.bytes(host, method, path, body).await?).map_err(|_| Fault::Reply)
    }
}

pub fn encode_path(path: &str) -> String {
    let mut out = String::new();
    for byte in path.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

async fn disk(host: &Host, op: &str, args: Json) -> Result<Json, Fault> {
    storage::response(host.run(storage::request(op, args)).await).map_err(Fault::Storage)
}

/// `None` when there is no such file.
pub async fn read(host: &Host, path: &str) -> Option<Vec<u8>> {
    let reply = disk(host, "fs.readFile", json!({ "path": path })).await.ok()?;
    BASE64_STANDARD.decode(reply["base64"].as_str()?).ok()
}

pub async fn write(host: &Host, path: &str, text: &str) -> Result<(), Fault> {
    disk(host, "fs.atomicWriteFile", json!({ "path": path, "text": text })).await.map(drop)
}

pub async fn make_folder(host: &Host, path: &str) -> Result<(), Fault> {
    disk(host, "fs.mkdir", json!({ "path": path })).await.map(drop)
}

/// Nothing to remove is as good as removed.
pub async fn remove_folder(host: &Host, path: &str) {
    for name in list(host, path).await {
        let _ = disk(host, "fs.rm", json!({ "path": format!("{path}/{name}") })).await;
    }
    let _ = disk(host, "fs.rm", json!({ "path": path })).await;
}

pub async fn list(host: &Host, path: &str) -> Vec<String> {
    let reply = disk(host, "fs.readdir", json!({ "path": path })).await.unwrap_or_default();
    let names = reply.as_array().cloned().unwrap_or_default();
    names.iter().filter_map(|n| n.as_str().map(Into::into)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_as_people_type_them() {
        assert_eq!(Server::address(" books.example.org/ "), "https://books.example.org");
        assert_eq!(Server::address("http://localhost:3917/api/v1/"), "http://localhost:3917");
        assert_eq!(encode_path("OEBPS/Kapitel 1&ä.xhtml"), "OEBPS/Kapitel%201%26%C3%A4.xhtml");
    }
}
