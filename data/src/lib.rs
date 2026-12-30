//! Speed Read's data: BookOrbit's books on the phone, word by word (docs/reference.md, "Rust data sources").

mod app;
mod chapter;
mod dom;
mod figure;
mod flow;
mod model;
mod position;
mod server;
mod token;

use app::{reply, App, State};
use exact_runner::{Answer, DataError, DataSource, Outcome, Store, Value};
use flow::{Flow, Turn};
use server::Server;
use shapes::*;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

#[allow(dead_code, clippy::all)]
mod shapes {
    include!(concat!(env!("OUT_DIR"), "/shapes.rs"));
}

const URL: &str = "bookorbit.url";
const KEY: &str = "bookorbit.key";

/// The app's data source.
#[derive(Default)]
pub struct SpeedRead {
    state: Rc<RefCell<State>>,
    flows: HashMap<String, Flow>,
}

struct Args<'a>(&'a str, &'a [Value]);

impl Args<'_> {
    fn text(&self, at: usize) -> Result<String, DataError> {
        self.1.get(at).and_then(Value::as_str).map(Into::into).ok_or_else(|| DataError::BadArguments(self.0.into()))
    }

    fn number(&self, at: usize) -> Result<f64, DataError> {
        match self.1.get(at) {
            Some(Value::Number(n)) => Ok(*n),
            _ => Err(DataError::BadArguments(self.0.into())),
        }
    }

    /// Books and libraries are named by text in the view.
    fn book(&self) -> Result<u64, DataError> {
        Ok(self.text(0)?.parse().unwrap_or(0))
    }

    fn place(&self) -> Result<(usize, usize), DataError> {
        Ok((self.number(1)? as usize, self.number(2)? as usize))
    }
}

fn unavailable(fault: server::Fault) -> DataError {
    DataError::Unavailable(fault.to_string())
}

impl SpeedRead {
    fn start(&self, source: &str, args: &[Value]) -> Result<Flow, DataError> {
        let a = Args(source, args);
        let state = self.state.clone();
        macro_rules! flow {
            (|$app:ident| $work:expr) => {
                Ok(Flow::new(move |host| async move {
                    let $app = App { host, state };
                    $work
                }))
            };
        }
        match source {
            "connect" => {
                let (url, key) = (a.text(0)?, a.text(1)?);
                flow!(|app| Ok(reply(app.connect(&url, &key).await).to_value()))
            }
            "changeKey" => {
                let key = a.text(0)?;
                flow!(|app| Ok(reply(app.change_key(&key).await).to_value()))
            }
            "disconnect" => flow!(|app| Ok(reply(app.disconnect().await).to_value())),
            "shelf" => {
                let (library, query, kind, limit) = (a.book()?, a.text(1)?, a.text(2)?, a.number(3)? as usize);
                flow!(|app| Ok(app.shelf(library, &query, &kind, limit).await.to_value()))
            }
            "book" => {
                let id = a.book()?;
                flow!(|app| Ok(app.detail(id).await.into_iter().collect::<Vec<_>>().to_value()))
            }
            "sync" => flow!(|app| Ok(reply(app.sync().await).to_value())),
            "fetchCovers" => {
                let (library, query, kind, limit) = (a.book()?, a.text(1)?, a.text(2)?, a.number(3)? as usize);
                flow!(|app| Ok(More { more: app.fetch_covers(library, &query, &kind, limit).await.unwrap_or(false) }.to_value()))
            }
            "fetchArt" => {
                let id = a.book()?;
                flow!(|app| Ok(reply(app.fetch_art(id).await).to_value()))
            }
            "wave" => {
                let (id, (section, chunk)) = (a.book()?, a.place()?);
                flow!(|app| Ok(app.wave(id, section, chunk).await.map_err(unavailable)?.to_value()))
            }
            "fetchNext" => {
                let id = a.book()?;
                flow!(|app| Ok(match app.fetch_next(id).await {
                    Ok((done, total)) => Fetched { book: id.to_string(), error: String::new(), done: done as f64, total: total as f64 },
                    Err(fault) => Fetched { book: id.to_string(), error: fault.to_string(), done: 0.0, total: 0.0 },
                }
                .to_value()))
            }
            "seek" => {
                let (id, place, how, href) = (a.book()?, a.place()?, a.text(3)?, a.text(4)?);
                flow!(|app| Ok(app
                    .seek(id, place, &how, &href)
                    .await
                    .unwrap_or_else(|fault| Page {
                        ok: false,
                        error: fault.to_string(),
                        book: id.to_string(),
                        title: String::new(),
                        words: Vec::new(),
                        last: false,
                        tail: Vec::new(),
                    })
                    .to_value()))
            }
            "passage" => {
                let (id, (section, index)) = (a.book()?, a.place()?);
                flow!(|app| Ok(app.passage(id, section, index).await.map_err(unavailable)?.to_value()))
            }
            "contents" => {
                let id = a.book()?;
                flow!(|app| Ok(app.contents(id).await.map_err(unavailable)?.to_value()))
            }
            "savePosition" => {
                let (id, place) = (a.book()?, a.place()?);
                let (now, started, active, from) = (a.number(3)?, a.number(4)?, a.number(5)?, a.number(6)?);
                flow!(|app| {
                    let saved = app.save(id, place, now as u64, started as u64, active as u64, from).await;
                    Ok(reply(saved).to_value())
                })
            }
            "finish" => flow!(|app| Ok(reply(app.finish().await).to_value())),
            _ => Err(DataError::UnknownSource(source.into())),
        }
    }

    fn turn(&mut self, store: &mut Store, name: String, mut flow: Flow, outcome: Option<Outcome>) -> Result<Answer, DataError> {
        let turn = flow.resume(outcome);
        let keep = self.state.borrow_mut().keep.take();
        if let Some(server) = keep {
            let kept = match server {
                Some(server) => store.set(URL, &server.url).and_then(|()| store.set(KEY, &server.key)),
                None => store.forget(URL).and_then(|()| store.forget(KEY)),
            };
            kept.map_err(|e| DataError::Unavailable(format!("{e:?}")))?;
        }
        match turn {
            Turn::Done(answer) => answer.map(Answer::Now),
            Turn::Ask(request) => {
                self.flows.insert(name, flow);
                Ok(Answer::Later(*request))
            }
        }
    }
}

fn name(source: &str, args: &[Value]) -> String {
    format!("{source}{args:?}")
}

impl DataSource for SpeedRead {
    fn grants(&self) -> &str {
        concat!(
            "net.fetch https:\n",
            // A BookOrbit on this Mac, for the simulator.
            "net.fetch http://localhost:3917\n",
            "fs.read app:/data\nfs.write app:/data\n",
            "secret.keep bookorbit.url\nsecret.keep bookorbit.key",
        )
    }

    fn query(&mut self, source: &str, _: &[Value]) -> Result<Value, DataError> {
        Err(DataError::Unavailable(format!("{source} is asked at run time")))
    }

    fn answer(&mut self, store: &mut Store, source: &str, args: &[Value]) -> Result<Answer, DataError> {
        if self.state.borrow().server.is_none() {
            if let (Some(url), Some(key)) = (store.get(URL), store.get(KEY)) {
                self.state.borrow_mut().server = Some(Server { url: url.into(), key: key.into() });
            }
        }
        if source == "status" {
            let state = self.state.borrow();
            let host = state.server.as_ref().map(|s| s.host().to_string());
            return Ok(Answer::Now(
                Status { ready: true, connected: host.is_some(), host: host.unwrap_or_default() }.to_value(),
            ));
        }
        let flow = self.start(source, args)?;
        self.turn(store, name(source, args), flow, None)
    }

    fn parse(&mut self, store: &mut Store, source: &str, args: &[Value], outcome: Outcome) -> Result<Answer, DataError> {
        let name = name(source, args);
        let flow = self.flows.remove(&name).ok_or_else(|| DataError::Unavailable(format!("{source}: nothing waits")))?;
        self.turn(store, name, flow, Some(outcome))
    }
}
