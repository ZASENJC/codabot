//! Shared strict C1 request decoding and call dispatch for socket and embedded hosts.
use crate::{Invocation, Output, failure};
use coda_contracts::{HostCall, HostCancel, HostEvent, HostFailure, HostId, HostReply};
use futures_util::{
    StreamExt,
    future::{AbortHandle, Abortable},
    stream::FuturesUnordered,
};
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    future::Future,
    io,
    pin::Pin,
};

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Invalid host frame")
}

pub enum Request {
    Call { id: HostId, call: HostCall },
    Cancel(HostId),
}

pub struct DispatchResult {
    pub event: Option<HostEvent>,
    pub reply: HostReply,
}

type CallFuture<'a> =
    Pin<Box<dyn Future<Output = (HostId, Result<Output, HostFailure>)> + Send + 'a>>;

pub struct Dispatcher<'a> {
    host: &'a Invocation,
    running: FuturesUnordered<CallFuture<'a>>,
    pending: HashMap<HostId, AbortHandle>,
    seen: HashSet<HostId>,
}

pub fn decode(value: Value, seen: &mut HashSet<HostId>) -> io::Result<Request> {
    if value["version"].as_u64() != Some(1) {
        return Err(invalid());
    }
    let id = value["id"]
        .as_str()
        .filter(|s| s.encode_utf16().count() <= 256)
        .and_then(|s| HostId::try_from(s).ok())
        .ok_or_else(invalid)?;
    if value.get("method").is_none() {
        let cancel: HostCancel = serde_json::from_value(value).map_err(|_| invalid())?;
        return Ok(Request::Cancel(cancel.id));
    }
    if seen.len() >= 256 || !seen.insert(id.clone()) {
        return Err(invalid());
    }
    // serde Option accepts explicit null; the C1 optional fields do not.
    let input = &value["input"];
    if matches!(value["method"].as_str(), Some("fetch" | "fetch.stream"))
        && ["credential", "body"]
            .iter()
            .any(|key| input.get(key).is_some_and(Value::is_null))
    {
        return Err(invalid());
    }
    if value["method"] == "socket.open" && input.get("credential").is_some_and(Value::is_null) {
        return Err(invalid());
    }
    let call = serde_json::from_value(value).map_err(|_| invalid())?;
    Ok(Request::Call { id, call })
}

impl<'a> Dispatcher<'a> {
    pub fn new(host: &'a Invocation) -> Self {
        Self {
            host,
            running: FuturesUnordered::new(),
            pending: HashMap::new(),
            seen: HashSet::new(),
        }
    }

    pub fn submit(&mut self, value: Value) -> io::Result<Option<HostReply>> {
        let (id, call) = match decode(value, &mut self.seen)? {
            Request::Cancel(id) => {
                self.cancel(&id);
                return Ok(None);
            }
            Request::Call { id, call } => (id, call),
        };
        if self.pending.len() >= 4 {
            return Ok(Some(HostReply::Error {
                version: 1,
                id,
                error: failure(429, "BUSY", "Too many calls"),
            }));
        }
        let (handle, registration) = AbortHandle::new_pair();
        self.pending.insert(id.clone(), handle);
        let host = self.host;
        self.running.push(Box::pin(async move {
            let result = Abortable::new(host.call(call), registration)
                .await
                .unwrap_or_else(|_| Err(failure(409, "CANCELLED", "Call cancelled")));
            (id, result)
        }));
        Ok(None)
    }

    pub fn cancel(&self, id: &HostId) {
        if let Some(handle) = self.pending.get(id) {
            handle.abort();
        }
    }

    pub fn isEmpty(&self) -> bool {
        self.running.is_empty()
    }

    pub fn pendingCount(&self) -> usize {
        self.pending.len()
    }

    pub async fn next(&mut self) -> Option<DispatchResult> {
        let (id, result) = self.running.next().await?;
        self.pending.remove(&id);
        let (event, reply) = match result {
            Ok(out) => (
                out.event,
                HostReply::Ok {
                    version: 1,
                    id,
                    output: out.value,
                },
            ),
            Err(error) => (
                None,
                HostReply::Error {
                    version: 1,
                    id,
                    error,
                },
            ),
        };
        Some(DispatchResult { event, reply })
    }
}
