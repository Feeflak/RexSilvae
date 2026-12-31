//! Connection to the server. Native: tungstenite on a background thread.
//! Browser (wasm32): the page's WebSocket API. Both feed the same channel.

use std::sync::Mutex;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};

use bevy::prelude::*;
use rexsilvae_shared::protocol::{ClientMessage, ServerMessage};

pub enum NetEvent {
    Message(Box<ServerMessage>),
    Disconnected(String),
}

#[derive(Resource, Default)]
pub struct Net {
    tx: Option<Sender<ClientMessage>>,
    rx: Option<Mutex<Receiver<NetEvent>>>,
    pub connected: bool,
}

/// Leaving replaces the `Net` resource; the socket must not outlive it, or the
/// server keeps the seat occupied.
impl Drop for Net {
    fn drop(&mut self) {
        if self.tx.is_some() {
            backend::close();
        }
    }
}

impl Net {
    pub fn connect(&mut self, server: &str, lobby: &str, name: &str) {
        let (out_tx, out_rx) = channel::<ClientMessage>();
        let (in_tx, in_rx) = channel::<NetEvent>();
        let url = format!("ws://{}/ws?lobby={}&name={}", server.trim(), encode(lobby.trim()), encode(name.trim()));
        backend::start(url, out_rx, in_tx);
        self.tx = Some(out_tx);
        self.rx = Some(Mutex::new(in_rx));
        self.connected = true;
    }

    pub fn send(&self, msg: ClientMessage) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(msg);
            backend::flush();
        }
    }

    pub fn drain(&mut self) -> Vec<NetEvent> {
        backend::flush();
        let mut out = Vec::new();
        if let Some(rx) = &self.rx {
            let rx = rx.lock().unwrap();
            loop {
                match rx.try_recv() {
                    Ok(e) => out.push(e),
                    Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => break,
                }
            }
        }
        if out.iter().any(|e| matches!(e, NetEvent::Disconnected(_))) {
            self.tx = None;
            self.rx = None;
            self.connected = false;
        }
        out
    }
}

fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(not(target_arch = "wasm32"))]
mod backend {
    use std::net::TcpStream;
    use std::sync::mpsc::{Receiver, Sender, TryRecvError};
    use std::time::Duration;

    use rexsilvae_shared::protocol::{ClientMessage, ServerMessage};
    use tungstenite::stream::MaybeTlsStream;
    use tungstenite::{Message, WebSocket};

    use super::NetEvent;

    pub fn flush() {}

    /// Dropping the outgoing channel makes the thread close the socket.
    pub fn close() {}

    pub fn start(url: String, out_rx: Receiver<ClientMessage>, in_tx: Sender<NetEvent>) {
        std::thread::spawn(move || run(url, out_rx, in_tx));
    }

    fn would_block(e: &tungstenite::Error) -> bool {
        matches!(e, tungstenite::Error::Io(io) if io.kind() == std::io::ErrorKind::WouldBlock)
    }

    fn run(url: String, out_rx: Receiver<ClientMessage>, in_tx: Sender<NetEvent>) {
        let mut ws: WebSocket<MaybeTlsStream<TcpStream>> = match tungstenite::connect(&url) {
            Ok((ws, _)) => ws,
            Err(e) => {
                let _ = in_tx.send(NetEvent::Disconnected(format!("could not connect: {e}")));
                return;
            }
        };
        if let MaybeTlsStream::Plain(s) = ws.get_mut() {
            let _ = s.set_nonblocking(true);
            let _ = s.set_nodelay(true);
        }
        let mut last_ping = std::time::Instant::now();
        loop {
            loop {
                match out_rx.try_recv() {
                    Ok(msg) => {
                        let text = serde_json::to_string(&msg).unwrap_or_default();
                        if let Err(e) = ws.write(Message::text(text)) {
                            if !would_block(&e) {
                                let _ = in_tx.send(NetEvent::Disconnected(format!("send failed: {e}")));
                                return;
                            }
                        }
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        let _ = ws.close(None);
                        return;
                    }
                }
            }
            if last_ping.elapsed() > Duration::from_secs(20) {
                last_ping = std::time::Instant::now();
                let _ = ws.write(Message::text(serde_json::to_string(&ClientMessage::Ping).unwrap()));
            }
            if let Err(e) = ws.flush() {
                if !would_block(&e) {
                    let _ = in_tx.send(NetEvent::Disconnected(format!("connection lost: {e}")));
                    return;
                }
            }
            match ws.read() {
                Ok(Message::Text(t)) => match serde_json::from_str::<ServerMessage>(t.as_str()) {
                    Ok(m) => {
                        if in_tx.send(NetEvent::Message(Box::new(m))).is_err() {
                            return;
                        }
                    }
                    Err(e) => eprintln!("bad server message: {e}"),
                },
                Ok(Message::Close(_)) => {
                    let _ = in_tx.send(NetEvent::Disconnected("server closed the connection".into()));
                    return;
                }
                Ok(_) => {}
                Err(e) if would_block(&e) => std::thread::sleep(Duration::from_millis(8)),
                Err(e) => {
                    let _ = in_tx.send(NetEvent::Disconnected(format!("connection lost: {e}")));
                    return;
                }
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
mod backend {
    use std::cell::RefCell;
    use std::sync::mpsc::{Receiver, Sender};

    use rexsilvae_shared::protocol::{ClientMessage, ServerMessage};
    use wasm_bindgen::JsCast;
    use wasm_bindgen::prelude::Closure;
    use web_sys::{CloseEvent, MessageEvent, WebSocket};

    use super::NetEvent;

    struct Conn {
        ws: WebSocket,
        out_rx: Receiver<ClientMessage>,
        _handlers: Vec<Box<dyn std::any::Any>>,
    }

    thread_local! {
        static CONN: RefCell<Option<Conn>> = const { RefCell::new(None) };
    }

    pub fn start(url: String, out_rx: Receiver<ClientMessage>, in_tx: Sender<NetEvent>) {
        let ws = match WebSocket::new(&url) {
            Ok(ws) => ws,
            Err(e) => {
                let _ = in_tx.send(NetEvent::Disconnected(format!("could not connect: {e:?}")));
                return;
            }
        };
        let tx = in_tx.clone();
        let on_msg = Closure::<dyn FnMut(MessageEvent)>::new(move |e: MessageEvent| {
            if let Some(text) = e.data().as_string() {
                match serde_json::from_str::<ServerMessage>(&text) {
                    Ok(m) => {
                        let _ = tx.send(NetEvent::Message(Box::new(m)));
                    }
                    Err(err) => bevy::log::warn!("bad server message: {err}"),
                }
            }
        });
        let tx = in_tx.clone();
        let on_close = Closure::<dyn FnMut(CloseEvent)>::new(move |e: CloseEvent| {
            let reason = if e.reason().is_empty() { "connection closed".to_string() } else { e.reason() };
            let _ = tx.send(NetEvent::Disconnected(reason));
        });
        let on_open = Closure::<dyn FnMut()>::new(flush);
        ws.set_onmessage(Some(on_msg.as_ref().unchecked_ref()));
        ws.set_onclose(Some(on_close.as_ref().unchecked_ref()));
        ws.set_onopen(Some(on_open.as_ref().unchecked_ref()));
        close();
        CONN.with(|c| {
            *c.borrow_mut() = Some(Conn { ws, out_rx, _handlers: vec![Box::new(on_msg), Box::new(on_close), Box::new(on_open)] });
        });
    }

    pub fn close() {
        CONN.with(|c| {
            if let Some(conn) = c.borrow_mut().take() {
                // Unhook first: the handlers are freed together with `conn`.
                conn.ws.set_onmessage(None);
                conn.ws.set_onclose(None);
                conn.ws.set_onopen(None);
                let _ = conn.ws.close();
            }
        });
    }

    /// Send queued messages once the socket is open.
    pub fn flush() {
        CONN.with(|c| {
            let c = c.borrow();
            let Some(conn) = c.as_ref() else { return };
            if conn.ws.ready_state() != WebSocket::OPEN {
                return;
            }
            while let Ok(msg) = conn.out_rx.try_recv() {
                let _ = conn.ws.send_with_str(&serde_json::to_string(&msg).unwrap_or_default());
            }
        });
    }
}
