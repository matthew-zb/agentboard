//! One WebSocket connection (spec §6): hello, JSON calls (ordered / concurrent per rpc rule),
//! terminal frames, events and output from the hub's queue, ping every 15 s.
//! No app lock is held here when the hub is called (`register` / `unregister` / `note_input`
//! call the status listener).
//! One client's load is bounded (spec §13 T9): at most `ORDERED_MAX` ordered and
//! `CONCURRENT_QUEUE` concurrent calls waiting, `CONCURRENT_MAX` concurrent ones running; a call
//! beyond that is answered 「요청이 너무 많습니다」.
use super::hub::{Outgoing, Registration, Who, KICK_CODE, KICK_REASON, MAX_CLIENTS};
use super::inputlog::Kind::{Command, Input};
use super::rpc::{self, Kind};
use super::server::{session_ok, Ctx, IN_MAX, PING, WS_MAX};
use super::{auth, frames};
use crate::control::StateHost;
use axum::extract::ws::{CloseFrame, Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Extension;
use serde_json::{json, Value};
use std::sync::Arc;
use tokio::sync::{mpsc, Semaphore};

/// Ordered calls waiting per connection.
pub const ORDERED_MAX: usize = 256;
/// Concurrent calls running at once per connection …
pub const CONCURRENT_MAX: usize = 8;
/// … and waiting for a slot.
pub const CONCURRENT_QUEUE: usize = 256;
pub const TOO_MANY: &str = "요청이 너무 많습니다";
/// After the client's Close: how long the final read (which sends our Close reply) may take.
const CLOSE_WAIT: std::time::Duration = std::time::Duration::from_secs(2);
const GONE: &str = "원격 연결이 끊겼습니다";

/// A JSON call: (id, command, args).
type Job = (u32, String, Value);

/// The connection's two call queues (filled by `on_text`, drained by the worker tasks).
struct Queues {
    ordered: mpsc::Sender<Job>,
    concurrent: mpsc::Sender<Job>,
}

/// Queue a call without waiting; a full queue refuses it.
fn enqueue(tx: &mpsc::Sender<Job>, job: Job) -> Result<(), &'static str> {
    match tx.try_send(job) {
        Ok(()) => Ok(()),
        Err(mpsc::error::TrySendError::Full(_)) => Err(TOO_MANY),
        Err(mpsc::error::TrySendError::Closed(_)) => Err(GONE),
    }
}

/// `GET /ws`: session, then same-origin (CSWSH, spec §13 T4), then the client limit.
pub async fn upgrade<H: StateHost>(
    State(ctx): State<Arc<Ctx<H>>>,
    Extension(via): Extension<auth::Via>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    if !session_ok(&ctx, &headers, &via) {
        return (StatusCode::UNAUTHORIZED, "세션이 없습니다").into_response();
    }
    if !auth::origin_ok(&headers, &via, &ctx.settings) {
        return (StatusCode::FORBIDDEN, "허용되지 않은 출처입니다").into_response();
    }
    if ctx.hub.client_count() >= MAX_CLIENTS {
        return (StatusCode::SERVICE_UNAVAILABLE, "원격 접속이 너무 많습니다").into_response();
    }
    let who = via.who();
    ws.max_message_size(WS_MAX).max_frame_size(WS_MAX).on_upgrade(move |socket| run(ctx, who, socket))
}

fn close(code: u16, reason: &str) -> Message {
    Message::Close(Some(CloseFrame { code, reason: reason.into() }))
}

fn reply<H: StateHost>(ctx: &Ctx<H>, client: u64, call: u32, r: Result<Value, Value>) {
    let msg = match r {
        Ok(v) => json!({"t": "reply", "id": call, "ok": true, "value": v}),
        Err(e) => json!({"t": "reply", "id": call, "ok": false, "error": e}),
    };
    ctx.hub.send(client, Outgoing::Text(msg.to_string()));
}

fn with_state<H: StateHost, T>(ctx: &Ctx<H>, f: impl FnOnce(&crate::AppState) -> Result<T, String>) -> Result<T, Value> {
    match ctx.host.get() {
        Some(s) => f(s).map_err(Value::String),
        None => Err(json!("앱 상태가 아직 준비되지 않았습니다")),
    }
}

fn dispatch_blocking<H: StateHost>(ctx: &Ctx<H>, cmd: &str, args: &Value) -> Result<Value, Value> {
    match ctx.host.get() {
        Some(s) => rpc::dispatch(s, cmd, args),
        None => Err(json!("앱 상태가 아직 준비되지 않았습니다")),
    }
}

async fn run<H: StateHost>(ctx: Arc<Ctx<H>>, who: Who, mut socket: WebSocket) {
    let Ok(Registration { id, mut rx, kill }) = ctx.hub.register(who.clone()) else {
        let _ = socket.send(close(1013, "원격 접속이 너무 많습니다")).await;
        return;
    };
    // Ordered calls: one at a time, in arrival order (spec §6.2)
    let (otx, mut orx) = mpsc::channel::<Job>(ORDERED_MAX);
    let octx = ctx.clone();
    tokio::spawn(async move {
        while let Some((call, cmd, args)) = orx.recv().await {
            let c = octx.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let r = dispatch_blocking(&c, &cmd, &args);
                reply(&c, id, call, r);
            })
            .await;
        }
    });
    // Concurrent calls: each on its own blocking thread, at most CONCURRENT_MAX at once. The
    // permit is awaited here, in the worker, so the connection loop never waits for one.
    let (ctx_tx, mut crx) = mpsc::channel::<Job>(CONCURRENT_QUEUE);
    let cctx = ctx.clone();
    tokio::spawn(async move {
        let slots = Arc::new(Semaphore::new(CONCURRENT_MAX));
        while let Some((call, cmd, args)) = crx.recv().await {
            let Ok(permit) = slots.clone().acquire_owned().await else { break };
            let c = cctx.clone();
            tokio::task::spawn_blocking(move || {
                let r = dispatch_blocking(&c, &cmd, &args);
                reply(&c, id, call, r);
                drop(permit);
            });
        }
    });
    let queues = Queues { ordered: otx, concurrent: ctx_tx };
    let mut ping = tokio::time::interval(PING);
    ping.tick().await; // the first tick is immediate
    loop {
        tokio::select! {
            _ = kill.notified() => { let _ = socket.send(close(KICK_CODE, KICK_REASON)).await; break; }
            out = rx.recv() => match out {
                Some(Outgoing::Text(t)) => if socket.send(Message::Text(t.into())).await.is_err() { break },
                Some(Outgoing::Binary(b)) => if socket.send(Message::Binary(b.into())).await.is_err() { break },
                Some(Outgoing::Close(code, reason)) => { let _ = socket.send(close(code, &reason)).await; break; }
                None => break,
            },
            _ = ping.tick() => if socket.send(Message::Ping(Vec::new().into())).await.is_err() { break },
            msg = socket.recv() => match msg {
                Some(Ok(Message::Text(t))) => on_text(&ctx, id, &who, &queues, t.as_str()),
                Some(Ok(Message::Binary(b))) => if !on_binary(&ctx, id, &who, &b) { let _ = socket.send(close(1003, "잘못된 프레임입니다")).await; break },
                // The client closed. tungstenite has queued our Close reply (its state is now
                // "closed by peer", where `send` refuses to write); its next read flushes that
                // reply — so read once more (bounded) and the handshake completes (not 1006).
                Some(Ok(Message::Close(_))) => { let _ = tokio::time::timeout(CLOSE_WAIT, socket.recv()).await; break; }
                Some(Err(_)) | None => break,
                Some(Ok(_)) => {} // ping/pong
            },
        }
    }
    ctx.hub.unregister(id);
}

fn on_text<H: StateHost>(ctx: &Arc<Ctx<H>>, client: u64, who: &Who, queues: &Queues, text: &str) {
    let Ok(v) = serde_json::from_str::<Value>(text) else { return };
    if v["t"] != "call" {
        return;
    }
    let Some(call) = v["id"].as_u64().filter(|n| *n >= 1 && *n <= u32::MAX as u64).map(|n| n as u32) else { return };
    let Some(cmd) = v["cmd"].as_str().map(str::to_string) else {
        return reply(ctx, client, call, Err(json!("명령 이름이 없습니다")));
    };
    let args = v.get("args").cloned().unwrap_or_else(|| json!({}));
    let Some(rule) = rpc::lookup(&cmd) else {
        return reply(ctx, client, call, Err(json!(rpc::unknown_message(&cmd))));
    };
    if rule.kind == Kind::Deny {
        return reply(ctx, client, call, Err(json!(rpc::deny_message(&cmd))));
    }
    if rule.mutating {
        ctx.hub.note_input(who);
        // the command's name only — never its arguments (plan 261204 §4.5)
        ctx.hub.input_log().record(who.via, who.login.as_deref(), None, Command, Some(&cmd), || None);
    }
    if cmd == "remote_input_log" {
        // read-only, from the hub (not the app state): answered here
        return reply(ctx, client, call, Ok(serde_json::to_value(ctx.hub.input_log().recent()).expect("log serialize")));
    }
    match rule.kind {
        Kind::Terminal if cmd == "pty_attach" => {
            let r = match args["pane"].as_str() {
                Some(pane) => with_state(ctx, |s| ctx.hub.attach(&s.pty, client, pane, call)),
                None => Err(json!("인자가 잘못되었습니다: pane")),
            };
            if let Err(e) = r {
                reply(ctx, client, call, Err(e)); // success = pty-size + SNAP already queued
            }
        }
        Kind::Terminal => reply(ctx, client, call, Err(json!("터미널 입력은 바이너리 프레임으로 보냅니다"))),
        Kind::Ordered | Kind::Concurrent => {
            let q = if rule.kind == Kind::Ordered { &queues.ordered } else { &queues.concurrent };
            if let Err(e) = enqueue(q, (call, cmd, args)) {
                reply(ctx, client, call, Err(json!(e)));
            }
        }
        Kind::Deny => unreachable!(),
    }
}

/// IN / RAW in arrival order, inline (queue pushes never block). false = close the connection.
fn on_binary<H: StateHost>(ctx: &Arc<Ctx<H>>, client: u64, who: &Who, buf: &[u8]) -> bool {
    let Ok(f) = frames::decode(buf) else { return false };
    let Some(call) = f.call else { return false };
    let r = match f.kind {
        frames::IN if f.body.len() > IN_MAX => Err(json!(format!("입력이 너무 깁니다: {}바이트(최대 {IN_MAX})", f.body.len()))),
        frames::IN if std::str::from_utf8(&f.body).is_err() => Err(json!("입력이 UTF-8 이 아닙니다")),
        frames::IN => {
            ctx.hub.note_input(who);
            with_state(ctx, |s| {
                crate::write_user(s, &f.pane, &f.body)?;
                // when, where and from whom — never the bytes (plan 261204 §4.5)
                ctx.hub.input_log().record(who.via, who.login.as_deref(), Some(&f.pane), Input, None, || crate::pane_label(s, &f.pane));
                Ok(())
            })
        }
        frames::RAW => with_state(ctx, |s| crate::write_raw(s, &f.pane, &f.body)),
        _ => return false, // OUT / SNAP never come from a client
    };
    reply(ctx, client, call, r.map(|()| Value::Null));
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn per_connection_limits() {
        assert_eq!((ORDERED_MAX, CONCURRENT_MAX, CONCURRENT_QUEUE), (256, 8, 256));
    }

    #[test]
    fn a_full_queue_refuses_the_call() {
        let (tx, rx) = mpsc::channel::<Job>(ORDERED_MAX);
        for i in 0..ORDERED_MAX {
            assert_eq!(enqueue(&tx, (i as u32 + 1, "ws_snapshot".into(), Value::Null)), Ok(()));
        }
        assert_eq!(enqueue(&tx, (999, "ws_snapshot".into(), Value::Null)), Err(TOO_MANY));
        drop(rx);
        assert_eq!(enqueue(&tx, (1000, "ws_snapshot".into(), Value::Null)), Err(GONE));
    }
}
