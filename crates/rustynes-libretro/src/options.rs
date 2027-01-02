//! The core options: one table, declared in whichever form the frontend
//! speaks, and read back into one [`OptionValues`] (v3.6.0,
//! `T-LIBRETRO-OPTIONS-V2`; the Vs. DIP switches, LR-03; the CPU overclock
//! and the sprite limit, `T-LIBRETRO-EMU-OPTIONS`), and the record of them a
//! save state carries ([`split_state`]).
//!
//! # Two declarations from one table
//!
//! libretro has three ways to declare options. This core uses two:
//!
//! * **Core Options v2** (`RETRO_ENVIRONMENT_SET_CORE_OPTIONS_V2`), when
//!   `RETRO_ENVIRONMENT_GET_CORE_OPTIONS_VERSION` reports 2 or more. It
//!   carries what the legacy form cannot: categories (a frontend shows
//!   each as a submenu), a sublabel per option, and a label per value, so
//!   the menu can say "On" while the stored value stays `enabled`.
//! * **`SET_VARIABLES`** (the "v0" form) for everything else, including a
//!   version-1 frontend: v1 adds sublabels but no categories, and every
//!   frontend that speaks v1 also accepts v0. A frontend that does not answer
//!   the version query at all reports 0 (`rust-libretro`'s
//!   `get_core_options_version`), so it gets v0, which is what this core sent
//!   every frontend before v3.6.0.
//!
//! libretro.h states that on a version-2 frontend `SET_CORE_OPTIONS_V2` "is
//! guaranteed to succeed" and that its return value says only whether the
//! frontend shows categories, so a `false` from it is not a refusal and does
//! not trigger the v0 form.
//!
//! Both declarations are built from [`OPTIONS`] and nothing else, so the keys,
//! values and defaults cannot differ between them; a test enumerates the keys
//! each path declares against the v3.5.0 list (`rustynes_four_score`), which
//! must survive unchanged because a frontend stores the user's choices by key.
//! The v0 string of the Four Score option is byte-for-byte the one v3.5.0
//! declared.
//!
//! # Lifetime
//!
//! libretro.h does not say how long a frontend may keep the pointers it is
//! handed, and RetroArch's handling differs per command (`docs/agents/
//! libretro.md`), so every pointer in both declarations points into a
//! process-lifetime [`OnceLock`]: built on first use, never freed, never
//! moved (the `Vec`s are not touched after construction, so their heap
//! buffers stay where the pointers say).

use rust_libretro::sys::{
    RETRO_NUM_CORE_OPTION_VALUES_MAX, retro_core_option_v2_category,
    retro_core_option_v2_definition, retro_core_option_value, retro_core_options_v2,
    retro_environment_t, retro_variable,
};
use std::ffi::{CStr, CString};
use std::sync::OnceLock;

/// The Four Score option's key (v2.8.1). Unchanged since: a frontend stores
/// the user's setting under it.
pub const FOUR_SCORE_KEY: &CStr = c"rustynes_four_score";
/// The CPU-multiplier overclock (`Nes::set_cpu_overclock`), v3.6.0.
pub const CPU_OVERCLOCK_KEY: &CStr = c"rustynes_cpu_overclock";
/// Draw the sprites beyond the eighth on a line
/// (`Nes::set_sprite_limit_disabled`), v3.6.0.
pub const SPRITE_LIMIT_KEY: &CStr = c"rustynes_remove_sprite_limit";
/// The per-game picture corrections (`rustynes_core::game_corrections`;
/// `Nes::set_coherent_midline_copy` for *Rad Racer*), v3.6.2. `enabled` (the
/// default) leaves each game at what the core chose at load; `disabled` turns
/// every correction off.
pub const GAME_CORRECTIONS_KEY: &CStr = c"rustynes_game_corrections";
/// The PPU open-bus decay (`Nes::set_open_bus_decay_cycles`), v3.7.4 (MD-3):
/// one of [`OPEN_BUS_DECAY_CHOICES`], by its value string.
pub const OPEN_BUS_DECAY_KEY: &CStr = c"rustynes_open_bus_decay";

/// The open-bus decay choices: `(value, label, NTSC CPU cycles)`, the
/// default first (v0 takes it from the first value). The value string is
/// what a frontend stores; a save state's options record carries a separate
/// code ([`OPEN_BUS_DECAY_RECORD_CODES`]), not this menu index.
pub const OPEN_BUS_DECAY_CHOICES: [(&CStr, &CStr, u32); 6] = [
    (
        c"21",
        c"21 ms (cold 2C02G, default)",
        rustynes_core::OPEN_BUS_DECAY_DEFAULT_NTSC_CYCLES,
    ),
    (c"4", c"4 ms (warm console)", 7_159),
    (c"8", c"8 ms (warm console)", 14_318),
    (c"12", c"12 ms (warm console)", 21_477),
    (c"30", c"30 ms (the wiki's upper bound)", 53_693),
    (
        c"559",
        c"559 ms (v3.7.3 and earlier)",
        rustynes_core::OPEN_BUS_DECAY_LEGACY_NTSC_CYCLES,
    ),
];

/// The byte each [`OPEN_BUS_DECAY_CHOICES`] entry is recorded as in byte 13
/// of a save state's options record, by menu index. Code 0 is the 559 ms
/// legacy choice because every record before v3.7.4 has 0 there and ran at
/// that decay (v3.7.4 review: binding byte 13 to the menu index would have
/// decoded every older state as 21 ms). The codes never change; a new choice
/// takes the next unused one.
pub const OPEN_BUS_DECAY_RECORD_CODES: [u8; 6] = [1, 2, 3, 4, 5, 0];

/// The late 2A03's unexpected reload DMA (`Nes::set_dmc_unexpected_reload`),
/// v3.8.0 (ACC-10).
pub const DMC_RELOAD_KEY: &CStr = c"rustynes_dmc_unexpected_reload";
/// The MMC5A in place of the letterless MMC5 (`Nes::set_mmc5_revision`),
/// v3.8.0 (AO-12).
pub const MMC5A_KEY: &CStr = c"rustynes_mmc5a";

/// Four screens for a cartridge whose header does not say it has them
/// (`rustynes_gamedb::set_player_mirroring`), v3.8.2
/// (`T-MIRRORING-SETTING-HOSTS`).
pub const MIRRORING_KEY: &CStr = c"rustynes_mirroring";

/// [`OPEN_BUS_DECAY_CHOICES`] as the `(value, label)` list an [`OptionSpec`]
/// takes.
const OPEN_BUS_DECAY_VALUES: &[(&CStr, &CStr)] = &[
    (OPEN_BUS_DECAY_CHOICES[0].0, OPEN_BUS_DECAY_CHOICES[0].1),
    (OPEN_BUS_DECAY_CHOICES[1].0, OPEN_BUS_DECAY_CHOICES[1].1),
    (OPEN_BUS_DECAY_CHOICES[2].0, OPEN_BUS_DECAY_CHOICES[2].1),
    (OPEN_BUS_DECAY_CHOICES[3].0, OPEN_BUS_DECAY_CHOICES[3].1),
    (OPEN_BUS_DECAY_CHOICES[4].0, OPEN_BUS_DECAY_CHOICES[4].1),
    (OPEN_BUS_DECAY_CHOICES[5].0, OPEN_BUS_DECAY_CHOICES[5].1),
];
/// The eight Vs. System DIP switches (LR-03), switch `n` =
/// `rustynes_vs_dip_<n>` = bit `n - 1` of `Nes::set_vs_dip`.
pub const VS_DIP_KEYS: [&CStr; 8] = [
    c"rustynes_vs_dip_1",
    c"rustynes_vs_dip_2",
    c"rustynes_vs_dip_3",
    c"rustynes_vs_dip_4",
    c"rustynes_vs_dip_5",
    c"rustynes_vs_dip_6",
    c"rustynes_vs_dip_7",
    c"rustynes_vs_dip_8",
];

/// One option, in the form both declarations are generated from.
pub struct OptionSpec {
    /// The key the frontend stores the value under.
    pub key: &'static CStr,
    /// The menu label without categories (v2 `desc`, and the v0 description).
    pub desc: &'static CStr,
    /// The menu label inside its category (v2 `desc_categorized`).
    pub desc_categorized: &'static CStr,
    /// The sublabel (v2 `info`; v0 has none).
    pub info: &'static CStr,
    /// The category key, one of [`CATEGORIES`].
    pub category: &'static CStr,
    /// `(value, label)`, the default first: v0 takes its default from the
    /// first value, so the order is the v0 contract.
    pub values: &'static [(&'static CStr, &'static CStr)],
}

impl OptionSpec {
    /// The default value: the first, as v0 requires.
    pub const fn default_value(&self) -> &'static CStr {
        self.values[0].0
    }
}

/// `(key, label, sublabel)` of each category.
pub const CATEGORIES: [(&CStr, &CStr, &CStr); 3] = [
    (
        c"input",
        c"Input",
        c"Controllers and adapters plugged into the console.",
    ),
    (
        c"emulation",
        c"Emulation",
        c"Changes to what the console does. A save state records them, so a loaded state, a netplay peer and a replay run with the setting it was made with.",
    ),
    (
        c"vs_system",
        c"Vs. System",
        c"The arcade cabinet's DIP switches. Only Vs. System games read them.",
    ),
];

/// The values of a Vs. DIP-switch option: the game database's factory
/// setting (the default, and what every release before v3.6.0 applied), or
/// the switch forced off or on. Three values per switch rather than one
/// 256-value list: a list is capped at 127 values
/// (`RETRO_NUM_CORE_OPTION_VALUES_MAX` less its terminator), and a menu of
/// eight on/off switches is how the cabinet's own bank reads.
const DIP_VALUES: &[(&CStr, &CStr)] = &[
    (c"database", c"Game default"),
    (c"off", c"Off"),
    (c"on", c"On"),
];

/// The values of the CPU overclock, `1..=MAX_CPU_OVERCLOCK`.
const OVERCLOCK_VALUES: &[(&CStr, &CStr)] = &[
    (c"1", c"x1 (stock)"),
    (c"2", c"x2"),
    (c"3", c"x3"),
    (c"4", c"x4"),
];

// The option offers exactly the multipliers the core accepts: a fifth value
// would be clamped to four by `Nes::set_cpu_overclock`, and a missing one
// would be unreachable.
const _: () = assert!(OVERCLOCK_VALUES.len() == rustynes_core::MAX_CPU_OVERCLOCK as usize);

/// A Vs. DIP-switch option.
const fn dip(
    key: &'static CStr,
    desc: &'static CStr,
    desc_categorized: &'static CStr,
) -> OptionSpec {
    OptionSpec {
        key,
        desc,
        desc_categorized,
        info: c"What each switch does depends on the game (its manual or operator card lists them). A game may read the switches only when it starts, so restart it after a change.",
        category: c"vs_system",
        values: DIP_VALUES,
    }
}

/// Every option the core declares, in menu order.
pub const OPTIONS: [OptionSpec; 16] = [
    OptionSpec {
        key: FOUR_SCORE_KEY,
        // The v0 description, unchanged from v3.5.0 so that frontend's
        // stored label and the v0 string stay what they were.
        desc: c"Four Score (players 3 and 4)",
        desc_categorized: c"Four Score (players 3 and 4)",
        info: c"Plugs in the Four Score adapter, so controllers 3 and 4 reach the game. Off by default, as on the console: a game that does not expect the adapter can read its signature.",
        category: c"input",
        values: &[(c"disabled", c"Off"), (c"enabled", c"On")],
    },
    OptionSpec {
        key: CPU_OVERCLOCK_KEY,
        desc: c"CPU Overclock",
        desc_categorized: c"CPU Overclock",
        info: c"Runs the CPU 2 to 4 times faster against an unchanged picture and sound, so a game that slows down gets more time per frame. No real console does this. It changes how a game plays, so a save state records it.",
        category: c"emulation",
        values: OVERCLOCK_VALUES,
    },
    OptionSpec {
        key: SPRITE_LIMIT_KEY,
        desc: c"Remove Sprite Limit",
        desc_categorized: c"Remove Sprite Limit",
        info: c"Draws the sprites beyond the eighth on a line, removing flicker. Picture only: the game sees the stock behaviour. Boards whose pattern reads have effects (MMC2, MMC4 and a few others) keep the limit.",
        category: c"emulation",
        values: &[(c"disabled", c"Off (8 per line)"), (c"enabled", c"On")],
    },
    OptionSpec {
        key: GAME_CORRECTIONS_KEY,
        desc: c"Per-Game Picture Corrections",
        desc_categorized: c"Per-Game Picture Corrections",
        info: c"A few games get a correction that hides a glitch the real console draws: Rad Racer's stray tiles at the right of the road and the horizon. Turn it off to see the console's own picture. A save state records it.",
        category: c"emulation",
        values: &[(c"enabled", c"On"), (c"disabled", c"Off (as the console)")],
    },
    OptionSpec {
        key: OPEN_BUS_DECAY_KEY,
        desc: c"PPU Open-Bus Decay",
        desc_categorized: c"PPU Open-Bus Decay",
        info: c"How long the PPU's data bus holds the last value before it reads back as 0. Real consoles take 3 to 30 ms, faster when warm; the default is a cold 2C02G's measured 21 ms. A save state records it.",
        category: c"emulation",
        values: OPEN_BUS_DECAY_VALUES,
    },
    OptionSpec {
        key: DMC_RELOAD_KEY,
        desc: c"Late 2A03: Repeated Sample Fetch",
        desc_categorized: c"Late 2A03: Repeated Sample Fetch",
        info: c"A bug of the RP2A03H and of RP2A03G chips made from 1990 on: a one-byte DPCM sample that ends just as the buffer empties is fetched and played twice. NTSC only. A save state records it.",
        category: c"emulation",
        values: &[(c"disabled", c"Off"), (c"enabled", c"On")],
    },
    OptionSpec {
        key: MMC5A_KEY,
        desc: c"MMC5A (Mapper 5)",
        desc_categorized: c"MMC5A (Mapper 5)",
        info: c"Runs mapper 5 games on the later MMC5A chip, which adds a hardware timer. No released game needs it; it is for homebrew. A save state records it.",
        category: c"emulation",
        values: &[(c"disabled", c"Off"), (c"enabled", c"On")],
    },
    OptionSpec {
        key: MIRRORING_KEY,
        desc: c"Screen Memory",
        desc_categorized: c"Screen Memory",
        info: c"A few cartridges carry memory for four screens, and some copies of them do not say so in their header, so walls or scenery come out wrong. Choose Four Screens for such a game and restart it. Any other game looks wrong with it. A save state records it.",
        category: c"emulation",
        values: &[
            (c"cartridge", c"As the cartridge says"),
            (c"four_screens", c"Four Screens"),
        ],
    },
    dip(VS_DIP_KEYS[0], c"Vs. DIP Switch 1", c"DIP Switch 1"),
    dip(VS_DIP_KEYS[1], c"Vs. DIP Switch 2", c"DIP Switch 2"),
    dip(VS_DIP_KEYS[2], c"Vs. DIP Switch 3", c"DIP Switch 3"),
    dip(VS_DIP_KEYS[3], c"Vs. DIP Switch 4", c"DIP Switch 4"),
    dip(VS_DIP_KEYS[4], c"Vs. DIP Switch 5", c"DIP Switch 5"),
    dip(VS_DIP_KEYS[5], c"Vs. DIP Switch 6", c"DIP Switch 6"),
    dip(VS_DIP_KEYS[6], c"Vs. DIP Switch 7", c"DIP Switch 7"),
    dip(VS_DIP_KEYS[7], c"Vs. DIP Switch 8", c"DIP Switch 8"),
];

/// What the options say, parsed. `Default` is every option at its default,
/// which is also what a frontend that answers no `GET_VARIABLE` gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
// One independent switch per menu entry; no two are states of one thing.
#[allow(clippy::struct_excessive_bools)]
pub struct OptionValues {
    /// `rustynes_four_score`.
    pub four_score: bool,
    /// `rustynes_cpu_overclock`, `1..=MAX_CPU_OVERCLOCK`.
    pub cpu_overclock: u8,
    /// `rustynes_remove_sprite_limit`.
    pub sprite_limit_disabled: bool,
    /// `rustynes_game_corrections` set to `disabled`.
    pub game_corrections_off: bool,
    /// `rustynes_open_bus_decay`, as an index into [`OPEN_BUS_DECAY_CHOICES`].
    pub open_bus_decay: u8,
    /// `rustynes_dmc_unexpected_reload`.
    pub dmc_unexpected_reload: bool,
    /// `rustynes_mmc5a`.
    pub mmc5a: bool,
    /// `rustynes_mirroring` set to `four_screens`.
    pub four_screens: bool,
    /// The switches forced by `rustynes_vs_dip_*`; bit `n` = switch `n + 1`.
    pub dip_mask: u8,
    /// The forced switches' positions, under `dip_mask` (bits outside it are
    /// zero).
    pub dip_value: u8,
}

impl Default for OptionValues {
    fn default() -> Self {
        Self::STOCK
    }
}

impl OptionValues {
    /// Every option at its default, as a `const` (the `retro_core!`
    /// instance is built in a `static`).
    pub const STOCK: Self = Self {
        four_score: false,
        cpu_overclock: 1,
        sprite_limit_disabled: false,
        game_corrections_off: false,
        open_bus_decay: 0,
        dmc_unexpected_reload: false,
        mmc5a: false,
        four_screens: false,
        dip_mask: 0,
        dip_value: 0,
    };

    /// Read every option through `get`, which answers a key with the
    /// frontend's value or `None`. An unknown value reads as the option's
    /// default rather than as something the menu never offered.
    pub fn read(mut get: impl FnMut(&CStr) -> Option<String>) -> Self {
        let mut out = Self::STOCK;
        out.four_score = get(FOUR_SCORE_KEY).as_deref() == Some("enabled");
        out.cpu_overclock = get(CPU_OVERCLOCK_KEY)
            .and_then(|v| v.parse::<u8>().ok())
            .filter(|k| (1..=rustynes_core::MAX_CPU_OVERCLOCK).contains(k))
            .unwrap_or(1);
        out.sprite_limit_disabled = get(SPRITE_LIMIT_KEY).as_deref() == Some("enabled");
        out.game_corrections_off = get(GAME_CORRECTIONS_KEY).as_deref() == Some("disabled");
        if let Some(v) = get(OPEN_BUS_DECAY_KEY)
            && let Some(i) = OPEN_BUS_DECAY_CHOICES
                .iter()
                .position(|(value, _, _)| value.to_str() == Ok(v.as_str()))
        {
            out.open_bus_decay = u8::try_from(i).unwrap_or(0);
        }
        out.dmc_unexpected_reload = get(DMC_RELOAD_KEY).as_deref() == Some("enabled");
        out.mmc5a = get(MMC5A_KEY).as_deref() == Some("enabled");
        out.four_screens = get(MIRRORING_KEY).as_deref() == Some("four_screens");
        for (bit, key) in VS_DIP_KEYS.iter().enumerate() {
            match get(key).as_deref() {
                Some("off") => out.dip_mask |= 1 << bit,
                Some("on") => {
                    out.dip_mask |= 1 << bit;
                    out.dip_value |= 1 << bit;
                }
                _ => {}
            }
        }
        out
    }

    /// The emulation options in words, for the log: the ones away from
    /// their defaults, or "stock".
    pub fn describe(self) -> String {
        let mut parts = Vec::new();
        if self.cpu_overclock != 1 {
            parts.push(format!("CPU overclock x{}", self.cpu_overclock));
        }
        if self.sprite_limit_disabled {
            parts.push("sprite limit removed".to_owned());
        }
        if self.game_corrections_off {
            parts.push("per-game corrections off".to_owned());
        }
        if self.open_bus_decay != 0 {
            parts.push(format!(
                "open-bus decay {} NTSC CPU cycles",
                self.open_bus_decay_cycles()
            ));
        }
        if self.dmc_unexpected_reload {
            parts.push("late-2A03 repeated sample fetch".to_owned());
        }
        if self.mmc5a {
            parts.push("MMC5A".to_owned());
        }
        if self.four_screens {
            parts.push("four screens".to_owned());
        }
        if self.four_score {
            parts.push("Four Score".to_owned());
        }
        if self.dip_mask != 0 {
            parts.push(format!(
                "Vs. DIP switches forced {:#04x} of {:#04x}",
                self.dip_value, self.dip_mask
            ));
        }
        if parts.is_empty() {
            "stock".to_owned()
        } else {
            parts.join(", ")
        }
    }

    /// The DIP-switch byte a cartridge whose database setting is `base` runs
    /// with: `base`, with the forced switches replaced.
    pub const fn dip_for(self, base: u8) -> u8 {
        (base & !self.dip_mask) | (self.dip_value & self.dip_mask)
    }

    /// The MMC5 die [`Self::mmc5a`] selects.
    pub const fn mmc5_revision(self) -> rustynes_core::rustynes_mappers::Mmc5Revision {
        use rustynes_core::rustynes_mappers::Mmc5Revision;
        if self.mmc5a {
            Mmc5Revision::Mmc5A
        } else {
            Mmc5Revision::Mmc5
        }
    }

    /// The open-bus decay this choice selects, in NTSC CPU cycles (an index
    /// out of range, which `read` and the record decoder never produce,
    /// reads as the default).
    pub const fn open_bus_decay_cycles(self) -> u32 {
        let i = self.open_bus_decay as usize;
        if i < OPEN_BUS_DECAY_CHOICES.len() {
            OPEN_BUS_DECAY_CHOICES[i].2
        } else {
            OPEN_BUS_DECAY_CHOICES[0].2
        }
    }
}

/// Bytes the options record adds to the end of a save state.
pub const STATE_TRAILER_LEN: usize = 16;

/// The record's first eight bytes. Chosen to be unlike anything the core's
/// state ends with: a single console's state ends in zero padding, and a
/// cabinet's in section bytes.
const TRAILER_MAGIC: &[u8; 8] = b"RNLROPTS";

/// The record's layout version, refused when unknown.
const TRAILER_VERSION: u8 = 1;

impl OptionValues {
    /// The record of the options that change what the console does, as the
    /// last [`STATE_TRAILER_LEN`] bytes of a save state:
    ///
    /// | bytes | content |
    /// | --- | --- |
    /// | 0-7 | `RNLROPTS` |
    /// | 8 | layout version, 1 |
    /// | 9 | bit 0: Four Score, bit 1: sprite limit removed, bit 2: per-game corrections off (v3.6.2), bit 3: late-2A03 repeated sample fetch, bit 4: MMC5A (both v3.8.0), bit 5: four screens (v3.8.2); others 0 |
    /// | 10 | CPU overclock, 1-4 |
    /// | 11 | Vs. DIP switches forced (mask) |
    /// | 12 | their positions (within the mask) |
    /// | 13 | open-bus decay, a code from [`OPEN_BUS_DECAY_RECORD_CODES`] (v3.7.4; every earlier record has 0, the 559 ms those builds ran) |
    /// | 14-15 | 0 |
    ///
    /// Every field is an option a netplay peer or a replay must share: what
    /// `rustynes_core::HardwareOptions` records for the desktop's movies and
    /// netplay handshake, restricted to what this core lets a user set.
    pub fn trailer(self) -> [u8; STATE_TRAILER_LEN] {
        let mut out = [0u8; STATE_TRAILER_LEN];
        out[..8].copy_from_slice(TRAILER_MAGIC);
        out[8] = TRAILER_VERSION;
        out[9] = u8::from(self.four_score)
            | (u8::from(self.sprite_limit_disabled) << 1)
            | (u8::from(self.game_corrections_off) << 2)
            | (u8::from(self.dmc_unexpected_reload) << 3)
            | (u8::from(self.mmc5a) << 4)
            | (u8::from(self.four_screens) << 5);
        out[10] = self.cpu_overclock;
        out[11] = self.dip_mask;
        out[12] = self.dip_value;
        out[13] = OPEN_BUS_DECAY_RECORD_CODES
            [self.open_bus_decay as usize % OPEN_BUS_DECAY_CHOICES.len()];
        out
    }

    /// Decode a record [`Self::trailer`] wrote, refusing any value the
    /// options cannot hold: the record comes from a file, or a netplay
    /// peer, and a value no menu offers is not one to run with.
    fn from_trailer(t: &[u8; STATE_TRAILER_LEN]) -> Result<Self, &'static str> {
        if t[8] != TRAILER_VERSION {
            return Err("an unknown options-record version");
        }
        if t[9] & !0b11_1111 != 0 {
            return Err("an unknown options flag");
        }
        if !(1..=rustynes_core::MAX_CPU_OVERCLOCK).contains(&t[10]) {
            return Err("a CPU overclock outside 1-4");
        }
        if t[12] & !t[11] != 0 {
            return Err("a DIP switch position outside the forced mask");
        }
        let Some(open_bus_decay) = OPEN_BUS_DECAY_RECORD_CODES
            .iter()
            .position(|&c| c == t[13])
            .and_then(|i| u8::try_from(i).ok())
        else {
            return Err("an unknown open-bus decay choice");
        };
        if t[14..] != [0, 0] {
            return Err("non-zero reserved bytes");
        }
        Ok(Self {
            four_score: t[9] & 1 != 0,
            sprite_limit_disabled: t[9] & 2 != 0,
            game_corrections_off: t[9] & 4 != 0,
            dmc_unexpected_reload: t[9] & 0b1000 != 0,
            mmc5a: t[9] & 0b1_0000 != 0,
            four_screens: t[9] & 0b10_0000 != 0,
            open_bus_decay,
            cpu_overclock: t[10],
            dip_mask: t[11],
            dip_value: t[12],
        })
    }
}

/// Split a save state into the core's own state and the options record at
/// its end.
///
/// `Ok((state, None))` for a state with no record, which is every state
/// written before v3.6.0: the whole slice is handed to the core, as before,
/// and the options stay as the menu has them. A record is recognised by its
/// magic in the last [`STATE_TRAILER_LEN`] bytes, zeros behind them not counted; an old single-console
/// state ends in zero padding there and a cabinet's in section data, so
/// neither can be mistaken for one. A record that is recognised but invalid
/// refuses the whole state.
///
/// # Errors
///
/// What is wrong with a recognised but invalid record.
pub fn split_state(slice: &[u8]) -> Result<(&[u8], Option<OptionValues>), &'static str> {
    let Some(at) = record_at(slice) else {
        return Ok((slice, None));
    };
    let Some(record) = slice[at..].first_chunk() else {
        return Ok((slice, None));
    };
    OptionValues::from_trailer(record).map(|o| (&slice[..at], Some(o)))
}

/// Where the record begins: [`STATE_TRAILER_LEN`] bytes before the end, or before the zeros that
/// a frontend put behind a state of an older version, whose size was smaller (v3.8.4).
fn record_at(slice: &[u8]) -> Option<usize> {
    let is_record = |&at: &usize| slice[at..].starts_with(TRAILER_MAGIC);
    let last = slice.len().checked_sub(STATE_TRAILER_LEN)?;
    if is_record(&last) {
        return Some(last);
    }
    // The record itself ends with zeros, and its ninth byte is not one.
    let end = slice.iter().rposition(|&byte| byte != 0)? + 1;
    let first = end.saturating_sub(STATE_TRAILER_LEN);
    (first..end.saturating_sub(TRAILER_MAGIC.len()).min(last))
        .rev()
        .find(is_record)
}

/// A `'static` table of raw pointers. The pointers lead only to `'static`
/// C strings and to the heap buffers of `Vec`s that are never touched after
/// construction, and nothing writes through them.
struct Frozen<T>(T);

// SAFETY: see the type's documentation: everything a `Frozen` points at is
// immutable for the life of the process, so sharing it across threads (the
// frontend may call from any one) reads nothing that can change.
unsafe impl<T> Sync for Frozen<T> {}
// SAFETY: as for `Sync`. `OnceLock` is `Sync` only for a `Send + Sync`
// value, hence this impl; the raw pointers inside are never written through
// and lead only to immutable data, so moving the owner to another thread
// hands it nothing that can change under it.
#[allow(clippy::non_send_fields_in_send_ty)]
unsafe impl<T> Send for Frozen<T> {}

/// The v2 declaration: categories and definitions, each terminated by an
/// all-null entry, and the struct pointing at both.
struct V2Tables {
    _categories: Vec<retro_core_option_v2_category>,
    _definitions: Vec<retro_core_option_v2_definition>,
    options: retro_core_options_v2,
}

/// The v0 declaration: the `"desc; default|other|..."` strings and the
/// null-key-terminated `retro_variable` array pointing at them.
struct V0Tables {
    _strings: Vec<CString>,
    variables: Vec<retro_variable>,
}

/// An all-null value entry: the terminator of a values list.
const NO_VALUE: retro_core_option_value = retro_core_option_value {
    value: std::ptr::null(),
    label: std::ptr::null(),
};

fn v2_tables() -> &'static V2Tables {
    static TABLES: OnceLock<Frozen<V2Tables>> = OnceLock::new();
    &TABLES
        .get_or_init(|| {
            let mut categories: Vec<_> = CATEGORIES
                .iter()
                .map(|(key, desc, info)| retro_core_option_v2_category {
                    key: key.as_ptr(),
                    desc: desc.as_ptr(),
                    info: info.as_ptr(),
                })
                .collect();
            categories.push(retro_core_option_v2_category {
                key: std::ptr::null(),
                desc: std::ptr::null(),
                info: std::ptr::null(),
            });
            let mut definitions: Vec<_> = OPTIONS
                .iter()
                .map(|spec| {
                    // One slot is kept for the terminator, so a list may hold
                    // at most `MAX - 1` values.
                    assert!(spec.values.len() < RETRO_NUM_CORE_OPTION_VALUES_MAX as usize);
                    let mut values = [NO_VALUE; RETRO_NUM_CORE_OPTION_VALUES_MAX as usize];
                    for (slot, (value, label)) in values.iter_mut().zip(spec.values) {
                        *slot = retro_core_option_value {
                            value: value.as_ptr(),
                            label: label.as_ptr(),
                        };
                    }
                    retro_core_option_v2_definition {
                        key: spec.key.as_ptr(),
                        desc: spec.desc.as_ptr(),
                        desc_categorized: spec.desc_categorized.as_ptr(),
                        info: spec.info.as_ptr(),
                        info_categorized: std::ptr::null(),
                        category_key: spec.category.as_ptr(),
                        values,
                        default_value: spec.default_value().as_ptr(),
                    }
                })
                .collect();
            definitions.push(retro_core_option_v2_definition {
                key: std::ptr::null(),
                desc: std::ptr::null(),
                desc_categorized: std::ptr::null(),
                info: std::ptr::null(),
                info_categorized: std::ptr::null(),
                category_key: std::ptr::null(),
                values: [NO_VALUE; RETRO_NUM_CORE_OPTION_VALUES_MAX as usize],
                default_value: std::ptr::null(),
            });
            // libretro.h declares the two pointers non-const, but the command
            // passes a `const struct retro_core_options_v2 *`: the frontend
            // only reads them.
            let options = retro_core_options_v2 {
                categories: categories.as_mut_ptr(),
                definitions: definitions.as_mut_ptr(),
            };
            Frozen(V2Tables {
                _categories: categories,
                _definitions: definitions,
                options,
            })
        })
        .0
}

fn v0_tables() -> &'static V0Tables {
    static TABLES: OnceLock<Frozen<V0Tables>> = OnceLock::new();
    &TABLES
        .get_or_init(|| {
            let strings: Vec<CString> = OPTIONS.iter().map(v0_string).collect();
            let mut variables: Vec<_> = OPTIONS
                .iter()
                .zip(&strings)
                .map(|(spec, value)| retro_variable {
                    key: spec.key.as_ptr(),
                    value: value.as_ptr(),
                })
                .collect();
            variables.push(retro_variable {
                key: std::ptr::null(),
                value: std::ptr::null(),
            });
            Frozen(V0Tables {
                _strings: strings,
                variables,
            })
        })
        .0
}

/// The v0 form of one option: `"<desc>; <default>|<value>|..."`. libretro.h
/// takes the first value as the default.
pub fn v0_string(spec: &OptionSpec) -> CString {
    let values: Vec<&str> = spec
        .values
        .iter()
        .map(|(value, _)| value.to_str().unwrap_or_default())
        .collect();
    let text = format!(
        "{}; {}",
        spec.desc.to_str().unwrap_or_default(),
        values.join("|")
    );
    // The parts are C string literals, so they hold no interior NUL.
    CString::new(text).unwrap_or_default()
}

/// Which form a declaration took.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Declared {
    /// `SET_CORE_OPTIONS_V2`; `categories` is what the frontend answered
    /// (whether it shows them), not whether it accepted the options.
    V2 { categories: bool },
    /// `SET_VARIABLES`, which the frontend accepted.
    V0,
    /// `SET_VARIABLES`, which the frontend refused.
    Refused,
}

/// Declare every option in the frontend's form: v2 when it reports a core
/// options version of 2 or more, otherwise v0.
///
/// # Safety
///
/// `cb` must be the frontend's environment callback, valid for the duration
/// of the call (as it is inside `retro_set_environment`).
pub unsafe fn declare(cb: retro_environment_t) -> Declared {
    // SAFETY: the caller guarantees `cb`; the version query passes a
    // `*mut c_uint` that `rust-libretro` owns for the call.
    let version = unsafe { rust_libretro::environment::get_core_options_version(cb) };
    if version >= 2 {
        // SAFETY: `cb` as above; the tables are `'static` and never move.
        let categories =
            unsafe { rust_libretro::environment::set_core_options_v2(cb, &v2_tables().options) };
        return Declared::V2 { categories };
    }
    // SAFETY: `cb` as above; a `'static`, null-key-terminated array.
    if unsafe { rust_libretro::environment::set_variables(cb, &v0_tables().variables) } {
        Declared::V0
    } else {
        Declared::Refused
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The v0 string of the one option v3.5.0 declared, byte for byte: a
    /// frontend that stored it compares against it.
    #[test]
    fn the_four_score_v0_string_is_the_v3_5_0_one() {
        assert_eq!(
            v0_string(&OPTIONS[0]).as_c_str(),
            c"Four Score (players 3 and 4); disabled|enabled"
        );
    }

    #[test]
    fn keys_are_unique_and_every_category_exists() {
        let mut keys: Vec<&CStr> = OPTIONS.iter().map(|o| o.key).collect();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), OPTIONS.len(), "duplicate option key");
        for spec in &OPTIONS {
            assert!(
                CATEGORIES.iter().any(|(k, _, _)| *k == spec.category),
                "{:?} names an undeclared category",
                spec.key
            );
            // libretro.h: valid key characters are [a-z, A-Z, 0-9, _, -].
            assert!(
                spec.key
                    .to_bytes()
                    .iter()
                    .all(|b| b.is_ascii_alphanumeric() || *b == b'_' || *b == b'-')
            );
        }
    }

    #[test]
    fn unanswered_and_unknown_values_read_as_the_defaults() {
        assert_eq!(OptionValues::read(|_| None), OptionValues::default());
        assert_eq!(
            OptionValues::read(|_| Some("maybe".to_owned())),
            OptionValues::default()
        );
        assert!(OptionValues::read(|_| Some("enabled".to_owned())).four_score);
    }

    #[test]
    fn dip_overrides_replace_only_the_forced_switches() {
        let v = OptionValues::read(|key| {
            (key == VS_DIP_KEYS[0])
                .then(|| "on".to_owned())
                .or_else(|| (key == VS_DIP_KEYS[7]).then(|| "off".to_owned()))
        });
        assert_eq!((v.dip_mask, v.dip_value), (0x81, 0x01));
        assert_eq!(v.dip_for(0x80), 0x01, "switch 8 forced off, 1 forced on");
        assert_eq!(
            v.dip_for(0x7E),
            0x7F,
            "the unforced switches keep the database's"
        );
        assert_eq!(OptionValues::STOCK.dip_for(0xA5), 0xA5);
    }

    #[test]
    fn the_overclock_reads_only_values_the_core_accepts() {
        for (text, k) in [("1", 1), ("2", 2), ("4", 4), ("0", 1), ("5", 1), ("x2", 1)] {
            let v = OptionValues::read(|key| (key == CPU_OVERCLOCK_KEY).then(|| text.to_owned()));
            assert_eq!(v.cpu_overclock, k, "{text:?}");
        }
        let v = OptionValues::read(|key| (key == SPRITE_LIMIT_KEY).then(|| "enabled".to_owned()));
        assert!(v.sprite_limit_disabled);
    }

    /// v3.6.2: per-game corrections are on unless the option says
    /// `disabled`; any other value reads as the default.
    #[test]
    fn game_corrections_turn_off_only_on_disabled() {
        const { assert!(!OptionValues::STOCK.game_corrections_off) };
        for (text, off) in [("disabled", true), ("enabled", false), ("bogus", false)] {
            let v =
                OptionValues::read(|key| (key == GAME_CORRECTIONS_KEY).then(|| text.to_owned()));
            assert_eq!(v.game_corrections_off, off, "{text:?}");
        }
    }

    /// v3.7.4 (MD-3): the open-bus decay option reads by value string and
    /// defaults to the cold 2C02G reading; a pre-v3.7.4 record (byte 13
    /// zero) decodes as the 559 ms those builds ran, not as the new default.
    #[test]
    fn the_open_bus_decay_option_reads_and_records_its_choice() {
        assert_eq!(
            OptionValues::STOCK.open_bus_decay_cycles(),
            rustynes_core::OPEN_BUS_DECAY_DEFAULT_NTSC_CYCLES
        );
        for (i, (value, _, cycles)) in OPEN_BUS_DECAY_CHOICES.iter().enumerate() {
            let v = OptionValues::read(|key| {
                (key == OPEN_BUS_DECAY_KEY).then(|| value.to_str().unwrap().to_owned())
            });
            assert_eq!(usize::from(v.open_bus_decay), i, "{value:?}");
            assert_eq!(v.open_bus_decay_cycles(), *cycles);
            let mut state = vec![0u8; 8];
            state.extend_from_slice(&v.trailer());
            assert_eq!(split_state(&state).unwrap().1, Some(v));
        }
        let mut old = vec![0u8; 8];
        old.extend_from_slice(&OptionValues::STOCK.trailer());
        let at = old.len() - STATE_TRAILER_LEN + 13;
        old[at] = 0;
        let legacy = split_state(&old).unwrap().1.unwrap();
        assert_eq!(
            legacy.open_bus_decay_cycles(),
            rustynes_core::OPEN_BUS_DECAY_LEGACY_NTSC_CYCLES,
            "a v3.7.3 record runs at the decay it was saved under"
        );
        assert_eq!(OptionValues::STOCK.trailer()[13], 1, "the default's code");
        let bogus = OptionValues::read(|key| (key == OPEN_BUS_DECAY_KEY).then(|| "17".to_owned()));
        assert_eq!(
            bogus.open_bus_decay, 0,
            "an unknown value reads as the default"
        );
        // The default is the first value, as v0 requires.
        let spec = OPTIONS
            .iter()
            .find(|o| o.key == OPEN_BUS_DECAY_KEY)
            .unwrap();
        assert_eq!(spec.default_value(), c"21");
    }

    /// v3.8.0: the two chip-revision options are off by default, read from
    /// their own keys, and absent (off) in every earlier record.
    #[test]
    fn the_chip_revision_options_default_off_and_read_their_keys() {
        use rustynes_core::rustynes_mappers::Mmc5Revision;
        let only = |wanted: &'static CStr| {
            OptionValues::read(|key| (key == wanted).then(|| "enabled".to_owned()))
        };
        let stock = OptionValues::STOCK;
        assert!(!stock.dmc_unexpected_reload && !stock.mmc5a);
        assert_eq!(stock.mmc5_revision(), Mmc5Revision::Mmc5);
        assert_eq!(
            only(DMC_RELOAD_KEY),
            OptionValues {
                dmc_unexpected_reload: true,
                ..stock
            }
        );
        let mmc5a = only(MMC5A_KEY);
        assert_eq!(
            mmc5a,
            OptionValues {
                mmc5a: true,
                ..stock
            }
        );
        assert_eq!(mmc5a.mmc5_revision(), Mmc5Revision::Mmc5A);
        for key in [DMC_RELOAD_KEY, MMC5A_KEY] {
            let spec = OPTIONS.iter().find(|o| o.key == key).unwrap();
            assert_eq!(spec.default_value(), c"disabled");
        }
    }

    /// v3.8.2: four screens are for the player to choose, and nothing but the
    /// value the menu offers chooses them.
    #[test]
    fn the_four_screen_option_defaults_off_and_reads_its_key() {
        let read = |text: Option<&str>| {
            OptionValues::read(|key| (key == MIRRORING_KEY).then(|| text.map(str::to_owned))?)
        };
        for text in [None, Some("cartridge"), Some("enabled")] {
            assert_eq!(read(text), OptionValues::STOCK, "{text:?}");
        }
        let four = read(Some("four_screens"));
        assert!(four.four_screens && four != OptionValues::STOCK);
        assert_eq!(four.describe(), "four screens");
        let spec = OPTIONS.iter().find(|o| o.key == MIRRORING_KEY).unwrap();
        assert_eq!(spec.default_value(), c"cartridge");
        assert!(spec.values.iter().any(|v| v.0 == c"four_screens"));
    }

    #[test]
    fn the_state_record_round_trips_and_refuses_what_no_menu_offers() {
        let options = OptionValues {
            four_score: true,
            cpu_overclock: 3,
            sprite_limit_disabled: true,
            game_corrections_off: true,
            open_bus_decay: 5,
            dmc_unexpected_reload: true,
            mmc5a: true,
            four_screens: true,
            dip_mask: 0x81,
            dip_value: 0x01,
        };
        let mut state = vec![7u8; 40];
        state.extend_from_slice(&options.trailer());
        let (core, back) = split_state(&state).expect("valid");
        assert_eq!(
            core,
            &[7u8; 40][..],
            "the core gets everything before the record"
        );
        assert_eq!(back, Some(options));

        // A state with no record, as every state before v3.6.0: untouched.
        let old = vec![0u8; 64];
        assert_eq!(split_state(&old), Ok((&old[..], None)));
        assert_eq!(split_state(&[1, 2, 3]), Ok((&[1u8, 2, 3][..], None)));

        for (byte, value, why) in [
            (8, 2, "version"),
            (9, 0x40, "flag"), // bits 0-5 are in use since v3.8.2; bit 6 is not
            (10, 0, "overclock"),
            (10, 5, "overclock"),
            (12, 0x02, "DIP position"),
            (13, 6, "open-bus decay choice"),
            (14, 1, "reserved"),
            (15, 1, "reserved"),
        ] {
            let mut bad = state.clone();
            let at = bad.len() - STATE_TRAILER_LEN + byte;
            bad[at] = value;
            assert!(split_state(&bad).is_err(), "{why}: byte {byte} = {value}");
        }
    }
}
