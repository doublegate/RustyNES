// SPDX-License-Identifier: GPL-3.0-or-later
//! How many frames of a game a display that has just drawn a picture owes (v3.8.3).
//!
//! The iOS app runs the game from the display's own clock. This was Swift until v3.8.3,
//! where nothing here could test it, and it knew one console: every game ran at 60
//! pictures a second, so a PAL game ran a fifth too fast and made more sound than the
//! device could play.

use std::sync::Mutex;

/// A display interval this close to a console frame, as a part of it, counts as the same
/// rate. The sound's rate control takes up one percent, so this has to stay below it: 60 Hz
/// and an NTSC game are 0.2 % apart, 48 Hz and a PAL game 4 %.
const SAME_RATE: f64 = 0.005;
/// The most frames for one picture, so that a hitch is not followed by a burst.
const MOST_AT_ONCE: u32 = 2;
/// How many frames may be owed. A slow patch is not caught up without end.
const MOST_OWED: f64 = 4.0;
/// A longer gap than this (seconds) is no slow frame but a pause.
const PAUSE: f64 = 0.25;

/// The frames owed so far, in seconds, and when that was last counted.
#[derive(Default)]
struct Owed {
    seconds: f64,
    at: Option<f64>,
}

/// Paces a game by the pictures a display draws.
///
/// Where the display draws as often as the console does, within half a percent (60 Hz and
/// an NTSC game), each picture gets exactly one frame: none is ever doubled or dropped,
/// and the sound's rate control takes up the difference. On any other pair the frames
/// are counted by the clock.
#[derive(uniffi::Object, Default)]
pub struct FramePacer {
    owed: Mutex<Owed>,
}

#[uniffi::export]
impl FramePacer {
    /// A pacer that owes nothing.
    #[uniffi::constructor]
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Forget what is owed: the game was paused.
    pub fn reset(&self) {
        *self.lock() = Owed::default();
    }

    /// How many frames to run now.
    ///
    /// `timestamp` is when the display draws, in seconds; `interval` how long until it
    /// draws again; `period_nanos` one frame of the game
    /// (`NesController::frame_period_nanos`).
    pub fn frames_due(&self, timestamp: f64, interval: f64, period_nanos: u64) -> u32 {
        // A u64 of nanoseconds that a frame lasts is far below 2^52.
        #[allow(clippy::cast_precision_loss)]
        let period = period_nanos.max(1) as f64 / 1e9;
        let mut owed = self.lock();
        let last = owed.at.replace(timestamp);
        if (interval - period).abs() < period * SAME_RATE {
            owed.seconds = 0.0;
            return 1;
        }
        let passed = last.map_or(0.0, |last| timestamp - last);
        owed.seconds += if (0.0..=PAUSE).contains(&passed) {
            passed
        } else {
            period
        };
        let mut due = 0;
        while owed.seconds >= period && due < MOST_AT_ONCE {
            owed.seconds -= period;
            due += 1;
        }
        owed.seconds = owed.seconds.min(period * MOST_OWED);
        drop(owed);
        due
    }
}

impl FramePacer {
    fn lock(&self) -> std::sync::MutexGuard<'_, Owed> {
        self.owed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NTSC: u64 = 16_639_267;
    const PAL: u64 = 19_997_200;

    /// The frames that `pictures` of a display at `hz` give, one by one.
    fn run(pacer: &FramePacer, hz: f64, pictures: u32, period: u64) -> Vec<u32> {
        (0..pictures)
            .map(|n| pacer.frames_due(100.0 + f64::from(n) / hz, 1.0 / hz, period))
            .collect()
    }

    #[test]
    fn an_ntsc_game_on_a_60_hz_display_gets_one_frame_a_picture() {
        let frames = run(&FramePacer::new(), 60.0, 600, NTSC);
        assert!(frames.iter().all(|&f| f == 1));
    }

    /// Ten seconds on the displays there are. Until v3.8.3 a PAL game got 600 at 60 Hz.
    #[test]
    fn ten_seconds_have_the_consoles_number_of_frames() {
        for (hz, period, expected) in [
            (60u32, PAL, 500u32),
            (120, PAL, 500),
            (50, PAL, 500),
            (120, NTSC, 601),
            (80, NTSC, 601),
            (48, NTSC, 601),
            (48, PAL, 500), // near its rate, and further off than the sound can take up
        ] {
            let tenth = run(&FramePacer::new(), f64::from(hz), hz * 10, period);
            let sum: u32 = tenth.iter().sum();
            assert!(sum.abs_diff(expected) <= 2, "{hz} Hz, {period}: {sum}");
            assert!(tenth.iter().all(|&f| f <= MOST_AT_ONCE));
        }
    }

    /// A pause is not made up for, and a slow patch only a little.
    #[test]
    fn a_gap_is_not_replayed() {
        let pacer = FramePacer::new();
        run(&pacer, 120.0, 10, NTSC);
        assert!(pacer.frames_due(500.0, 1.0 / 120.0, NTSC) <= 1);
        // Two seconds at 10 pictures a second, then the display is well again.
        let slow = run(&pacer, 10.0, 20, NTSC);
        assert!(slow.iter().all(|&f| f <= MOST_AT_ONCE));
        let after: u32 = (0..120)
            .map(|n| pacer.frames_due(102.0 + f64::from(n) / 120.0, 1.0 / 120.0, NTSC))
            .sum();
        assert!(after <= 60 + 5, "{after}");
        pacer.reset();
        assert_eq!(pacer.frames_due(1.0, 1.0 / 120.0, NTSC), 0);
    }
}
