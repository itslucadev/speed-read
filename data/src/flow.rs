//! Lets a source be written as one `async fn` although Exact hands work out and back one request at a time.

use exact_runner::{DataError, Outcome, Request, Value};
use std::cell::RefCell;
use std::future::{poll_fn, Future};
use std::pin::Pin;
use std::rc::Rc;
use std::task::{Context, Poll, Waker};

#[derive(Default)]
struct Slot {
    request: Option<Request>,
    outcome: Option<Outcome>,
}

#[derive(Clone, Default)]
pub struct Host(Rc<RefCell<Slot>>);

impl Host {
    pub async fn run(&self, request: Request) -> Outcome {
        self.0.borrow_mut().request = Some(request);
        poll_fn(|_| match self.0.borrow_mut().outcome.take() {
            Some(outcome) => Poll::Ready(outcome),
            None => Poll::Pending,
        })
        .await
    }
}

type Answer = Result<Value, DataError>;

pub struct Flow {
    host: Host,
    work: Pin<Box<dyn Future<Output = Answer>>>,
}

pub enum Turn {
    Done(Answer),
    Ask(Box<Request>),
}

impl Flow {
    pub fn new<F: Future<Output = Answer> + 'static>(start: impl FnOnce(Host) -> F) -> Flow {
        let host = Host::default();
        Flow { work: Box::pin(start(host.clone())), host }
    }

    pub fn resume(&mut self, outcome: Option<Outcome>) -> Turn {
        self.host.0.borrow_mut().outcome = outcome;
        match self.work.as_mut().poll(&mut Context::from_waker(Waker::noop())) {
            Poll::Ready(answer) => Turn::Done(answer),
            Poll::Pending => match self.host.0.borrow_mut().request.take() {
                Some(request) => Turn::Ask(Box::new(request)),
                None => Turn::Done(Err(DataError::Unavailable("the source waits for nothing".into()))),
            },
        }
    }
}
