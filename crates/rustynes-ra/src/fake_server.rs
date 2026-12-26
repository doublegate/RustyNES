// SPDX-License-Identifier: GPL-3.0-or-later
//! A scripted `RetroAchievements` server for tests (v3.8.2). It opens no socket.
//!
//! Three crates test hardcore against a login: this one, the desktop frontend
//! and the mobile bridge. Like `hardcore.rs` it names no crate, so the two hosts
//! include the same file by path, in their test builds only:
//!
//! ```text
//! let server = FakeServer::default();
//! let s = server.clone();
//! RaSession::with_fetch(&config, Box::new(move |r| s.answer(r.url, r.post)));
//! ```
//!
//! The replies are the server API's JSON shapes for the calls a login and an
//! unlock need, cut down to the fields `rc_client` reads. The game has one
//! achievement, earned when the byte at `$0000` becomes 1.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

/// The user in it is the one who asked.
const LOGIN: &str = r#"{"Success":true,"User":"@","AvatarUrl":"","Token":"ApiToken",
    "Score":10,"SoftcoreScore":0,"Messages":0}"#;
const REFUSED: &str = r#"{"Success":false,"Error":"The access token has expired. Please log in again.",
    "Code":"expired_token"}"#;
const GAME: &str = r#"{"Success":true,"GameId":1234,"Title":"Test","ConsoleId":7,"ImageIconUrl":"",
    "RichPresenceGameId":1234,"RichPresencePatch":"","Sets":[{"AchievementSetId":1111,"GameId":1234,
    "Title":null,"Type":"core","ImageIconUrl":"","Achievements":[{"ID":5501,"Title":"One",
    "Description":"d","Flags":3,"Points":5,"MemAddr":"0xH0000=1","Author":"a","BadgeName":"00001",
    "Created":1,"Modified":1}],"Leaderboards":[]}]}"#;
/// The same game, known to the server but without achievements.
const NO_SET: &str = r#"{"Success":true,"GameId":1234,"Title":"Test","ConsoleId":7,"ImageIconUrl":"",
    "RichPresenceGameId":1234,"RichPresencePatch":"","Sets":[{"AchievementSetId":1111,"GameId":1234,
    "Title":null,"Type":"core","ImageIconUrl":"","Achievements":[],"Leaderboards":[]}]}"#;
const SESSION: &str = r#"{"Success":true,"Unlocks":[],"HardcoreUnlocks":[]}"#;
const AWARD: &str = r#"{"Success":true,"Score":15,"SoftcoreScore":0,"AchievementID":5501,
    "AchievementsRemaining":0}"#;

/// How the server treats a login.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Login {
    /// It answers, and the login stands.
    #[default]
    Accept,
    /// It answers that the token has expired.
    Refuse,
    /// It does not answer until this changes.
    Hold,
}

#[derive(Debug, Default)]
struct State {
    login: Login,
    offline: bool,
    no_set: bool,
    /// The `h=` of each unlock received: `true` for a hardcore one.
    awards: Vec<bool>,
}

/// The server. A clone is the same server.
#[derive(Clone, Debug, Default)]
pub struct FakeServer(Arc<(Mutex<State>, Condvar)>);

impl FakeServer {
    /// A server that treats logins as `login` says.
    pub fn new(login: Login) -> Self {
        let server = Self::default();
        server.set_login(login);
        server
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Change how logins are treated. Releases one that is held.
    pub fn set_login(&self, login: Login) {
        self.state().login = login;
        self.0.1.notify_all();
    }

    /// Take the server off the network, or put it back.
    pub fn set_offline(&self, offline: bool) {
        self.state().offline = offline;
        self.0.1.notify_all();
    }

    /// Let the game have no achievements.
    pub fn drop_achievements(&self) {
        self.state().no_set = true;
    }

    /// The unlocks received so far: `true` for each hardcore one.
    pub fn awards(&self) -> Vec<bool> {
        self.state().awards.clone()
    }

    /// Answer one request, on the client's worker thread.
    pub fn answer(&self, url: &str, post: Option<&[u8]>) -> Result<(Vec<u8>, i32), String> {
        let post = post.map_or_default(|p| String::from_utf8_lossy(p).into_owned());
        let field = |name: &str| {
            url.split(['?', '&'])
                .chain(post.split('&'))
                .find_map(|kv| kv.strip_prefix(name)?.strip_prefix('='))
                .unwrap_or_default()
                .to_owned()
        };
        if self.state().offline {
            return Err("connection refused (test: offline)".into());
        }
        let (body, status) = match field("r").as_str() {
            "login2" => match self.settled_login() {
                Login::Accept => (LOGIN, 200),
                Login::Refuse => (REFUSED, 401),
                Login::Hold => return Err("timeout (test)".into()),
            },
            "achievementsets" if self.state().no_set => (NO_SET, 200),
            "achievementsets" => (GAME, 200),
            "startsession" => (SESSION, 200),
            "awardachievement" => {
                self.state().awards.push(field("h") == "1");
                (AWARD, 200)
            }
            _ => (r#"{"Success":true}"#, 200),
        };
        Ok((body.replace('@', &field("u")).into_bytes(), status))
    }

    /// Wait while logins are held. Bounded, so that a failing test ends.
    fn settled_login(&self) -> Login {
        let held = |s: &mut State| s.login == Login::Hold && !s.offline;
        self.0
            .1
            .wait_timeout_while(self.state(), Duration::from_secs(20), held)
            .unwrap_or_else(PoisonError::into_inner)
            .0
            .login
    }
}
