//! Private, single-use data channel. The caller must send the ticket through its
//! inherited control pipe, never through the plugin, argv, environment or logs.
use crate::{Invocation, failure};
use base64::{Engine, engine::general_purpose::STANDARD};
use coda_contracts::{HostCall, HostCancel, HostId, HostReply};
use futures_util::{
    SinkExt, StreamExt,
    future::{AbortHandle, Abortable},
    stream::FuturesUnordered,
};
use ring::{
    hmac,
    rand::{SecureRandom, SystemRandom},
};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::{HashMap, HashSet},
    io,
    net::Ipv4Addr,
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpStream},
    time::timeout,
};
use tokio_util::codec::{Framed, LinesCodec, LinesCodecError};

type Channel = Framed<TcpStream, LinesCodec>;

#[derive(Serialize)]
pub struct Ticket {
    port: u16,
    secret: String,
}

pub struct PendingSocket {
    listener: TcpListener,
    key: hmac::Key,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "Invalid host frame")
}

fn random() -> io::Result<[u8; 32]> {
    let mut bytes = [0; 32];
    SystemRandom::new()
        .fill(&mut bytes)
        .map_err(|_| io::Error::other("Random source unavailable"))?;
    Ok(bytes)
}

impl PendingSocket {
    pub async fn open() -> io::Result<(Self, Ticket)> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let secret = random()?;
        let ticket = Ticket {
            port: listener.local_addr()?.port(),
            secret: STANDARD.encode(secret),
        };
        Ok((
            Self {
                listener,
                key: hmac::Key::new(hmac::HMAC_SHA256, &secret),
            },
            ticket,
        ))
    }

    /// Own this future until the invocation ends; dropping it revokes the listener,
    /// connection and all in-flight work. No detached per-call tasks.
    pub async fn serve(self, host: Invocation) -> io::Result<()> {
        let PendingSocket { listener, key } = self;
        let mut wire = timeout(Duration::from_secs(10), async {
            loop {
                let (socket, _) = listener.accept().await?;
                let mut wire = Framed::new(socket, LinesCodec::new_with_max_length(128 * 1024));
                if timeout(Duration::from_secs(1), authenticate(&mut wire, &key))
                    .await
                    .is_ok_and(|r| r.is_ok())
                {
                    return Ok::<_, io::Error>(wire);
                }
            }
        })
        .await??;
        drop(listener);
        timeout(Duration::from_secs(120), dispatch(&mut wire, &host)).await?
    }
}

async fn line(wire: &mut Channel) -> io::Result<String> {
    wire.next()
        .await
        .ok_or_else(invalid)?
        .map_err(|_| invalid())
}

async fn send(wire: &mut Channel, data: String) -> io::Result<()> {
    timeout(Duration::from_secs(2), wire.send(data))
        .await?
        .map_err(|e: LinesCodecError| io::Error::other(e))
}

async fn authenticate(wire: &mut Channel, key: &hmac::Key) -> io::Result<()> {
    let client: [u8; 32] = STANDARD
        .decode(line(wire).await?)
        .ok()
        .and_then(|v| v.try_into().ok())
        .ok_or_else(invalid)?;
    let server = random()?;
    let mut challenge = [0u8; 65];
    challenge[0] = 1;
    challenge[1..33].copy_from_slice(&client);
    challenge[33..].copy_from_slice(&server);
    let tag = hmac::sign(key, &challenge);
    send(
        wire,
        format!("{}.{}", STANDARD.encode(server), STANDARD.encode(tag)),
    )
    .await?;
    challenge[0] = 2;
    let proof = STANDARD.decode(line(wire).await?).map_err(|_| invalid())?;
    hmac::verify(key, &challenge, &proof).map_err(|_| invalid())
}

async fn dispatch(wire: &mut Channel, host: &Invocation) -> io::Result<()> {
    send(wire, "ready".to_owned()).await?;
    let mut running = FuturesUnordered::new();
    let mut pending = HashMap::<HostId, AbortHandle>::new();
    let mut seen = HashSet::new();
    loop {
        tokio::select! {
            next = wire.next() => {
                let Some(frame) = next else { return Ok(()); };
                let value: Value = serde_json::from_str(&frame.map_err(|_| invalid())?).map_err(|_| invalid())?;
                if value["version"].as_u64() != Some(1) { return Err(invalid()); }
                let id = value["id"].as_str().filter(|s| s.encode_utf16().count() <= 256)
                    .and_then(|s| HostId::try_from(s).ok()).ok_or_else(invalid)?;
                if value.get("method").is_none() {
                    let cancel: HostCancel = serde_json::from_value(value).map_err(|_| invalid())?;
                    if let Some(handle) = pending.get(&cancel.id) { handle.abort(); }
                    continue;
                }
                if seen.len() >= 256 || !seen.insert(id.clone()) { return Err(invalid()); }
                // serde Option accepts explicit null; the C1 optional fields do not.
                let input = &value["input"];
                if value["method"] == "fetch" && ["credential","body"].iter().any(|k| input.get(k).is_some_and(Value::is_null)) {
                    return Err(invalid());
                }
                let call: HostCall = serde_json::from_value(value).map_err(|_| invalid())?;
                if pending.len() >= 4 {
                    let reply = HostReply::Error {version:1,id,error:failure(429,"BUSY","Too many calls")};
                    send(wire, serde_json::to_string(&reply)?).await?;
                    continue;
                }
                let (handle, registration) = AbortHandle::new_pair();
                pending.insert(id.clone(), handle);
                running.push(async move {
                    let result = Abortable::new(host.call(call), registration).await
                        .unwrap_or_else(|_| Err(failure(409, "CANCELLED", "Call cancelled")));
                    (id, result)
                });
            }
            Some((id, result)) = running.next(), if !running.is_empty() => {
                pending.remove(&id);
                let reply = match result {
                    Ok(out) => {
                        if let Some(event) = out.event { send(wire, serde_json::to_string(&event)?).await?; }
                        HostReply::Ok { version:1, id, output:out.value }
                    }
                    Err(error) => HostReply::Error { version:1, id, error },
                };
                send(wire, serde_json::to_string(&reply)?).await?;
            }
        }
    }
}
