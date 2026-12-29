// SPDX-License-Identifier: GPL-3.0-or-later
//! What one connection may cost the self-hosted signaling server (v3.8.3), over real
//! sockets on this machine.

#[allow(dead_code)] // its `main`
#[path = "../examples/signaling_server.rs"]
mod signaling_server;

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use rustynes_netplay::signaling::SignalMessage;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;

type Ws = tokio_tungstenite::WebSocketStream<TcpStream>;

async fn server() -> std::net::SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("bound");
    tokio::spawn(signaling_server::serve(listener));
    addr
}

async fn client(addr: std::net::SocketAddr) -> Ws {
    // Little room on this side, so that not reading is noticed soon.
    let socket = tokio::net::TcpSocket::new_v4().expect("socket");
    socket.set_recv_buffer_size(16 * 1024).expect("size");
    let tcp = socket.connect(addr).await.expect("connect");
    let url = format!("ws://{addr}/");
    tokio_tungstenite::client_async(url, tcp)
        .await
        .expect("upgrade")
        .0
}

fn join(room: &str) -> Message {
    let join = SignalMessage::Join {
        room: room.into(),
        rom_hash: "ab".repeat(32),
        max_players: 2,
    };
    Message::Text(join.to_json().into())
}

/// The next message that `wanted` says yes to; `None` when the connection ends.
async fn next(ws: &mut Ws, wanted: impl Fn(&SignalMessage) -> bool) -> Option<SignalMessage> {
    // For all of it: pings come for as long as the connection stands.
    let end = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let frame = tokio::time::timeout_at(end, ws.next())
            .await
            .expect("in time");
        let text = match frame {
            Some(Ok(Message::Text(text))) => text,
            Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
            _ => return None,
        };
        if let Some(msg) = SignalMessage::parse(text.as_str()).filter(&wanted) {
            return Some(msg);
        }
    }
}

/// Two in a room, both told so.
async fn pair(addr: std::net::SocketAddr, room: &str) -> (Ws, Ws) {
    let (mut a, mut b) = (client(addr).await, client(addr).await);
    let joined = |m: &SignalMessage| matches!(m, SignalMessage::Joined { .. });
    a.send(join(room)).await.expect("send");
    next(&mut a, joined).await.expect("joined");
    b.send(join(room)).await.expect("send");
    next(&mut b, joined).await.expect("joined");
    (a, b)
}

fn offer(size: usize) -> Message {
    let offer = SignalMessage::Offer {
        from: 0,
        to: 1,
        sdp: "x".repeat(size),
    };
    Message::Text(offer.to_json().into())
}

/// A client that stops reading is let go: its peer hears that it left, and the server
/// has dropped what waited. Until v3.8.3 it kept every message, without end.
#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_does_not_read_is_disconnected() {
    let addr = server().await;
    let (mut writes, silent) = pair(addr, "slow").await;
    let mut other = pair(addr, "well").await;
    // `silent` stays open and unread. What the sockets hold is a few MiB.
    let left = |m: &SignalMessage| matches!(m, SignalMessage::PeerLeft { .. });
    let mut told = false;
    for _ in 0..4000 {
        if writes.send(offer(15 * 1024)).await.is_err() {
            break;
        }
        // Within its own pace.
        tokio::time::sleep(Duration::from_millis(51)).await;
        if let Ok(Some(Ok(Message::Text(text)))) =
            timeout(Duration::from_millis(1), writes.next()).await
            && SignalMessage::parse(text.as_str()).is_some_and(|m| left(&m))
        {
            told = true;
            break;
        }
    }
    assert!(told, "the peer is told that it left");
    // Others were served all the while.
    other.0.send(offer(10)).await.expect("send");
    let offered = |m: &SignalMessage| matches!(m, SignalMessage::Offer { .. });
    assert!(next(&mut other.1, offered).await.is_some());
    drop(silent);
}

/// One that writes without a pause, or a frame that no handshake has, is let go too.
#[tokio::test(flavor = "multi_thread")]
async fn a_flood_and_a_huge_frame_end_the_connection() {
    let addr = server().await;
    let left = |m: &SignalMessage| matches!(m, SignalMessage::PeerLeft { .. });
    let (mut floods, mut peer) = pair(addr, "flood").await;
    for _ in 0..500 {
        if floods.send(offer(10)).await.is_err() {
            break;
        }
    }
    assert!(next(&mut peer, left).await.is_some(), "a flood");
    let (mut huge, mut peer) = pair(addr, "huge").await;
    let _ = huge.send(offer(17 * 1024)).await;
    assert!(next(&mut peer, left).await.is_some(), "a frame of 17 KiB");
}

/// Waiting for a guest has no end for a client that is there, and one for a client that
/// is not: only the pings tell them apart.
#[tokio::test(flavor = "multi_thread")]
async fn a_client_that_is_not_there_any_more_is_let_go() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("bound");
    let idle = Duration::from_millis(1500);
    tokio::spawn(signaling_server::serve_with(listener, idle));
    let left = |m: &SignalMessage| matches!(m, SignalMessage::PeerLeft { .. });
    // Reading answers the pings; `silent` is held open and does not.
    let (mut there, silent) = pair(addr, "idle").await;
    let began = std::time::Instant::now();
    assert!(next(&mut there, left).await.is_some(), "it is told");
    assert!(began.elapsed() >= idle / 2);
    let still = timeout(idle * 3, next(&mut there, |_| true)).await;
    assert!(still.is_err(), "and stays itself: {still:?}");
    drop(silent);
}

/// A connection that never finishes the upgrade does not stay.
#[tokio::test(flavor = "multi_thread")]
async fn half_an_upgrade_is_given_up() {
    let addr = server().await;
    let mut tcp = TcpStream::connect(addr).await.expect("connect");
    tcp.write_all(b"GET / HTTP/1.1\r\n").await.expect("write");
    let mut buf = [0u8; 64];
    let ended = timeout(Duration::from_secs(15), tcp.read(&mut buf)).await;
    assert!(matches!(ended, Ok(Ok(0) | Err(_))), "{ended:?}");
}
