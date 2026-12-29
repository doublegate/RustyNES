//! v2.6.0: the reference **WebRTC signaling server** — a standalone WebSocket
//! relay broker for browser netplay.
//!
//! It pairs two browser peers by **room id** and relays their SDP offer/answer +
//! ICE candidates so a WebRTC peer connection can form; it carries **no
//! gameplay traffic** (that flows peer-to-peer over the WebRTC data channel once
//! connected). The routing logic is the pure, async-free
//! [`rustynes_netplay::signaling::Relay`] — this binary is just the async WebSocket
//! plumbing around it (accept connections -> parse text frames -> `Relay::handle`
//! -> fan the resulting actions back out).
//!
//! # Run
//!
//! ```text
//! cargo run -p rustynes-netplay --features signaling-server --example signaling_server
//! # or bind a specific address:
//! cargo run -p rustynes-netplay --features signaling-server --example signaling_server -- 0.0.0.0:9000
//! ```
//!
//! It listens on `127.0.0.1:9000` by default (override with one CLI arg). Point
//! the wasm frontend's signaling-client URL at `ws://<host>:9000/`.
//!
//! # Deploy
//!
//! - Run behind a TLS-terminating reverse proxy (nginx / Caddy) so browsers can
//!   reach it as `wss://signal.example.com/` (a `https://` page cannot open a
//!   plain `ws://` socket). The server speaks plain WS; the proxy adds TLS.
//! - It is stateless apart from in-memory rooms, so it scales horizontally only
//!   if both peers of a match land on the same instance — front it with a
//!   sticky/room-affinity load balancer, or run a single instance (a signaling
//!   server is tiny; one box handles thousands of brief handshakes).
//! - Pair it with a STUN/TURN server (e.g. `coturn`) for the actual NAT
//!   traversal; the signaling server only brokers the handshake.
//!
//! # Limits (v3.8.3)
//!
//! Anyone can connect, so what a connection may cost is bounded, with the hosted
//! lobby's figures (`services/hosted/src/lobby.ts`) where it has one: a frame of 16 KiB,
//! 60 messages at once and 20 a second, [`QUEUE`] messages waiting for a peer that does
//! not read them, [`WRITE_SECONDS`] for one of them to go out, [`MAX_CONNECTIONS`] in all.
//! A client may wait for a guest as long as it likes, but it has to be there: it is pinged,
//! and one that has not answered for [`IDLE`] is let go.
//! Who goes past one is disconnected, by the way every disconnection takes, so its peer
//! is told and its room is cleaned up. Until v3.8.3 a peer that stopped reading kept its
//! messages in this server's memory for as long as others wrote to it.
//!
//! This example is built **only** with `--features signaling-server` (see the
//! crate's `Cargo.toml` `[[example]]` `required-features`), so it never enters
//! the default / wasm / `cargo build --workspace` build.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use rustynes_netplay::signaling::{Action, ClientId, Relay, SignalMessage};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Mutex, Notify, Semaphore, mpsc};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::{Message, protocol::WebSocketConfig};

/// The largest frame taken. An SDP offer with its candidates is a few KiB.
pub const MAX_FRAME_BYTES: usize = 16 * 1024;
/// Messages that may wait for one client. A whole handshake is some dozens.
pub const QUEUE: usize = 128;
/// How long one message may take to go out.
const WRITE_SECONDS: u64 = 10;
/// How long the WebSocket upgrade may take.
const UPGRADE_SECONDS: u64 = 10;
/// Connections at once.
const MAX_CONNECTIONS: usize = 4096;
/// A client that has said nothing for so long, not even to three pings, is gone.
const IDLE: Duration = Duration::from_secs(90);
/// Messages a client may send at once, and a second after that.
const BURST: f64 = 60.0;
const PER_SECOND: f64 = 20.0;

/// The way to one client: its queue, and the word that it has to go.
struct Client {
    queue: mpsc::Sender<SignalMessage>,
    gone: Arc<Notify>,
}

/// Shared server state: the pure relay + a per-client outbound queue so
/// any task can route an [`Action::Send`] to the right socket.
struct Server {
    relay: Mutex<Relay>,
    /// `client id -> its way out`. The per-connection write task drains the queue.
    outbound: Mutex<HashMap<ClientId, Client>>,
}

/// How fast one client may write: a bucket of [`BURST`] that fills by [`PER_SECOND`].
struct Pace {
    left: f64,
    at: Instant,
}

impl Pace {
    const fn new(now: Instant) -> Self {
        Self {
            left: BURST,
            at: now,
        }
    }

    fn allows(&mut self, now: Instant) -> bool {
        let since = now.saturating_duration_since(self.at).as_secs_f64();
        self.at = now;
        self.left = since.mul_add(PER_SECOND, self.left).min(BURST) - 1.0;
        if self.left < 0.0 {
            self.left = 0.0;
            return false;
        }
        true
    }
}

#[tokio::main]
async fn main() {
    let addr: SocketAddr = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "127.0.0.1:9000".to_string())
        .parse()
        .expect("valid listen address (e.g. 0.0.0.0:9000)");

    let listener = TcpListener::bind(addr)
        .await
        .unwrap_or_else(|e| panic!("bind {addr}: {e}"));
    println!("signaling server listening on ws://{addr}/");
    serve(listener).await;
}

/// Serve every connection to `listener`, for ever.
pub async fn serve(listener: TcpListener) {
    serve_with(listener, IDLE).await;
}

/// [`serve`], where a client is let go after `idle`.
pub async fn serve_with(listener: TcpListener, idle: Duration) {
    let server = Arc::new(Server {
        relay: Mutex::new(Relay::new()),
        outbound: Mutex::new(HashMap::new()),
    });
    let places = Arc::new(Semaphore::new(MAX_CONNECTIONS));

    // Monotonic client-id allocator.
    let mut next_id: ClientId = 0;
    loop {
        let (stream, peer) = match listener.accept().await {
            Ok(accepted) => accepted,
            Err(e) => {
                // Out of file descriptors, say. The others go on, and so does this.
                eprintln!("accept: {e}");
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
        };
        let Ok(place) = Arc::clone(&places).try_acquire_owned() else {
            continue; // the stream is closed with this
        };
        let id = next_id;
        next_id += 1;
        let server = Arc::clone(&server);
        tokio::spawn(async move {
            if let Err(e) = handle_connection(server, stream, id, peer, idle).await {
                eprintln!("client {id} ({peer}) ended: {e}");
            }
            drop(place);
        });
    }
}

/// Drive one WebSocket connection: upgrade, register an outbound queue, then
/// loop reading text frames -> `Relay::handle` -> dispatch actions.
async fn handle_connection(
    server: Arc<Server>,
    stream: TcpStream,
    id: ClientId,
    peer: SocketAddr,
    idle: Duration,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let limits = WebSocketConfig::default()
        .max_message_size(Some(MAX_FRAME_BYTES))
        .max_frame_size(Some(MAX_FRAME_BYTES));
    let upgrade = tokio_tungstenite::accept_async_with_config(stream, Some(limits));
    let ws = timeout(Duration::from_secs(UPGRADE_SECONDS), upgrade).await??;
    let (mut write, mut read) = ws.split();
    println!("client {id} connected from {peer}");

    // Per-connection outbound queue: any task routes messages here; this task's
    // forwarder drains them onto the socket.
    let (queue, mut waiting) = mpsc::channel::<SignalMessage>(QUEUE);
    let gone = Arc::new(Notify::new());
    let client = Client {
        queue,
        gone: Arc::clone(&gone),
    };
    server.outbound.lock().await.insert(id, client);

    // Forward queued outbound messages to the socket until the channel closes, or
    // the client no longer takes them.
    let stuck = Arc::clone(&gone);
    let mut forward = tokio::spawn(async move {
        let patience = Duration::from_secs(WRITE_SECONDS);
        // Not zero, which would ask without a pause.
        let quiet = (idle / 3).max(Duration::from_millis(1));
        // Now and then ask whether it is there, also while there is much to say to it: what
        // it is sent says nothing about whether it answers.
        let mut ask = tokio::time::interval_at(tokio::time::Instant::now() + quiet, quiet);
        ask.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            let message = tokio::select! {
                message = waiting.recv() => match message {
                    // tungstenite 0.29: `Message::Text` wraps `Utf8Bytes`, not `String`.
                    Some(msg) => Message::Text(msg.to_json().into()),
                    None => break,
                },
                _ = ask.tick() => Message::Ping(Vec::new().into()),
            };
            let sent = write.send(message);
            if !matches!(timeout(patience, sent).await, Ok(Ok(()))) {
                stuck.notify_one();
                return;
            }
        }
        let _ = timeout(patience, write.close()).await;
    });

    // Read inbound frames.
    let mut pace = Pace::new(Instant::now());
    loop {
        let frame = tokio::select! {
            frame = timeout(idle, read.next()) => frame,
            () = gone.notified() => {
                eprintln!("client {id} is let go");
                break;
            }
        };
        let Ok(frame) = frame else {
            eprintln!("client {id} does not answer");
            break;
        };
        let Some(Ok(frame)) = frame else { break };
        if !pace.allows(Instant::now()) {
            eprintln!("client {id} sends too fast");
            break;
        }
        match frame {
            Message::Text(txt) => {
                if let Some(msg) = SignalMessage::parse(txt.as_str()) {
                    let actions = server.relay.lock().await.handle(id, msg);
                    dispatch(&server, actions).await;
                }
                // Unparseable frames are dropped (never panic).
            }
            Message::Close(_) => break,
            Message::Ping(_) | Message::Pong(_) | Message::Binary(_) | Message::Frame(_) => {}
        }
    }

    // Disconnect: notify the peer, clean up the room, drop the outbound sender.
    let actions = server.relay.lock().await.disconnect(id);
    dispatch(&server, actions).await;
    server.outbound.lock().await.remove(&id);
    // With the sender gone the forwarder closes the socket in good order, if it can.
    if timeout(Duration::from_secs(1), &mut forward).await.is_err() {
        forward.abort();
    }
    println!("client {id} disconnected");
    Ok(())
}

/// Perform the relay's [`Action`]s: route each `Send` to the target client's
/// outbound queue; a `Close` drops the queue (its forwarder then closes the
/// socket).
///
/// Never waits for a client: one whose queue is full is told to go instead. Its own
/// task then disconnects it, so a message is never left out of a handshake that goes on.
async fn dispatch(server: &Arc<Server>, actions: Vec<Action>) {
    let mut outbound = server.outbound.lock().await;
    for action in actions {
        match action {
            Action::Send { to, msg } => {
                if let Some(client) = outbound.get(&to)
                    && client.queue.try_send(msg).is_err()
                {
                    client.gone.notify_one();
                    outbound.remove(&to);
                }
            }
            Action::Close { who } => {
                // Dropping the sender closes the receiver in the forwarder task,
                // which sends what is left and closes the socket. Its reader is told as
                // well: a client need not answer the close.
                if let Some(client) = outbound.remove(&who) {
                    client.gone.notify_one();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Action, Client, HashMap, Mutex, Notify, QUEUE, Relay, Server, SignalMessage};
    use super::{Arc, Duration, dispatch, mpsc, timeout};

    /// What waits for a client has a limit of its own, whatever the socket takes, and
    /// one client's does not touch another's.
    #[tokio::test]
    async fn a_full_queue_ends_the_connection() {
        let (queue, mut waiting) = mpsc::channel(QUEUE);
        let (other, mut others) = mpsc::channel(QUEUE);
        let (gone, theirs) = (Arc::new(Notify::new()), Arc::new(Notify::new()));
        let client = |queue, gone: &Arc<Notify>| Client {
            queue,
            gone: Arc::clone(gone),
        };
        let server = Arc::new(Server {
            relay: Mutex::new(Relay::new()),
            outbound: Mutex::new(HashMap::from([
                (1, client(queue, &gone)),
                (2, client(other, &theirs)),
            ])),
        });
        let send = |to| Action::Send {
            to,
            msg: SignalMessage::PeerLeft { slot: 0 },
        };
        for _ in 0..128 {
            dispatch(&server, vec![send(1)]).await;
        }
        assert!(
            server.outbound.lock().await.contains_key(&1),
            "room for 128"
        );
        dispatch(&server, vec![send(1), send(2)]).await;
        assert!(!server.outbound.lock().await.contains_key(&1));
        gone.notified().await;
        assert!(others.try_recv().is_ok());
        // It gets what was there, and then the end.
        for _ in 0..128 {
            assert!(waiting.recv().await.is_some());
        }
        assert!(waiting.recv().await.is_none());
        // One that the relay closes is told to go as well.
        dispatch(&server, vec![Action::Close { who: 2 }]).await;
        assert!(server.outbound.lock().await.is_empty());
        timeout(Duration::from_secs(5), theirs.notified())
            .await
            .expect("told");
    }
}
