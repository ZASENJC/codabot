//! Private inherited control pipe. One supervisor belongs to exactly one trusted Bun child.
use crate::{Invocation, fetch, socket::PendingSocket};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use coda_contracts::{HostCapabilities, HttpsOrigin};
use ring::rand::{SecureRandom, SystemRandom};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{Arc, OnceLock},
};
use tokio::task::JoinHandle;

struct Session {
    task: JoinHandle<()>,
    extra: Arc<OnceLock<String>>,
    mayAsk: bool,
    challenge: Option<(String, String)>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[derive(Default)]
pub struct Supervisor {
    sessions: HashMap<String, Session>,
}

impl Supervisor {
    pub async fn handle(&mut self, frame: &Value) -> Value {
        let id = frame["id"].as_str().filter(|s| s.len() <= 64).unwrap_or("");
        let value = if id.is_empty() {
            None
        } else {
            self.dispatch(frame).await
        };
        json!({"type":"pluginHost","id":id,"ok":value.is_some(),"value":value})
    }

    async fn dispatch(&mut self, f: &Value) -> Option<Value> {
        if f["type"] != "pluginHost" {
            return None;
        }
        let session = f["session"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 64)?;
        self.sessions.retain(|_, s| !s.task.is_finished());
        match f["op"].as_str()? {
            "open" => {
                if self.sessions.len() >= 16
                    || self.sessions.contains_key(session)
                    || f["restricted"] != false
                {
                    return None;
                }
                let declared: HostCapabilities =
                    serde_json::from_value(f["declared"].clone()).ok()?;
                // D1b has no stored owner origin grants. A manifest is never a network grant.
                let policy = HostCapabilities {
                    log: Some(true),
                    events: Some(true),
                    ..Default::default()
                };
                let invocation = Invocation::new(&declared, &policy);
                let extra = invocation.extra.clone();
                let mayAsk = f["ownerCard"] == true
                    && declared
                        .network
                        .is_some_and(|n| n.request_origin == Some(true));
                let (socket, ticket) = PendingSocket::open().await.ok()?;
                let task = tokio::spawn(async move {
                    let _ = socket.serve(invocation).await;
                });
                self.sessions.insert(
                    session.into(),
                    Session {
                        task,
                        extra,
                        mayAsk,
                        challenge: None,
                    },
                );
                Some(json!(ticket))
            }
            "challenge" => {
                let s = self.sessions.get_mut(session)?;
                let origin = f["origin"].as_str()?;
                if !s.mayAsk
                    || origin.len() > 2048
                    || HttpsOrigin::try_from(origin).is_err()
                    || !fetch::validOrigin(origin)
                {
                    return None;
                }
                s.mayAsk = false;
                let mut bytes = [0; 32];
                SystemRandom::new().fill(&mut bytes).ok()?;
                let nonce = URL_SAFE_NO_PAD.encode(bytes);
                s.challenge = Some((origin.into(), nonce.clone()));
                Some(json!({"origin":origin,"nonce":nonce}))
            }
            "answer" => {
                let s = self.sessions.get_mut(session)?;
                let (origin, nonce) = s.challenge.take()?;
                if f["nonce"] != nonce || f["origin"] != origin || f["allowed"] != true {
                    return None;
                }
                s.extra.set(origin).ok()?;
                Some(Value::Null)
            }
            "close" => {
                self.sessions.remove(session);
                Some(Value::Null)
            }
            _ => None,
        }
    }
}
