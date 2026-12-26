//! v2.8.0 — opt-in performance logging (the Perf panel's "Logging" checkbox).
//!
//! While enabled, the app writes one CSV file per (session × ROM) under
//! `perf-logs/` in the current working directory (the project root when run
//! via `cargo run`): a `#`-commented header capturing the game + the exact
//! configuration it ran under, then one data row per second sampling the
//! same [`PerfView`] the Performance panel renders (produced / presented /
//! produce-cost interval stats, pacer anomaly counters, audio-queue health,
//! GPU pass time, the active pacing regime and present mode).
//!
//! Default OFF; native-only (file I/O). The checkbox is session state, not
//! config — every launch starts with logging disabled. Loading a different
//! ROM while logging rotates to a fresh file (the header context changed).
//! `perf-logs/` is gitignored: the logs exist to be attached to / analyzed
//! in performance-tuning sessions, not committed.

use std::fs::{self, File};
use std::io::{BufWriter, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use web_time::Instant;

use crate::perf::PerfView;

/// Seconds between CSV rows. The perf rings hold a ~10 s window, so 1 Hz
/// sampling tracks their evolution without redundant rows (a 10-minute
/// soak is ~600 rows, a few tens of KiB).
const ROW_INTERVAL: Duration = Duration::from_secs(1);

/// Static run context written into the log header when a file is started.
/// Built by the app (it owns the config + gfx + ROM identity).
#[derive(Debug, Clone, Default)]
pub struct PerfLogContext {
    /// Display label of the loaded ROM (file stem; `"(no ROM)"` allowed).
    pub rom_label: String,
    /// Hex SHA-256 of the loaded ROM, when one is loaded.
    pub rom_sha256: Option<String>,
    /// `(key, value)` configuration pairs, one `# key = value` header line
    /// each (version, pacing mode, present mode, audio latency/DRC,
    /// run-ahead, monitor refresh, OS, ...).
    pub settings: Vec<(&'static str, String)>,
}

/// An open log file plus its row-rate limiter.
struct ActiveLog {
    w: BufWriter<File>,
    path: PathBuf,
    /// ROM label the header was written for — a change rotates the file.
    rom_label: String,
    started: Instant,
    last_row: Option<Instant>,
}

/// The logger owned by `App`; driven once per produced frame from the
/// housekeeping path (`sync` with the panel checkbox, then `record`).
#[derive(Default)]
pub struct PerfLogger {
    active: Option<ActiveLog>,
    /// Sticky error note (file create/write failure) shown in the panel.
    error: Option<String>,
    /// Row interval (overridable for tests).
    interval: Option<Duration>,
    /// Destination directory (default `perf-logs/` under the cwd;
    /// overridable for tests so they never touch the real tree).
    dir: Option<PathBuf>,
    /// v2.3.3 — the companion per-frame trace file, when the trace is enabled.
    trace: Option<BufWriter<File>>,
    /// v2.3.3 — `(CLOCK_MONOTONIC ns at the trace origin, compositor clock id)`,
    /// written into the trace header so its two halves can be joined.
    trace_anchor: (Option<u64>, Option<u32>),
    /// v2.3.3 — whether [`Self::note_clock_id`] has already emitted its comment
    /// row for the current file. The id arrives too late for the header, so it
    /// is appended once; without this flag it would be appended every frame.
    clock_id_noted: bool,
}

/// v2.3.3 — environment switch for the per-frame trace.
///
/// Default OFF and deliberately not a config key: this writes one CSV row per
/// produced frame and per present (~180 rows/second at 120 Hz with divisor 2),
/// which is a diagnostic tool for a specific investigation, not something a
/// user should be able to leave on by accident. Set `RUSTYNES_FRAME_TRACE=1`
/// alongside `RUSTYNES_PERF_LOG=1`.
pub const FRAME_TRACE_ENV: &str = "RUSTYNES_FRAME_TRACE";

/// Whether the per-frame trace was requested for this process.
#[must_use]
pub fn frame_trace_requested() -> bool {
    std::env::var_os(FRAME_TRACE_ENV).is_some_and(|v| v != "0" && !v.is_empty())
}

impl PerfLogger {
    /// Test constructor with a custom row interval + destination dir.
    #[cfg(test)]
    fn for_test(interval: Duration, dir: PathBuf) -> Self {
        Self {
            interval: Some(interval),
            dir: Some(dir),
            ..Self::default()
        }
    }

    /// True while a log file is open.
    #[must_use]
    pub const fn is_active(&self) -> bool {
        self.active.is_some()
    }

    /// Panel note: the destination path while active, or the sticky error.
    #[must_use]
    pub fn note(&self) -> Option<String> {
        if let Some(err) = &self.error {
            return Some(format!("log error: {err}"));
        }
        self.active
            .as_ref()
            .map(|a| format!("logging to {}", a.path.display()))
    }

    /// True when the next [`Self::sync`] with these arguments will start a
    /// new log file (enable edge, or ROM change while logging). The caller
    /// uses this to build the (allocating) [`PerfLogContext`] only when it
    /// is actually consumed — the steady state costs one `&str` compare.
    #[must_use]
    pub fn wants_start(&self, enabled: bool, rom_label: &str) -> bool {
        enabled
            && self.active.as_ref().map_or_else(
                || self.error.is_none(), // don't retry-create every frame
                |a| a.rom_label != rom_label,
            )
    }

    /// Reconcile with the panel checkbox. Starts a file on enable, closes
    /// it on disable, and rotates to a fresh file when the ROM changed
    /// (the header context is stale). `ctx` is only invoked when
    /// [`Self::wants_start`] holds.
    pub fn sync<F: FnOnce() -> PerfLogContext>(&mut self, enabled: bool, rom_label: &str, ctx: F) {
        if !enabled {
            self.stop();
            self.error = None;
            return;
        }
        if self.wants_start(enabled, rom_label) {
            self.stop();
            self.start(&ctx());
        }
    }

    /// v3.8.2 — [`Self::sync`] and [`Self::row_due`] in one, at the start of a turn: the
    /// one decision whether this turn writes a row. Whatever goes into it is collected
    /// after this, and [`Self::record`] is called only if it said yes. Asked apart, a log
    /// opened at the end of a turn got a row for which nothing had been collected, and so
    /// did a second that was over between the two.
    #[must_use]
    pub fn turn<F: FnOnce() -> PerfLogContext>(
        &mut self,
        enabled: bool,
        rom_label: &str,
        ctx: F,
    ) -> bool {
        self.sync(enabled, rom_label, ctx);
        self.row_due()
    }

    /// v3.4.0 — whether [`Self::record`] would write a row now: the log is
    /// open and its row interval has elapsed (or no row is written yet). The
    /// caller builds the full [`PerfView`] only when this, or a panel that
    /// shows it, needs one, since building it sorts every stats window and
    /// [`Self::record`] keeps one view a second. `record`'s own check stays the
    /// authority; this is the same test, read without writing.
    #[must_use]
    pub fn row_due(&self) -> bool {
        let interval = self.interval.unwrap_or(ROW_INTERVAL);
        self.active.as_ref().is_some_and(|a| {
            a.last_row
                .is_none_or(|t| Instant::now().duration_since(t) >= interval)
        })
    }

    /// Append a CSV row if the row interval elapsed. No-op while inactive.
    pub fn record(&mut self, view: &PerfView) {
        let interval = self.interval.unwrap_or(ROW_INTERVAL);
        let Some(a) = self.active.as_mut() else {
            return;
        };
        let now = Instant::now();
        if a.last_row.is_some_and(|t| now.duration_since(t) < interval) {
            return;
        }
        a.last_row = Some(now);
        let elapsed = now.duration_since(a.started).as_secs_f32();
        // v3.8.2 — and out of the buffer: a program that is stopped, or crashes, runs no
        // drop, and its last seconds are the ones that are wanted.
        let written = write_row(&mut a.w, elapsed, view).and_then(|()| a.w.flush());
        if let Some(Err(e)) = self.trace.as_mut().map(std::io::Write::flush) {
            self.error = Some(e.to_string());
            self.trace = None;
        }
        if let Err(e) = written {
            self.error = Some(e.to_string());
            self.active = None;
        }
    }

    /// v2.3.3 — append drained [`crate::perf::FrameEvent`]s to the trace file.
    ///
    /// Called from housekeeping AFTER the emulator mutex is released: the
    /// events were buffered in memory under the lock (an O(1) `Vec` push) and
    /// the file I/O happens here, so tracing cannot stall the producer. A
    /// trace that changed the timing it records would be worthless.
    pub fn record_trace(&mut self, events: &[crate::perf::FrameEvent]) {
        let (Some(w), false) = (self.trace.as_mut(), events.is_empty()) else {
            return;
        };
        for e in events {
            let kind = if e.is_present { "present" } else { "produce" };
            // Integer seconds + remainder rather than a `u64 as f64` divide:
            // exact at any run length, and it keeps the lossy-cast lint honest
            // instead of silenced. (A 64-bit microsecond count exceeds f64's
            // 53-bit mantissa after ~285 years, so the cast would be harmless
            // here — but "harmless in practice" is how precision bugs are
            // argued into existence.)
            if let Err(err) = writeln!(
                w,
                "{}.{:06},{kind},{:.3},{}",
                e.t_us / 1_000_000,
                e.t_us % 1_000_000,
                f64::from(e.interval_us) / 1000.0,
                e.since_present
            ) {
                self.error = Some(err.to_string());
                self.trace = None;
                return;
            }
        }
    }

    /// Supply the clock anchor before the trace file is opened.
    pub const fn set_trace_anchor(&mut self, origin_mono_ns: Option<u64>, clock_id: Option<u32>) {
        self.trace_anchor = (origin_mono_ns, clock_id);
    }

    /// v2.3.3 — record the compositor's `clock_id` once it is actually known.
    ///
    /// The header could not carry it. [`Self::set_trace_anchor`] runs when
    /// tracing is armed, and `PresentationClock::new` deliberately performs no
    /// Wayland roundtrip (a blocking socket read inside winit's own dispatch is
    /// the one reliable way to deadlock the event loop), so the registry — and
    /// therefore the `wp_presentation.clock_id` event that follows the bind —
    /// has not arrived yet. Every trace written before this fix says
    /// `clock_id = unknown` for that reason alone, and the analysis then joined
    /// the two clock domains anyway, contrary to the contract stated in
    /// `open_trace_file`'s own comment. (Plain code span, not an intra-doc
    /// link: that function is private, and a link from public docs to a
    /// private item fails the `-D warnings` rustdoc gate.)
    ///
    /// A header cannot be rewritten in a stream, so the id is emitted as a
    /// comment row at the point it first becomes available. The analysis skips
    /// `#` lines wherever they appear, so this is invisible to the CSV parse
    /// and recoverable by a scan of the whole file rather than of the header
    /// alone. Emitted at most once per file.
    pub fn note_clock_id(&mut self, clock_id: Option<u32>) {
        let (Some(id), Some(w), false) = (clock_id, self.trace.as_mut(), self.clock_id_noted)
        else {
            return;
        };
        self.clock_id_noted = true;
        if let Err(err) = writeln!(w, "# clock_id = {id}") {
            self.error = Some(err.to_string());
            self.trace = None;
        }
    }

    /// v2.3.3 — append compositor-reported scanout instants to the trace.
    ///
    /// These are the only rows in the trace that describe the DISPLAY rather
    /// than this process: `t_s` here is the compositor's own presentation
    /// clock, not `Instant`. They become comparable to the produce/present
    /// rows only through the `anchor_mono_ns` header line; without it the
    /// analysis must treat the two halves as separate series.
    pub fn record_scanouts(&mut self, scanouts: &[crate::presentation_clock::Scanout]) {
        let (Some(w), false) = (self.trace.as_mut(), scanouts.is_empty()) else {
            return;
        };
        for s in scanouts {
            // `seq` in the `since_present` column and `flags` appended: the
            // trace's four columns are reused rather than widened, because a
            // fifth column would have to be blank on every produce/present row.
            if let Err(err) = writeln!(
                w,
                "{}.{:06},scanout,{}.{:03},{},{}",
                s.t_ns / 1_000_000_000,
                (s.t_ns % 1_000_000_000) / 1000,
                s.refresh_ns / 1_000_000,
                (s.refresh_ns % 1_000_000) / 1000,
                s.seq,
                s.flags
            ) {
                self.error = Some(err.to_string());
                self.trace = None;
                return;
            }
        }
    }

    /// Close the current file (flushes via `BufWriter::drop`).
    pub fn stop(&mut self) {
        if let Some(mut a) = self.active.take() {
            let _ = a.w.flush();
        }
        if let Some(mut t) = self.trace.take() {
            let _ = t.flush();
        }
    }

    fn start(&mut self, ctx: &PerfLogContext) {
        let (origin_mono_ns, clock_id) = self.trace_anchor;
        // A new file needs its own `clock_id` comment row: the flag is per
        // file, not per process, or a ROM change mid-session would leave the
        // second trace with no clock domain recorded anywhere. Seeded from
        // whether the HEADER already carries a concrete id, not blindly to
        // `false` — a trace started after the Wayland registry has answered
        // (any ROM change past the first) gets the id in its header, and
        // re-emitting it as a comment row would be a redundant second copy.
        self.clock_id_noted = clock_id.is_some();
        let dir = self
            .dir
            .clone()
            .unwrap_or_else(|| PathBuf::from("perf-logs"));
        match open_log_file(&dir, ctx) {
            Ok((w, path)) => {
                eprintln!("rustynes: perf logging to {}", path.display());
                // v2.3.3 — open the companion trace beside the summary CSV, so
                // the two always describe the same run and cannot be paired up
                // wrongly after the fact.
                if frame_trace_requested() {
                    match open_trace_file(&path, origin_mono_ns, clock_id) {
                        Ok((tw, tpath)) => {
                            eprintln!("rustynes: frame trace to {}", tpath.display());
                            self.trace = Some(tw);
                        }
                        Err(e) => eprintln!("rustynes: failed to start frame trace: {e}"),
                    }
                }
                self.active = Some(ActiveLog {
                    w,
                    path,
                    rom_label: ctx.rom_label.clone(),
                    started: Instant::now(),
                    last_row: None,
                });
                self.error = None;
            }
            Err(e) => {
                eprintln!("rustynes: failed to start perf log: {e}");
                self.error = Some(e.to_string());
            }
        }
    }
}

/// v2.3.3 — create the per-frame trace beside the summary CSV.
///
/// Derived from the summary path by swapping the `perf-` prefix for `trace-`,
/// keeping the rest of the name identical: `perf-<rom>-<utc>.csv` pairs with
/// `trace-<rom>-<utc>.csv`, so the two always describe the same run. Naming
/// them independently would let files from different runs be analysed
/// together, which is the class of mistake `perf_capture.sh`'s config
/// assertion exists to prevent.
///
/// The PREFIX is swapped rather than the extension (the first attempt produced
/// `perf-<rom>-<utc>.trace.csv`) because `perf_capture.sh` and the gate select
/// the newest `perf-*.csv`, which that form matches — so the trace was picked
/// up as if it were the summary and the gate failed on a missing column.
fn open_trace_file(
    summary: &Path,
    origin_mono_ns: Option<u64>,
    clock_id: Option<u32>,
) -> std::io::Result<(BufWriter<File>, PathBuf)> {
    let name = summary.file_name().and_then(|n| n.to_str()).map_or_else(
        || "trace.csv".to_string(),
        |n| format!("trace-{}", n.trim_start_matches("perf-")),
    );
    let path = summary.with_file_name(name);
    let mut w = BufWriter::new(File::create(&path)?);
    // One row per event; `interval_ms` is the gap since the previous event of
    // the SAME kind, and `since_present` is the produced-frame count at a
    // present (the refreshes-per-frame datum). No `#` header here: this file is
    // read only by the analysis script, and its companion carries the context.
    // `scanout` rows carry a fifth `flags` field and reuse `since_present` for
    // the compositor's presentation sequence number; see `record_scanouts`.
    // v2.3.3 — the clock anchor, written before the header so the analysis can
    // JOIN the two halves of this file. produce/present rows are `Instant`-based
    // and origin-relative; `scanout` rows are absolute compositor timestamps.
    // `origin_mono_ns` is `CLOCK_MONOTONIC` at the origin, and `clock_id` is the
    // domain the compositor said it stamps in (1 = CLOCK_MONOTONIC). With both,
    // scanout_t_s - origin_mono_ns/1e9 lands in the same timebase as t_s. Absent
    // either, the analysis must treat the halves as unjoinable and SAY so —
    // silently mixing clock domains is how F10 reached a wrong conclusion.
    match (origin_mono_ns, clock_id) {
        (Some(ns), Some(id)) => writeln!(w, "# anchor_mono_ns = {ns}\n# clock_id = {id}")?,
        (Some(ns), None) => writeln!(w, "# anchor_mono_ns = {ns}\n# clock_id = unknown")?,
        _ => writeln!(w, "# anchor_mono_ns = none (scanout rows are NOT joinable)")?,
    }
    writeln!(w, "t_s,event,interval_ms,since_present,flags")?;
    Ok((w, path))
}

/// Create `<dir>/perf-<rom>-<utc>.csv` and write the header + CSV
/// column row.
fn open_log_file(dir: &Path, ctx: &PerfLogContext) -> std::io::Result<(BufWriter<File>, PathBuf)> {
    fs::create_dir_all(dir)?;
    let path = dir.join(format!(
        "perf-{}-{}.csv",
        sanitize_label(&ctx.rom_label),
        utc_stamp(SystemTime::now())
    ));
    let mut w = BufWriter::new(File::create(&path)?);
    writeln!(w, "# RustyNES performance log")?;
    writeln!(w, "# rom = {}", ctx.rom_label)?;
    if let Some(sha) = &ctx.rom_sha256 {
        writeln!(w, "# rom_sha256 = {sha}")?;
    }
    for (k, v) in &ctx.settings {
        writeln!(w, "# {k} = {v}")?;
    }
    writeln!(w, "# started_utc = {}", utc_stamp(SystemTime::now()))?;
    writeln!(
        w,
        "# row interval ~{}s; stats over a ~10s window",
        ROW_INTERVAL.as_secs()
    )?;
    let header: Vec<&'static str> = columns(&PerfView::default())
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    writeln!(w, "{}", header.join(","))?;
    Ok((w, path))
}

/// v1.5.0 "Lens" Workstream H8 — the single ordered `(column, value)` list the
/// CSV header AND every data row are built from, so the two can never drift and
/// every metric the Performance panel surfaces has a logged column.
///
/// Edit this in lockstep with the panel (`debugger/perf_panel.rs`) +
/// [`PerfView`]; the `csv_columns_cover_panel_metrics` test guards the set.
/// The per-series percentile column names, in emit order.
///
/// Split out of `columns` so that function stays inside the line budget as
/// series are added (v2.3.3 added `wait`, `rui`, `rgpu`, `rtot`).
/// Per-series CSV column names.
///
/// A `const` data table rather than a `const fn`: it is pure data, and as a
/// function it crossed the 100-line budget purely by growing a row, which is
/// not the kind of complexity that lint exists to catch.
static STATS_NAMES: [(&str, [&str; 5]); 13] = [
    (
        "produced",
        [
            "produced_mean_ms",
            "produced_p50_ms",
            "produced_p95_ms",
            "produced_p99_ms",
            "produced_max_ms",
        ],
    ),
    (
        "presented",
        [
            "presented_mean_ms",
            "presented_p50_ms",
            "presented_p95_ms",
            "presented_p99_ms",
            "presented_max_ms",
        ],
    ),
    (
        "cost",
        [
            "cost_mean_ms",
            "cost_p50_ms",
            "cost_p95_ms",
            "cost_p99_ms",
            "cost_max_ms",
        ],
    ),
    // v2.3.3 — emulator-mutex blocking, split out of `cost` (which was
    // timed from before the acquire until v2.3.3 and so billed the winit
    // thread's lock hold to the emulator).
    (
        "wait",
        [
            "wait_mean_ms",
            "wait_p50_ms",
            "wait_p95_ms",
            "wait_p99_ms",
            "wait_max_ms",
        ],
    ),
    // v2.3.3 — the render loop (winit thread). Nothing measured this
    // before, which is why a judder report could not be explained from the
    // produce-side series alone.
    (
        "rui",
        [
            "rui_mean_ms",
            "rui_p50_ms",
            "rui_p95_ms",
            "rui_p99_ms",
            "rui_max_ms",
        ],
    ),
    (
        "rgpu",
        [
            "rgpu_mean_ms",
            "rgpu_p50_ms",
            "rgpu_p95_ms",
            "rgpu_p99_ms",
            "rgpu_max_ms",
        ],
    ),
    (
        "rtot",
        [
            "rtot_mean_ms",
            "rtot_p50_ms",
            "rtot_p95_ms",
            "rtot_p99_ms",
            "rtot_max_ms",
        ],
    ),
    (
        "rwait",
        [
            "rwait_mean_ms",
            "rwait_p50_ms",
            "rwait_p95_ms",
            "rwait_p99_ms",
            "rwait_max_ms",
        ],
    ),
    (
        // v2.3.3 F15 — the winit->emu tick hop, and the interval between tick
        // SENDS. Two independent series for the same reason `rwork` is one:
        // the produce interval decomposes into trigger regularity, hop latency
        // and work, and each must be ranked on its own samples.
        "tick_lat",
        [
            "tick_lat_mean_ms",
            "tick_lat_p50_ms",
            "tick_lat_p95_ms",
            "tick_lat_p99_ms",
            "tick_lat_max_ms",
        ],
    ),
    (
        "tick_iv",
        [
            "tick_iv_mean_ms",
            "tick_iv_p50_ms",
            "tick_iv_p95_ms",
            "tick_iv_p99_ms",
            "tick_iv_max_ms",
        ],
    ),
    (
        // v2.3.3 F8 — logged as its OWN series precisely so nobody has to
        // reconstruct it as `rtot_p95 - rwait_p95`. That subtraction is not
        // a percentile of the work distribution and produced an impossible
        // table (p95 below p50) the first time round.
        "rwork",
        [
            "rwork_mean_ms",
            "rwork_p50_ms",
            "rwork_p95_ms",
            "rwork_p99_ms",
            "rwork_max_ms",
        ],
    ),
    (
        // v2.3.3 — CPU actually consumed across the work span. `rwork - rcpu`
        // is the time the winit thread spent DESCHEDULED rather than computing:
        // `rwork` is wall time and cannot tell those apart on its own.
        "rcpu",
        [
            "rcpu_mean_ms",
            "rcpu_p50_ms",
            "rcpu_p95_ms",
            "rcpu_p99_ms",
            "rcpu_max_ms",
        ],
    ),
    (
        // v2.3.3 — winit-thread emulator-mutex blocking, the mirror of the
        // producer's `wait_*`. Both sides are now visible, so a stall can
        // be attributed to whichever thread was actually waiting.
        "rlock",
        [
            "rlock_mean_ms",
            "rlock_p50_ms",
            "rlock_p95_ms",
            "rlock_p99_ms",
            "rlock_max_ms",
        ],
    ),
];

fn columns(v: &PerfView) -> Vec<(&'static str, String)> {
    let fps = if v.produced.mean_ms > 0.0 {
        1000.0 / v.produced.mean_ms
    } else {
        0.0
    };
    let mut cols: Vec<(&'static str, String)> = Vec::with_capacity(40);
    // Static column names per interval series, so they stay `&'static str`.
    // By reference: the table is a `static`, and binding it by value copied
    // ~960 bytes onto the stack on every row for no reason.
    let stats_names = &STATS_NAMES;
    let stat_for = |series: &str| -> &crate::perf::IntervalStats {
        match series {
            "produced" => &v.produced,
            "tick_lat" => &v.tick_lat,
            "tick_iv" => &v.tick_iv,
            "presented" => &v.presented,
            "wait" => &v.produce_wait,
            "rui" => &v.render_ui,
            "rgpu" => &v.render_gpu,
            "rwait" => &v.render_wait,
            "rwork" => &v.render_work,
            "rlock" => &v.render_lock,
            "rcpu" => &v.render_cpu,
            "rtot" => &v.render_total,
            _ => &v.produce_cost,
        }
    };
    cols.push(("elapsed_s", String::new())); // value filled by `write_row`.
    cols.push(("fps", format!("{fps:.3}")));
    for (series, names) in stats_names {
        let st = stat_for(series);
        let vals = [st.mean_ms, st.p50_ms, st.p95_ms, st.p99_ms, st.max_ms];
        for (n, val) in names.iter().zip(vals) {
            cols.push((n, format!("{val:.3}")));
        }
    }
    cols.push(("catchup_bursts", v.catchup_bursts.to_string()));
    cols.push(("snap_forwards", v.snap_forwards.to_string()));
    cols.push(("presented_dups", v.presented_dups.to_string()));
    cols.push(("produced_dropped", v.produced_dropped.to_string()));
    // v2.3.3 — display-tick arms. Cumulative, so a per-row delta is what
    // matters; the analysis script differences them.
    cols.push(("tick_ok", v.tick_ok.to_string()));
    cols.push(("tick_timeout", v.tick_timeout.to_string()));
    cols.push(("tick_dropped", v.tick_dropped.to_string()));
    // F21 — cumulative; a rising count means the displayed frame is being
    // displaced by the run-ahead depth, which reads as the picture jumping
    // forward and back. No hold-duration column can show this.
    cols.push(("runahead_toggles", v.runahead_toggles.to_string()));
    // F22 — the split. `toggles` says the throttle is churning; these say which
    // arm, and the two have different causes and different fixes.
    cols.push(("runahead_engages", v.runahead_engages.to_string()));
    cols.push(("runahead_releases", v.runahead_releases.to_string()));
    // F23 — what each arm actually saw at the moment it fired. The alternation
    // survives a 20-point band, so the question is whether the arms are judging
    // the same quantity at all.
    // The `_ms` suffix is load-bearing, not decoration: every other time-valued
    // column in this file carries it (`target_ms`, `gpu_ms`, `audio_queued_ms`,
    // the `*_mean_ms` family), and an analysis script that infers units from the
    // column name — as `perf_log_check.py` does — would silently treat a bare
    // name as unitless. Raised in review on PR #369, before any consumer existed.
    cols.push(("thr_engage_cost_ms", format!("{:.3}", v.thr_engage_cost_ms)));
    cols.push((
        "thr_release_cost_ms",
        format!("{:.3}", v.thr_release_cost_ms),
    ));
    cols.push((
        "thr_release_pred_ms",
        format!("{:.3}", v.thr_release_pred_ms),
    ));
    // F16 — cumulative; difference successive rows for a rate. Nonzero means the
    // compositor is discarding this surface's frames, so the MEASURED refresh
    // never settles. That costs display-sync only when no DECLARED refresh is
    // available either (`resolve_pacing` prefers `current_monitor()`), so read
    // this column with `refresh_source`, not alone. It belongs in the log
    // because the discarding itself is otherwise entirely silent.
    cols.push(("present_discarded", v.present_discarded.to_string()));
    cols.push(("audio_queued_ms", format!("{:.2}", v.audio.queued_ms())));
    cols.push(("audio_queued_samples", v.audio.queued_samples.to_string()));
    cols.push(("audio_sample_rate", v.audio.sample_rate.to_string()));
    cols.push(("underruns", v.audio.underruns.to_string()));
    cols.push(("overrun_dropped", v.audio.overrun_dropped.to_string()));
    // v1.5.0 H8 — audio DRC servo + latency setpoint (the panel's audio row).
    cols.push(("drc_ratio", format!("{:.5}", v.drc_ratio)));
    cols.push((
        "audio_latency_target_ms",
        format!("{:.2}", v.audio_latency_target_ms),
    ));
    cols.push(("target_ms", format!("{:.3}", v.target_ms)));
    cols.push((
        "gpu_ms",
        v.gpu_ms
            .map_or_else(|| "-".to_string(), |g| format!("{g:.3}")),
    ));
    cols.push(("pacing", csv_text(&v.pacing)));
    cols.push(("present_mode", csv_text(&v.present_mode)));
    cols.push((
        "present_mode_fell_back",
        v.present_mode_fell_back.to_string(),
    ));
    // v1.5.0 H8 — run-ahead + rewind state (the panel header readouts).
    cols.push(("run_ahead", v.run_ahead.to_string()));
    cols.push(("run_ahead_throttled", v.run_ahead_throttled.to_string()));
    cols.push(("rewind_enabled", v.rewind_enabled.to_string()));
    cols.push(("rewind_frames", v.rewind_frames.to_string()));
    race_columns(&mut cols, &v.race);
    cols
}

/// v3.8.2 (plan S1.1) — a slow race has to be explained from the file alone: what the
/// ghost costs on its own thread, what the race and the History Viewer cost on the
/// emulation thread, and what the window costs. The waits for the emulator lock are in
/// `wait_*` (the emulation thread's) and `rlock_*` (the window's). What a rewind step
/// saves is inside `cost_*`: the core takes it, and the core has no clock.
fn race_columns(cols: &mut Vec<(&'static str, String)>, r: &crate::perf::RacePerf) {
    cols.push(("race", csv_text(r.race)));
    cols.push(("race_frames", r.frames.to_string()));
    cols.push(("ghost", csv_text(r.ghost)));
    cols.push(("ghost_late_frames", r.ghost_late.to_string()));
    cols.push(("ghost_ahead_frames", r.ghost_ahead.to_string()));
    for (mean, longest, cost) in [
        ("ghost_frame_mean_ms", "ghost_frame_max_ms", r.ghost_frame),
        ("race_step_mean_ms", "race_step_max_ms", r.step),
        ("history_mean_ms", "history_max_ms", r.history),
        ("race_ui_mean_ms", "race_ui_max_ms", r.ui),
    ] {
        let ms = cost.ms();
        cols.push((mean, format!("{:.3}", ms.0)));
        cols.push((longest, format!("{:.3}", ms.1)));
    }
    cols.push(("race_panel_presents", r.panel_presents.to_string()));
}

/// One CSV data row from a [`PerfView`] snapshot, built from [`columns`] so it
/// matches the header column-for-column.
fn write_row<W: std::io::Write>(w: &mut W, elapsed_s: f32, v: &PerfView) -> std::io::Result<()> {
    let row: Vec<String> = columns(v)
        .into_iter()
        .map(|(name, val)| {
            if name == "elapsed_s" {
                format!("{elapsed_s:.1}")
            } else {
                val
            }
        })
        .collect();
    writeln!(w, "{}", row.join(","))
}

/// Filename-safe ROM label: alphanumerics + `-_` kept, everything else `_`,
/// capped at 48 chars.
fn sanitize_label(label: &str) -> String {
    let mut out: String = label
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    out.truncate(48);
    if out.is_empty() {
        out.push_str("no-rom");
    }
    out
}

/// Free-text CSV field: strip commas/quotes/newlines so the row stays
/// machine-splittable without a quoting dialect.
fn csv_text(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            ',' | '"' | '\n' | '\r' => ';',
            c => c,
        })
        .collect()
}

/// `YYYYMMDD-HHMMSS` in UTC from a `SystemTime`, with no chrono dependency
/// (Howard Hinnant's `civil_from_days` algorithm for the date part).
fn utc_stamp(t: SystemTime) -> String {
    let secs = t
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let days = i64::try_from(secs / 86_400).unwrap_or(0);
    let (y, m, d) = civil_from_days(days);
    let tod = secs % 86_400;
    format!(
        "{y:04}{m:02}{d:02}-{:02}{:02}{:02}",
        tod / 3600,
        (tod / 60) % 60,
        tod % 60
    )
}

/// Days-since-epoch (1970-01-01) to (year, month, day), proleptic Gregorian.
const fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097); // [0, 146096]
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365; // [0, 399]
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    (if m <= 2 { y + 1 } else { y }, m as u32, d as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::perf::{AudioHealth, IntervalStats};

    #[test]
    fn civil_from_days_known_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(19_723), (2024, 1, 1)); // leap year start
        assert_eq!(civil_from_days(19_782), (2024, 2, 29)); // leap day
        assert_eq!(civil_from_days(20_605), (2026, 6, 1));
    }

    #[test]
    fn utc_stamp_formats_epoch() {
        assert_eq!(
            utc_stamp(SystemTime::UNIX_EPOCH + Duration::from_secs(86_399)),
            "19700101-235959"
        );
    }

    #[test]
    fn sanitize_label_strips_specials() {
        assert_eq!(
            sanitize_label("Super Mario Bros. (U)"),
            "Super_Mario_Bros___U_"
        );
        assert_eq!(sanitize_label(""), "no-rom");
    }

    #[test]
    fn csv_text_strips_separators() {
        assert_eq!(
            csv_text("display-sync, fell back\n"),
            "display-sync; fell back;"
        );
    }

    fn race_view() -> crate::perf::RacePerf {
        let cost = |ms: &[u64]| {
            let mut c = crate::perf::Cost::default();
            for &ms in ms {
                c.add(Duration::from_millis(ms));
            }
            c
        };
        crate::perf::RacePerf {
            race: "racing",
            frames: 77,
            ghost: "unchecked",
            ghost_late: 3,
            ghost_ahead: 45,
            ghost_frame: cost(&[1, 2, 3]),
            step: cost(&[4]),
            history: cost(&[5]),
            ui: cost(&[6]),
            panel_presents: 9,
        }
    }

    /// The turn a log is opened in is one that writes a row, and says so before anything
    /// is collected for it; and no turn that said no writes one, however late it is by
    /// then.
    #[test]
    fn a_turn_decides_once_whether_it_writes_a_row() {
        let tmp = tempfile::tempdir().unwrap();
        let mut log = PerfLogger::for_test(Duration::from_secs(3600), tmp.path().to_path_buf());
        assert!(!log.turn(false, "", PerfLogContext::default));
        assert!(log.turn(true, "", PerfLogContext::default), "just opened");
        log.record(&view());
        assert!(!log.turn(true, "", PerfLogContext::default));
        log.interval = Some(Duration::ZERO);
        assert!(log.turn(true, "", PerfLogContext::default));
        // The program keeps to it: `turn`, then what it collects, then the row.
        let src = include_str!("app.rs");
        let turn = src.split("fn post_produce_housekeeping(").nth(1).unwrap();
        let turn = turn.split("\n    }\n").next().unwrap();
        let at = |what: &str| turn.find(what).expect(what);
        assert!(at("let row = self.turn_perf_logger();") < at("self.perf_view_wanted()"));
        // The race is asked at every turn, before anything that hangs on a panel: a log
        // that stops with the panel closed stops the race's measuring too
        // (`race::tests::the_log_says_what_a_race_costs`).
        let asked = at("            let race_perf = emu.race_perf_row(logging, row);\n");
        let locked = at("let mut guard = self.emu.lock();");
        assert!(locked < asked && asked < at("if want_view"));
        assert!(!turn[locked..asked].contains("if "), "nothing it hangs on");
        assert!(asked < at("view.race = race_perf;"));
        assert!(at("view.race = race_perf;") < at("self.perf_logger.record(&perf_view)"));
        let record = &turn[..at("self.perf_logger.record(&perf_view)")];
        assert!(record.trim_end().ends_with("if row {"), "only then");
        assert_eq!(src.matches("perf_logger.record(").count(), 1);
    }

    /// A row is in the file as soon as it is written: whoever stops the program, or sees
    /// it crash, has it up to the last second.
    #[test]
    fn a_row_is_on_the_disk_while_the_log_is_open() {
        let tmp = tempfile::tempdir().unwrap();
        let mut log = PerfLogger::for_test(Duration::ZERO, tmp.path().to_path_buf());
        log.sync(true, "game", PerfLogContext::default);
        let path = log.active.as_ref().unwrap().path.clone();
        for rows in 1..4 {
            log.record(&view());
            let text = std::fs::read_to_string(&path).unwrap();
            let there = text.lines().filter(|l| !l.starts_with(['#', 'e'])).count();
            assert_eq!(there, rows);
            assert!(text.ends_with('\n'), "whole");
        }
    }

    fn view() -> PerfView {
        PerfView {
            produced: IntervalStats {
                count: 10,
                mean_ms: 16.64,
                p50_ms: 16.6,
                p95_ms: 16.7,
                p99_ms: 16.8,
                max_ms: 17.0,
            },
            audio: AudioHealth {
                queued_samples: 2880,
                sample_rate: 48_000,
                ..AudioHealth::default()
            },
            pacing: "display-sync".into(),
            present_mode: "Fifo".into(),
            ..PerfView::default()
        }
    }

    /// `row_due` (v3.4.0) answers what `record` would do, without writing:
    /// nothing is due while the log is closed, a fresh log is due its first
    /// row, and after a row nothing is due until the interval has passed. The
    /// caller builds the full view only when this (or an open panel) says so,
    /// so a `row_due` that stayed false would silently stop the log's rows.
    #[test]
    fn row_due_matches_what_record_would_write() {
        let tmp = std::env::temp_dir().join(format!("rustynes-perflog-due-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();

        let mut slow = PerfLogger::for_test(Duration::from_secs(3600), tmp.clone());
        assert!(!slow.row_due(), "a closed log is due nothing");
        slow.sync(true, "smb", PerfLogContext::default);
        assert!(slow.row_due(), "a fresh log is due its first row");
        slow.record(&view());
        assert!(!slow.row_due(), "within the interval, no row is due");
        slow.sync(false, "smb", PerfLogContext::default);
        assert!(!slow.row_due(), "a closed log is due nothing");

        let mut fast = PerfLogger::for_test(Duration::ZERO, tmp.clone());
        fast.sync(true, "smb", PerfLogContext::default);
        fast.record(&view());
        assert!(
            fast.row_due(),
            "with a zero interval the next row is due at once"
        );
        fast.sync(false, "smb", PerfLogContext::default);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// Full lifecycle: enable -> header + rows; ROM change -> rotation to a
    /// second file; disable -> closed. Runs in a temp cwd so the real
    /// project tree is untouched.
    #[test]
    fn logger_lifecycle_writes_header_and_rows() {
        let tmp = std::env::temp_dir().join(format!("rustynes-perflog-{}", std::process::id()));
        std::fs::create_dir_all(&tmp).unwrap();

        let mut lg = PerfLogger::for_test(Duration::ZERO, tmp.clone());
        let ctx = || PerfLogContext {
            rom_label: "smb".into(),
            rom_sha256: Some("ab".repeat(32)),
            settings: vec![("pacing_mode", "auto".into())],
        };
        lg.sync(true, "smb", ctx);
        assert!(lg.is_active());
        let path = lg.active.as_ref().unwrap().path.clone();
        lg.record(&view());
        lg.record(&view());

        // ROM change rotates to a new file.
        lg.sync(true, "kid_icarus", || PerfLogContext {
            rom_label: "kid_icarus".into(),
            ..PerfLogContext::default()
        });
        let path2 = lg.active.as_ref().unwrap().path.clone();
        assert_ne!(path, path2);
        lg.record(&view());
        lg.sync(false, "kid_icarus", PerfLogContext::default);
        assert!(!lg.is_active());

        let first = std::fs::read_to_string(&path).unwrap();
        assert!(first.contains("# rom = smb"));
        assert!(first.contains("# pacing_mode = auto"));
        assert!(first.contains("elapsed_s,fps,produced_mean_ms"));
        // Build a column-name -> index map from the header so the row checks
        // are order-independent (H8 added columns after `present_mode`).
        let header_line = first
            .lines()
            .find(|l| l.starts_with("elapsed_s,"))
            .expect("header row");
        let col: std::collections::HashMap<&str, usize> = header_line
            .split(',')
            .enumerate()
            .map(|(i, n)| (n, i))
            .collect();
        let rows: Vec<&str> = first
            .lines()
            .filter(|l| !l.starts_with('#') && !l.starts_with("elapsed_s"))
            .collect();
        assert_eq!(rows.len(), 2);
        let f0: Vec<&str> = rows[0].split(',').collect();
        let get = |name: &str| f0[col[name]];
        assert_eq!(get("fps"), "60.096"); // 1000 / 16.64
        assert_eq!(get("audio_queued_ms"), "60.00"); // 2880 / 48000
        assert_eq!(get("audio_queued_samples"), "2880");
        assert_eq!(get("audio_sample_rate"), "48000");
        assert_eq!(get("pacing"), "display-sync");
        assert_eq!(get("present_mode"), "Fifo");
        // H8 — the formerly-unlogged fields now have columns.
        assert_eq!(get("present_mode_fell_back"), "false");
        assert_eq!(get("gpu_ms"), "-"); // None in the test view
        assert!(col.contains_key("drc_ratio"));
        assert!(col.contains_key("run_ahead"));
        assert!(col.contains_key("rewind_frames"));

        let second = std::fs::read_to_string(&path2).unwrap();
        assert!(second.contains("# rom = kid_icarus"));

        let _ = std::fs::remove_dir_all(&tmp);
    }

    /// v1.5.0 "Lens" Workstream H8 — parity guard: every metric the
    /// Performance Monitor panel surfaces from a [`PerfView`] MUST have a CSV
    /// column, so the exporter and the live panel can't silently drift again
    /// (the v1.4.0-era drift this workstream fixed). When you add a panel
    /// readout, add its column to `columns()` and its name here.
    /// v2.3.3 F16/F23 — the VALUE half of the column check, split out of
    /// `csv_columns_cover_panel_metrics` when that test crossed the 100-line
    /// budget.
    ///
    /// Kept as a called helper rather than a second `#[test]` so the two halves
    /// cannot drift apart: a column added to the name list without a value
    /// assertion is exactly the gap this guards, and separating them into
    /// independent tests would make that gap easy to reintroduce.
    fn emitted_values_match_their_fields() {
        // Assert the VALUE, not just the name. `PerfView::default()`
        // leaves every counter at zero, so a column-name check passes even if the
        // field is wired to the wrong source or formatted wrongly; the name was
        // the only thing this test could see. Raised in review on PR #363, and it
        // is the same defect class as the F15 tests that had to be
        // mutation-checked: a test that cannot fail on the bug is decoration.
        let with_value = PerfView {
            present_discarded: 4321,
            runahead_toggles: 8765,
            runahead_engages: 21,
            runahead_releases: 34,
            thr_engage_cost_ms: 12.875,
            thr_release_cost_ms: 8.5,
            thr_release_pred_ms: 11.25,
            race: race_view(),
            ..PerfView::default()
        };
        let emitted = columns(&with_value)
            .into_iter()
            .find(|(n, _)| *n == "present_discarded")
            .map(|(_, v)| v);
        assert_eq!(
            emitted.as_deref(),
            Some("4321"),
            "present_discarded must emit its own field verbatim"
        );
        // v2.3.3 F21 — same treatment for the toggle counter. The name check
        // alone cannot tell a correctly-wired column from one reading the wrong
        // field, because `PerfView::default()` zeroes both. Raised in review on
        // PR #368 — the pattern was written for `present_discarded` an hour
        // earlier and not applied to the column added beside it.
        let toggles = columns(&with_value)
            .into_iter()
            .find(|(n, _)| *n == "runahead_toggles")
            .map(|(_, v)| v);
        assert_eq!(
            toggles.as_deref(),
            Some("8765"),
            "runahead_toggles must emit its own field verbatim"
        );
        // v2.3.3 F23 — and every column added since. This loop exists because
        // the value check was added for `present_discarded`, not generalised to
        // `runahead_toggles` (caught in review on PR #368), and then not
        // generalised again to these three — the same omission three times. A
        // table is harder to forget than a hand-written assertion per column.
        for (name, want) in [
            ("runahead_engages", "21"),
            ("runahead_releases", "34"),
            ("thr_engage_cost_ms", "12.875"),
            ("thr_release_cost_ms", "8.500"),
            ("thr_release_pred_ms", "11.250"),
            ("race", "racing"),
            ("race_frames", "77"),
            ("ghost", "unchecked"),
            ("ghost_late_frames", "3"),
            ("ghost_ahead_frames", "45"),
            ("ghost_frame_mean_ms", "2.000"),
            ("ghost_frame_max_ms", "3.000"),
            ("race_step_mean_ms", "4.000"),
            ("race_step_max_ms", "4.000"),
            ("history_mean_ms", "5.000"),
            ("history_max_ms", "5.000"),
            ("race_ui_mean_ms", "6.000"),
            ("race_ui_max_ms", "6.000"),
            ("race_panel_presents", "9"),
        ] {
            let got = columns(&with_value)
                .into_iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| v);
            assert_eq!(
                got.as_deref(),
                Some(want),
                "{name} must emit its own field verbatim"
            );
        }
    }

    #[test]
    fn csv_columns_cover_panel_metrics() {
        let names: std::collections::HashSet<&'static str> = columns(&PerfView::default())
            .into_iter()
            .map(|(n, _)| n)
            .collect();
        // The exhaustive set of `PerfView` metrics the panel renders
        // (`debugger/perf_panel.rs`). Interval stats expand to mean/p50/p95/
        // p99/max per series.
        for series in [
            "produced",
            "presented",
            "cost",
            "wait",
            "rui",
            "rgpu",
            "rtot",
            "rwait",
            "rwork",
            "rlock",
            "rcpu",
        ] {
            for stat in ["mean_ms", "p50_ms", "p95_ms", "p99_ms", "max_ms"] {
                let want = format!("{series}_{stat}");
                assert!(names.contains(want.as_str()), "missing column {want}");
            }
        }
        for want in [
            "fps",
            // pacer anomaly + present/produce beat
            "catchup_bursts",
            "snap_forwards",
            "presented_dups",
            "produced_dropped",
            // v2.3.3 display-tick arms
            "tick_ok",
            "tick_timeout",
            "tick_dropped",
            "runahead_toggles",
            "runahead_engages",
            "runahead_releases",
            "thr_engage_cost_ms",
            "thr_release_cost_ms",
            "thr_release_pred_ms",
            "present_discarded",
            // audio health row
            "audio_queued_ms",
            "audio_queued_samples",
            "audio_sample_rate",
            "underruns",
            "overrun_dropped",
            // H8 additions: DRC servo + latency, config/pacing state, GPU
            "drc_ratio",
            "audio_latency_target_ms",
            "target_ms",
            "gpu_ms",
            "pacing",
            "present_mode",
            "present_mode_fell_back",
            "run_ahead",
            "run_ahead_throttled",
            "rewind_enabled",
            "rewind_frames",
        ] {
            assert!(names.contains(want), "missing CSV column for `{want}`");
        }
        emitted_values_match_their_fields();

        // The header (built from `columns`) must have no duplicate column
        // names (a copy/paste hazard in the ordered list).
        let header: Vec<&'static str> = columns(&PerfView::default())
            .into_iter()
            .map(|(n, _)| n)
            .collect();
        let unique: std::collections::HashSet<&'static str> = header.iter().copied().collect();
        assert_eq!(header.len(), unique.len(), "duplicate CSV column name");
        // A data row must have exactly as many fields as the header.
        let row_fields = {
            use std::io::Write as _;
            let mut buf: Vec<u8> = Vec::new();
            {
                let mut w = BufWriter::new(&mut buf);
                write_row(&mut w, 1.0, &view()).unwrap();
                w.flush().unwrap();
            }
            String::from_utf8(buf).unwrap().trim().split(',').count()
        };
        assert_eq!(
            row_fields,
            header.len(),
            "data row field count != header column count"
        );
    }
}
