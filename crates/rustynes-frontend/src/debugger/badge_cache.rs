//! `RetroAchievements` badge-image cache (v2.7.1, native-only, feature-gated).
//!
//! The achievements panel shows each achievement's badge PNG (the color
//! "unlocked" badge or the greyed "locked" variant) fetched from the RA media
//! server. This module owns:
//!
//! - a **worker thread** (a tiny [`ureq::Agent`] loop, mirroring the
//!   `rustynes-cheevos` HTTP worker style) that downloads a PNG by URL off the UI
//!   thread and ships the raw bytes back over an `mpsc` channel;
//! - a **decode + texture cache**: each completed download is decoded (`png`)
//!   into an [`egui::ColorImage`] and uploaded via `ctx.load_texture`, then the
//!   resulting [`egui::TextureHandle`] is cached keyed by URL.
//!
//! In-flight URLs are deduped so a badge is fetched at most once. Failed
//! fetches/decodes are recorded as "failed" so they're never retried (the row
//! falls back to its text badge).
//!
//! The whole module is compiled only with the `retroachievements` feature on a
//! native target (see `mod.rs`); the browser builds never see it, and the
//! default (feature-off) build links neither `ureq` nor `png`.

use std::collections::HashMap;
use std::collections::HashSet;
use std::sync::mpsc::{Receiver, Sender};
use std::thread::JoinHandle;

/// The fixed on-screen badge size (square), in egui points.
pub const BADGE_SIZE: f32 = 28.0;

/// A completed badge download handed back from the worker thread.
struct BadgeFetch {
    /// The URL that was requested (the cache key).
    url: String,
    /// The PNG bytes, or `None` on a transport/HTTP error.
    bytes: Option<Vec<u8>>,
}

/// The per-URL state of a badge in the cache.
enum BadgeState {
    /// A fetch is in flight (request sent to the worker).
    Pending,
    /// The texture is decoded + uploaded and ready to draw.
    Ready(egui::TextureHandle),
    /// The fetch or decode failed; never retried (row uses its text badge).
    Failed,
}

/// Owns the badge worker thread + the decoded-texture cache.
///
/// Construct lazily (only when the RA feature is built + the panel first wants a
/// badge), call [`Self::request`] with a badge URL to ensure it's being
/// fetched, drain finished downloads into textures each frame via
/// [`Self::poll`], and read a ready texture with [`Self::texture`].
pub struct BadgeCache {
    /// Per-URL cache state (pending / ready / failed).
    states: HashMap<String, BadgeState>,
    /// URLs handed to the worker but not yet polled back (dedup guard).
    in_flight: HashSet<String>,
    /// Send a URL to the worker to fetch.
    job_tx: Option<Sender<String>>,
    /// Receive completed downloads from the worker.
    fetch_rx: Receiver<BadgeFetch>,
    /// The worker thread handle (joined on drop).
    worker: Option<JoinHandle<()>>,
}

impl BadgeCache {
    /// Spawn the badge worker thread with a fresh `ureq::Agent`.
    #[must_use]
    pub fn new() -> Self {
        let (job_tx, job_rx) = std::sync::mpsc::channel::<String>();
        let (fetch_tx, fetch_rx) = std::sync::mpsc::channel::<BadgeFetch>();
        let worker = std::thread::Builder::new()
            .name("ra-badge".into())
            .spawn(move || worker_loop(&job_rx, &fetch_tx))
            .expect("spawn ra-badge worker thread");
        Self {
            states: HashMap::new(),
            in_flight: HashSet::new(),
            job_tx: Some(job_tx),
            fetch_rx,
            worker: Some(worker),
        }
    }

    /// Ensure the badge at `url` is being fetched. No-op for an empty URL or an
    /// already-known URL (pending/ready/failed). A URL still in flight from
    /// before a [`Self::clear`] is marked wanted again rather than re-sent, so
    /// its result is kept.
    pub fn request(&mut self, url: &str) {
        if url.is_empty() || self.states.contains_key(url) {
            return;
        }
        if self.in_flight.contains(url) {
            self.states.insert(url.to_string(), BadgeState::Pending);
            return;
        }
        if let Some(tx) = &self.job_tx
            && tx.send(url.to_string()).is_ok()
        {
            self.in_flight.insert(url.to_string());
            self.states.insert(url.to_string(), BadgeState::Pending);
        }
    }

    /// Drain completed downloads, decoding + uploading each into a texture.
    /// Call once per frame (from the panel render) with the egui context.
    pub fn poll(&mut self, ctx: &egui::Context) {
        while let Ok(done) = self.fetch_rx.try_recv() {
            self.accept(done, ctx);
        }
    }

    /// Record one finished download. A result nobody wants any more (requested
    /// for a game since unloaded) is dropped without decoding.
    fn accept(&mut self, done: BadgeFetch, ctx: &egui::Context) {
        self.in_flight.remove(&done.url);
        if !self.states.contains_key(&done.url) {
            return;
        }
        let next = match done.bytes.and_then(|b| decode_png(&b)) {
            Some(image) => {
                let tex = ctx.load_texture(done.url.clone(), image, egui::TextureOptions::LINEAR);
                BadgeState::Ready(tex)
            }
            None => BadgeState::Failed,
        };
        self.states.insert(done.url, next);
    }

    /// v2.7.3 (frontend audit DESK-08) — forget the previous game's badges.
    ///
    /// Nothing evicted them before: every badge of every game played in a
    /// session stayed resident as a GPU texture. Dropping a ready entry drops
    /// its `TextureHandle`, which frees the texture. Fetches still in flight
    /// are forgotten too: their results are discarded on arrival unless the
    /// new game requests the same badge (review on #551 — keeping them as
    /// Pending decoded textures for a game no longer loaded, and repeated
    /// switches accumulated them). The worker's queue is not cancelled; the
    /// dedup set still stops a second fetch of a URL in flight.
    pub fn clear(&mut self) {
        self.states.clear();
    }

    /// The ready texture for `url`, if it has been fetched + decoded.
    #[must_use]
    pub fn texture(&self, url: &str) -> Option<&egui::TextureHandle> {
        match self.states.get(url) {
            Some(BadgeState::Ready(tex)) => Some(tex),
            _ => None,
        }
    }
}

impl Default for BadgeCache {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for BadgeCache {
    fn drop(&mut self) {
        // Close the job channel so the worker loop exits, then join it.
        self.job_tx = None;
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Decode PNG bytes into an `egui::ColorImage` (RGBA8). Returns `None` on any
/// decode error or an unsupported/oversized image.
fn decode_png(bytes: &[u8]) -> Option<egui::ColorImage> {
    // png 0.18 needs a `Read + Seek` source; `&[u8]` is only `Read`.
    let decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    let mut reader = decoder.read_info().ok()?;
    // Guard against absurd dimensions BEFORE allocating the decode buffer:
    // `output_buffer_size()` is derived from the IHDR width/height, so a
    // crafted/corrupt badge declaring huge dimensions would OOM the `vec!`
    // below. Validate the header dimensions first (RA badges are small).
    {
        let info = reader.info();
        let (w, h) = (info.width as usize, info.height as usize);
        if w == 0 || h == 0 || w > 1024 || h > 1024 {
            return None;
        }
    }
    let mut buf = vec![0u8; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let w = info.width as usize;
    let h = info.height as usize;
    let data = &buf[..info.buffer_size()];
    // Expand whatever color type the badge uses into RGBA8 for egui.
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => data.to_vec(),
        png::ColorType::Rgb => data
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[1], p[2], 0xFF])
            .collect(),
        png::ColorType::GrayscaleAlpha => data
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Grayscale => data.iter().flat_map(|&g| [g, g, g, 0xFF]).collect(),
        // Indexed should have been expanded by `next_frame`; bail otherwise.
        png::ColorType::Indexed => return None,
    };
    if rgba.len() != w * h * 4 {
        return None;
    }
    Some(egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba))
}

/// The badge fetch's agent: *ring* TLS ([`crate::ring_tls`]) and a 20 s global
/// timeout. Its own function so a test can read the built config.
fn badge_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .tls_config(crate::ring_tls())
        .timeout_global(Some(std::time::Duration::from_secs(20)))
        .build()
        .into()
}

/// The worker loop: fetch each requested URL with a shared agent and ship the
/// bytes back. Exits when the job sender is dropped (cache Drop).
fn worker_loop(job_rx: &Receiver<String>, fetch_tx: &Sender<BadgeFetch>) {
    let agent = badge_agent();
    while let Ok(url) = job_rx.recv() {
        let bytes = fetch(&agent, &url);
        if fetch_tx.send(BadgeFetch { url, bytes }).is_err() {
            break; // receiver gone (cache dropped).
        }
    }
}

/// Fetch one badge PNG, returning its bytes or `None` on any error.
fn fetch(agent: &ureq::Agent, url: &str) -> Option<Vec<u8>> {
    if cfg!(test) {
        return None; // no test reaches the real server
    }
    // RA badge PNGs are small; ureq's 10 MB default read cap is plenty.
    let bytes = agent.get(url).call().ok()?.body_mut().read_to_vec().ok()?;
    if bytes.is_empty() {
        return None;
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// v3.7.2: the agent the badge worker actually uses names *ring* (see
    /// [`crate::ring_tls`]); with `rustls-no-provider` one that did not would
    /// fail every HTTPS badge fetch.
    #[test]
    fn the_badge_agent_uses_the_ring_provider() {
        crate::assert_ring_provider(badge_agent().config());
    }

    /// A 1x1 RGBA PNG, for feeding [`BadgeCache::accept`].
    fn png_1x1() -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, 1, 1);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().expect("png header");
            writer
                .write_image_data(&[0xFF, 0x00, 0x00, 0xFF])
                .expect("png data");
        }
        out
    }

    /// DESK-08 (v2.7.3): a game change releases every badge, decoded or not.
    /// Review on #551: a fetch still in flight at the switch used to be kept
    /// as Pending and then decoded into a texture for a game no longer
    /// loaded, and repeated switches accumulated them. Its result is now
    /// discarded unless the new game asks for the same badge.
    #[test]
    fn a_game_change_releases_every_badge_including_in_flight_ones() {
        let ctx = egui::Context::default();
        let tex = ctx.load_texture(
            "badge",
            egui::ColorImage::new([1, 1], vec![egui::Color32::WHITE]),
            egui::TextureOptions::LINEAR,
        );
        let mut cache = BadgeCache::new();
        cache.states.insert("ready".into(), BadgeState::Ready(tex));
        cache.states.insert("failed".into(), BadgeState::Failed);
        for url in ["old", "shared"] {
            cache.states.insert(url.into(), BadgeState::Pending);
            cache.in_flight.insert(url.into());
        }
        cache.clear();
        assert!(cache.states.is_empty(), "nothing of the old game is kept");

        // The new game wants "shared" too: not fetched twice, but kept.
        cache.request("shared");
        assert_eq!(cache.in_flight.len(), 2, "no second fetch");
        for url in ["old", "shared"] {
            cache.accept(
                BadgeFetch {
                    url: url.into(),
                    bytes: Some(png_1x1()),
                },
                &ctx,
            );
        }
        assert!(
            cache.texture("old").is_none(),
            "the old game's badge is dropped"
        );
        assert!(
            cache.texture("shared").is_some(),
            "a badge still wanted lands"
        );
        assert!(cache.in_flight.is_empty());
        assert_eq!(cache.states.len(), 1);
    }

    /// A 1x1 opaque-red RGBA PNG, encoded with the `png` crate, round-trips
    /// through the decoder to the expected single pixel.
    #[test]
    fn decode_png_round_trips_a_1x1() {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, 1, 1);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().expect("png header");
            writer
                .write_image_data(&[0xFF, 0x00, 0x00, 0xFF])
                .expect("png data");
        }
        let image = decode_png(&out).expect("decode");
        // egui 0.38 made `ColorImage`'s fields private (`size` is now the
        // `resolution()` accessor, `pixels` the `pixels()` one).
        assert_eq!(image.resolution(), [1, 1]);
        assert_eq!(image.pixels().len(), 1);
        assert_eq!(
            image.pixels()[0],
            egui::Color32::from_rgba_unmultiplied(0xFF, 0, 0, 0xFF)
        );
    }

    #[test]
    fn decode_png_rejects_garbage() {
        assert!(decode_png(&[0, 1, 2, 3, 4, 5]).is_none());
        assert!(decode_png(&[]).is_none());
    }
}
