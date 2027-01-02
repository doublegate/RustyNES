//! Wire messages exchanged between two netplay peers.
//!
//! [`NetMessage`] is the network-agnostic protocol unit. A [`Transport`]
//! (see [`crate::transport`]) is responsible only for moving these between
//! peers; it never interprets them. Stage 2's UDP transport will serialize
//! these to bytes (a `to_bytes`/`from_bytes` pair is provided here so the
//! UDP layer has a canonical, versioned encoding to plug into) and the
//! session logic stays unchanged.
//!
//! [`Transport`]: crate::transport::Transport

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use rustynes_core::Nes;

/// v2.9.8 — what two peers must share to run one timeline: the ROM and the
/// machine configuration.
///
/// Until v2.9.8 the handshake compared only the ROM hash, so two peers on the
/// same game with different emulation options -- one on the Famicom model,
/// one with a seeded power-on RAM, one with a Game Genie code -- connected and
/// then desynced at the first frame the difference reached. Since v2.9.8
/// [`Nes::rom_sha256`] also excludes the 16-byte header, so two differently
/// corrected headers (another region, mapper or mirroring) shared a ROM hash
/// too. `config_hash` covers both: it is [`rustynes_core::config_digest`],
/// SHA-256 over the region, the parsed cartridge board and every
/// [`rustynes_core::HardwareOptions`] field.
///
/// The two hashes are kept apart, rather than folded into one, so a refusal
/// can say which kind of difference it is: another game, or the same game set
/// up differently.
///
/// # Refuse, do not adopt
///
/// Peers whose `config_hash` differs refuse to connect
/// ([`IdentityMismatch::Config`]); the guest does not adopt the host's
/// options. Adoption would mean the session silently rewriting the guest's
/// console model, RAM fill or cheats -- the same silent change this check
/// exists to stop, made in the other direction -- and several options act
/// only at power-on, so adopting them would also need a coordinated
/// re-power-on of the guest after the handshake. A refusal that tells both
/// players to match their settings is explicit and costs one retry.
///
/// # The emulator itself (v3.0.0, ADR 0045)
///
/// Two peers can agree on the game and every option and still emulate it
/// differently, when an accuracy fix lies between their versions. `epoch` is
/// [`rustynes_core::EMULATION_EPOCH`], checked before the hashes, and a
/// difference is refused as [`IdentityMismatch::Emulator`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SessionIdentity {
    /// v3.0.0 — [`rustynes_core::EMULATION_EPOCH`]: which emulator behaviour.
    pub epoch: u32,
    /// [`Nes::rom_sha256`] — which game.
    pub rom_hash: [u8; 32],
    /// [`rustynes_core::config_digest`] — which machine runs it.
    pub config_hash: [u8; 32],
}

/// What two peers' [`SessionIdentity`] values disagree on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdentityMismatch {
    /// v3.0.0 (ADR 0045) — a version of `RustyNES` that emulates differently.
    /// `theirs` is the peer's emulation epoch, or `None` when the peer
    /// predates the epoch (it announced protocol 4 or 5, v2.9.9 or earlier).
    Emulator {
        /// This build's [`rustynes_core::EMULATION_EPOCH`].
        ours: u32,
        /// The peer's epoch, if it sent one.
        theirs: Option<u32>,
    },
    /// Different games.
    Rom,
    /// The same game on a differently configured machine (emulation options,
    /// region or cartridge header).
    Config,
}

/// v3.0.0 (ADR 0045) — the one wording for an
/// [`IdentityMismatch::Emulator`] refusal, shared by every error type and
/// frontend so the players read the same sentence everywhere.
#[must_use]
pub fn emulator_mismatch_text(ours: u32, theirs: Option<u32>) -> String {
    theirs.map_or_else(
        || {
            String::from(
                "the peer runs an older version of RustyNES (v2.9.9 or earlier) that \
                 emulates differently; both players need the same version",
            )
        },
        |theirs| {
            format!(
                "the peer runs a version of RustyNES that emulates differently (emulation \
                 epoch {theirs}; this one is {ours}); both players need versions with the \
                 same epoch"
            )
        },
    )
}

/// v3.8.4 — what a player reads for [`IdentityMismatch::Config`], in every host.
pub const CONFIG_MISMATCH_TEXT: &str = "the other player runs this game with different \
     emulation settings (console model, power-on RAM, die revisions, overclock, Four Score, \
     Vs. settings, Game Genie codes, region or header) or, if it is a disk, with another \
     save on it; match them and connect again";

/// v3.0.0 — what a received [`NetMessage::Sync`] means for the handshake
/// ([`SessionIdentity::check_sync`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncVerdict {
    /// Not `RustyNES`'s handshake (an unknown magic, a stray or corrupt
    /// datagram): ignore it, as before.
    Ignore,
    /// Our protocol, and the identities agree.
    Accept,
    /// Refuse the peer, for this reason.
    Refuse(IdentityMismatch),
}

impl SessionIdentity {
    /// Build from explicit hashes (tests, or a host that computed them
    /// elsewhere).
    /// The epoch is this build's [`rustynes_core::EMULATION_EPOCH`]; set the
    /// public field to model another build.
    #[must_use]
    pub const fn new(rom_hash: [u8; 32], config_hash: [u8; 32]) -> Self {
        Self {
            epoch: rustynes_core::EMULATION_EPOCH,
            rom_hash,
            config_hash,
        }
    }

    /// The identity of the machine `nes` is right now. Take it after the
    /// host's options are applied and before the session starts; a change
    /// made afterwards is not covered by the handshake (the periodic desync
    /// checksum is what catches it then).
    ///
    /// Of a disk game the disk is part of it, as it is in the drive, and which side is
    /// inserted (v3.8.4): a disk is
    /// its own save, a match starts with it as it is, and the ROM hash is that of the
    /// original one. Two players with saves of their own were let in, and their machines
    /// then parted.
    ///
    /// So v3.8.4 and v3.8.3 have no match with a disk between them, whatever the disks are.
    #[must_use]
    pub fn of(nes: &Nes) -> Self {
        let mut config_hash = rustynes_core::config_digest(nes);
        if nes.disk_side_count() != 0 {
            let mut disk = nes.disk_image_bytes();
            // The power cycle that begins a match leaves the side in the drive, or none.
            let side = nes
                .inserted_disk_side()
                .map_or(u64::MAX, |side| side as u64);
            disk.extend(side.to_le_bytes());
            let disk = fnv1a64(&disk).to_le_bytes();
            for (byte, of_disk) in config_hash.iter_mut().zip(disk) {
                *byte ^= of_disk;
            }
        }
        Self {
            epoch: rustynes_core::EMULATION_EPOCH,
            rom_hash: *nes.rom_sha256(),
            config_hash,
        }
    }

    /// Compare a peer's announced identity with ours. The emulator epoch is
    /// checked first, then the ROM: the more fundamental the difference, the
    /// more useful its message (no setting can reconcile two emulators).
    ///
    /// # Errors
    ///
    /// What differs.
    pub fn check(&self, peer: &Self) -> Result<(), IdentityMismatch> {
        if peer.epoch != self.epoch {
            Err(IdentityMismatch::Emulator {
                ours: self.epoch,
                theirs: Some(peer.epoch),
            })
        } else if peer.rom_hash != self.rom_hash {
            Err(IdentityMismatch::Rom)
        } else if peer.config_hash != self.config_hash {
            Err(IdentityMismatch::Config)
        } else {
            Ok(())
        }
    }

    /// v3.0.0 — the one decision every handshake site makes on a received
    /// `Sync`, kept here so the sites cannot disagree.
    ///
    /// Our magic: [`Self::check`] decides. One of `RustyNES`'s own older
    /// magics (protocol 4 `"RNES"`, protocol 5 `"RNE5"`): refused as another
    /// emulator version. Until v3.0.0 those were ignored like any foreign
    /// datagram, so a session across versions simply timed out with no
    /// reason. Anything else: ignored, as before.
    #[must_use]
    pub fn check_sync(&self, magic: u32, peer: &Self) -> SyncVerdict {
        if magic == NetMessage::SYNC_MAGIC {
            match self.check(peer) {
                Ok(()) => SyncVerdict::Accept,
                Err(why) => SyncVerdict::Refuse(why),
            }
        } else if NetMessage::OLDER_SYNC_MAGICS.contains(&magic) {
            // Protocols 6 to 9 carry their epoch, so the reason can name
            // it; protocols 4 and 5 have none.
            let theirs = matches!(
                magic,
                NetMessage::PROTOCOL_6_SYNC_MAGIC
                    | NetMessage::PROTOCOL_7_SYNC_MAGIC
                    | NetMessage::PROTOCOL_8_SYNC_MAGIC
                    | NetMessage::PROTOCOL_9_SYNC_MAGIC
            )
            .then_some(peer.epoch);
            SyncVerdict::Refuse(IdentityMismatch::Emulator {
                ours: self.epoch,
                theirs,
            })
        } else {
            SyncVerdict::Ignore
        }
    }
}

/// Protocol version. Bumped if the wire layout of [`NetMessage`] changes so
/// the [`NetMessage::SYNC_MAGIC`] handshake can reject mismatched peers.
///
/// `2` (v2.5.0): [`NetMessage::Input`] gained a `player: u8` field so a peer
/// can tag which player index an input belongs to — the N-player (up to 4)
/// rollback generalization. The wire layout of `Input` changed (one extra
/// byte), so peers running the v1 (2-player) layout would mis-parse it; the
/// version bump documents that.
///
/// `3` (v2.6.0): added [`NetMessage::Roster`] — the host distributes the full
/// peer roster (each peer's [`SocketAddr`] + player
/// index) to every joiner so an N-peer UDP session can form the fully-connected
/// mesh. The new variant carries a new tag byte; older peers' [`from_bytes`]
/// rejects the unknown tag cleanly (returns `None`), so a v2 peer simply drops
/// a v3 `Roster` rather than mis-parsing it.
///
/// `5` (v2.9.8): [`NetMessage::Sync`] carries a [`SessionIdentity`] -- the
/// ROM hash plus a 32-byte configuration hash -- instead of the ROM hash
/// alone, under a new magic (`"RNE5"`, [`NetMessage::SYNC_MAGIC`]). A v4 `Sync`
/// is 32 bytes shorter and decodes to `None`, and a v4 peer rejects v5's
/// magic, so neither side mistakes the other for a match; they never sync.
///
/// `6` (v3.0.0, ADR 0045): [`SessionIdentity`] gains the emulation epoch, so
/// a `Sync` is 4 bytes longer, under the magic `"RNE6"`. A v5 or v4 `Sync`
/// still decodes (each at exactly its own length, under its own magic) so the
/// handshake can refuse it *with a reason*, "another emulator version",
/// instead of ignoring it until the session times out
/// ([`SessionIdentity::check_sync`]). A v5 peer ignores our magic, as v4
/// ignored v5's, so on its side the session still times out.
///
/// `7` (v3.1.0): the `Sync` LAYOUT is protocol 6's (72 bytes), under the
/// magic `"RNE7"`. What changed is the configuration hash's input: the
/// [`rustynes_core::HardwareOptions`] encoding gained the CPU-multiplier
/// overclock and the sprite-limit option (`T-CPU-OVERCLOCK`,
/// `T-SPRITE-LIMIT`), so two peers with identical settings on v3.0.x and
/// v3.1.0 hash them differently. Without a new magic a v3.0.x peer would be
/// refused as "settings differ", a wrong reason; under `"RNE7"` its `"RNE6"`
/// is one of [`NetMessage::OLDER_SYNC_MAGICS`] and it is refused as another
/// emulator version, naming its epoch (protocol 6 carries it).
///
/// `8` (v3.2.0): [`NetMessage::InputBatch`] (tag 6) -- a run of consecutive
/// inputs for one player in one datagram, which the retransmit window now
/// sends instead of one `Input` per frame. The `Sync` layout is unchanged
/// (72 bytes), under the magic `"RNE8"`; a v3.1.x peer's `"RNE7"` joins
/// [`NetMessage::OLDER_SYNC_MAGICS`] and is refused as another emulator
/// version, naming its epoch, because it could not decode a batch: its
/// [`from_bytes`] drops tag 6, so every retransmission would be lost.
///
/// `9` (v3.4.0, ADR 0046): every native datagram after the handshake is
/// **sealed** (`crate::auth`): a marker, the sender, a sequence number, the
/// message, and an HMAC-SHA-256 tag under a per-session key. The key comes
/// from a random 16-byte share each peer sends in its handshake `Sync`, so the
/// `Sync` layout grows to 88 bytes under the magic `"RNE9"`, and a
/// [`NetMessage::Roster`] entry carries each peer's share. The gameplay digest
/// a [`NetMessage::Checksum`] carries changed too (a faster framebuffer
/// checksum, `crate::framebuffer_digest`), so two builds hash the same frame
/// differently, and an [`NetMessage::InputAck`] names the acknowledging
/// player (a mesh retransmits to the least-acknowledged peer). A
/// v3.2.x/v3.3.x peer's `"RNE8"` joins
/// [`NetMessage::OLDER_SYNC_MAGICS`] and is refused as another emulator
/// version, naming its epoch: it neither seals nor opens a sealed datagram.
///
/// `10` (v3.7.0, `T-NETPLAY-DESYNC-FORENSICS` and `T-NETPLAY-EDGE-SPECTATE`):
/// three opt-in desync-forensics messages ([`NetMessage::StateDigest`],
/// [`NetMessage::ForensicChunk`], [`NetMessage::ForensicAck`], tags 7 to 9,
/// `crate::forensics`) and the edge-relayed spectator's checkpoint join
/// (tags 10 and 11, `crate::edge`). The `Sync` layout is protocol 9's (88
/// bytes), under the magic `"RN10"`. A v3.4.x-v3.6.x peer's `"RNE9"` joins
/// [`NetMessage::OLDER_SYNC_MAGICS`] and is refused as another emulator
/// version, naming its epoch: it would drop the new tags, so a forensics
/// exchange with it would wait for material that never comes.
///
/// [`from_bytes`]: NetMessage::from_bytes
pub const PROTOCOL_VERSION: u32 = 10;

/// v3.4.0 (protocol 9) — the length of one peer's handshake key share, the
/// random contribution it makes to the session's datagram key (`crate::auth`).
pub const KEY_SHARE_LEN: usize = 16;

/// Messages exchanged between two peers.
///
/// Hand-rolled byte encoding (see [`NetMessage::to_bytes`] /
/// [`NetMessage::from_bytes`]) — deliberately no `serde` dependency in
/// Stage 1, keeping the crate lean. Each variant is length-discriminated by
/// a leading tag byte. The encoding is little-endian and versioned via
/// [`PROTOCOL_VERSION`] (carried in [`NetMessage::Sync`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetMessage {
    /// A remote player's confirmed input for `frame`. To tolerate packet
    /// loss, the UDP transport (Stage 2) will batch a small sliding window
    /// of recent inputs per datagram; the session ingests each
    /// `(player, frame, input)` triple idempotently, so duplicates and
    /// reorderings are harmless. Here `input` is the raw `Buttons::bits()`
    /// value and `player` is the 0-based player/controller index the input
    /// belongs to (0..=3; the N-player generalization — a 2-player session
    /// only ever sends `player` 0 or 1).
    Input {
        /// The 0-based player index this input belongs to (0..=3). Lets a
        /// peer route a remote input to the correct controller port; in a
        /// mesh topology every peer's input carries its own player index.
        player: u8,
        /// The frame this input applies to.
        frame: u32,
        /// `Buttons::bits()` for that player on that frame.
        input: u8,
    },

    /// v3.2.0 (protocol 8): consecutive confirmed inputs for one player, the
    /// first at `start_frame`, in one datagram. The retransmit window
    /// ([`crate::RollbackSession`]) sends its resends this way rather than as
    /// one [`Self::Input`] per frame. Each element is folded in exactly as an
    /// `Input` for frame `start_frame + i` would be.
    ///
    /// Wire: tag, `player`, `start_frame` (LE `u32`), a count byte, then
    /// `count` input bytes. At most [`Self::MAX_INPUT_BATCH`] inputs; a count
    /// of 0, a truncated payload or trailing bytes decode to `None`.
    InputBatch {
        /// The 0-based player index the inputs belong to (as for `Input`).
        player: u8,
        /// The frame of `inputs[0]`.
        start_frame: u32,
        /// The inputs for `start_frame`, `start_frame + 1`, ... (1 to
        /// [`Self::MAX_INPUT_BATCH`] of them).
        inputs: Vec<u8>,
    },

    /// Acknowledges receipt of the remote's input up to `frame`. Lets the
    /// sender stop retransmitting already-confirmed inputs (Stage 2 uses
    /// this for the sliding-window retransmit cutoff).
    ///
    /// v3.4.0 (protocol 9): the ack names its sender. In a mesh every peer
    /// acks every other's inputs, and an ack that named no one let one peer's
    /// ack stop another's retransmission to a third that had not received it
    /// (`mesh_sync.rs`, `a_peer_that_lost_early_inputs_still_gets_them`).
    InputAck {
        /// The player index of the peer acknowledging.
        player: u8,
        /// Highest contiguous frame the sender has received.
        frame: u32,
    },

    /// Connection handshake: confirms protocol compatibility, an identical
    /// ROM and (v2.9.8) an identically configured machine. Sent at session
    /// start and until the peer replies.
    Sync {
        /// Magic constant — must equal [`NetMessage::SYNC_MAGIC`].
        magic: u32,
        /// The ROM and machine configuration both peers must be running.
        identity: SessionIdentity,
        /// v3.4.0 (protocol 9): this peer's random contribution to the
        /// session's datagram key (`crate::auth`). All zeros in a `Sync` that
        /// is not a key source: the one a running session sends, a NAT punch
        /// packet, a spectator's announcement, or an older protocol's `Sync`
        /// (which has no such field). The handshakes ignore an all-zero share
        /// as a key source.
        key_share: [u8; KEY_SHARE_LEN],
    },

    /// Periodic state checksum for desync detection. Both peers compute a
    /// hash of their emulator state at confirmed frames and exchange it; a
    /// mismatch on a confirmed frame is a fatal desync.
    Checksum {
        /// The confirmed frame this checksum covers.
        frame: u32,
        /// The combined gameplay digest (framebuffer hash XOR a cycle term) —
        /// the value compared for desync detection.
        hash: u64,
        /// The framebuffer-only hash (`crate::framebuffer_digest` since
        /// protocol 9; FNV-1a 64 before), carried alongside `hash` so a
        /// desync can report WHICH component diverged: equal `fb_hash` with
        /// unequal `hash` ⇒ a timing/cycle divergence (same picture, different
        /// cycle count); unequal `fb_hash` ⇒ a state divergence.
        fb_hash: u64,
    },

    /// A sign of life from [`crate::NetplayConnection`]: that it arrives is all a
    /// receiver uses. Both numbers are sent as 0 since v3.8.2.
    ///
    /// They were meant for a ping and for time-sync, and no session ever read them. A
    /// round trip cannot be had from this message in any case, because nothing answers
    /// it (`T-NETPLAY-PING`). The layout stays, so protocol 10 is unchanged.
    Quality {
        /// Unused (0).
        ping_ms: u32,
        /// Unused (0).
        frame_advantage: i32,
    },

    /// The full peer **roster** for an N-player UDP session (v2.6.0 / protocol
    /// 3). The host sends this to every joiner once all expected joiners have
    /// completed their handshake: it lists every peer's player index and
    /// `IP:port`, so each joiner can form the **fully-connected mesh** (open a
    /// directed link to every *other* peer and broadcast its input to all of
    /// them). The host's own entry is included (player 0) so a joiner learns
    /// the host's gameplay address too.
    ///
    /// Encoded as a count byte followed by that many `(player: u8, addr,
    /// key_share)` entries (each `addr` is a 1-byte IP-family tag + the
    /// address bytes + a little-endian `u16` port — see [`Self::to_bytes`];
    /// since protocol 9 each entry ends with the peer's 16-byte key share).
    /// Bounded to [`Self::MAX_ROSTER`] entries; a longer or malformed roster
    /// decodes to `None`.
    Roster {
        /// Every peer's `(player_index, socket_addr, key_share)`, host first.
        /// The host's gameplay address is the address a joiner should
        /// `send_to` for the host's player; each other entry is a fellow
        /// joiner. The shares are what every peer derives the mesh's datagram
        /// keys from (`crate::auth`), and a joiner finds its own entry by its
        /// own share, which works through a NAT where its address does not.
        peers: Vec<(u8, SocketAddr, [u8; KEY_SHARE_LEN])>,
    },

    /// v3.7.0 (protocol 10, `T-NETPLAY-DESYNC-FORENSICS`) — the per-section
    /// state digests of consecutive confirmed frames, sent only by a peer
    /// that opted into desync forensics (`RollbackSession::enable_forensics`).
    /// `digests[i]` is [`crate::forensics::section_digests`] of the machine
    /// entering frame `start_frame + i`, one digest per `.rns` section in
    /// [`crate::forensics::SECTION_ORDER`].
    ///
    /// Wire: tag, `player`, `start_frame` (LE `u32`), a count byte, then
    /// `count` entries of five LE `u64`s. 1 to
    /// [`Self::MAX_STATE_DIGESTS`] entries; anything else decodes to `None`.
    StateDigest {
        /// The sender's player index.
        player: u8,
        /// The frame `digests[0]` describes.
        start_frame: u32,
        /// One entry per frame from `start_frame`.
        digests: Vec<crate::forensics::SectionDigests>,
    },

    /// v3.7.0 (protocol 10) — one piece of one `.rns` section body of the
    /// machine entering `frame`, the first frame whose state digests two
    /// opted-in peers found to differ. Only the sections that differ are sent.
    ///
    /// Wire: tag, `player`, `frame` (LE `u32`), `section` (an index into
    /// [`crate::forensics::SECTION_ORDER`]), `total` (the whole body's length,
    /// LE `u32`), `offset` (LE `u32`), a LE `u16` length, then the bytes. At
    /// most [`Self::MAX_FORENSIC_CHUNK`] bytes; a section index past the
    /// order, a `total` past [`crate::forensics::MAX_SECTION_LEN`], or a
    /// piece reaching past `total` decodes to `None`.
    ForensicChunk {
        /// The sender's player index.
        player: u8,
        /// The frame whose entering state the body belongs to.
        frame: u32,
        /// Which section, as an index into the forensic section order.
        section: u8,
        /// The section body's full length.
        total: u32,
        /// Where `data` starts in the body.
        offset: u32,
        /// The bytes.
        data: Vec<u8>,
    },

    /// v3.7.0 (protocol 10) — how much of one section body the sender has
    /// received contiguously from the start: the sender of the chunks resumes
    /// from `have` (go-back-N over an unreliable link).
    ///
    /// Wire: tag, `player`, `frame` (LE `u32`), `section`, `have` (LE `u32`).
    ForensicAck {
        /// The acknowledging peer's player index.
        player: u8,
        /// The divergence frame the body belongs to.
        frame: u32,
        /// Which section.
        section: u8,
        /// Bytes received contiguously from offset 0.
        have: u32,
    },

    /// v3.7.0 (protocol 10, `T-NETPLAY-EDGE-SPECTATE`) — every player's
    /// CONFIRMED input for consecutive frames, the first at `start_frame`:
    /// what an edge relay fans out to spectators (`crate::edge`). Each entry
    /// is one frame, `inputs[i][p]` being player `p`'s `Buttons::bits()`;
    /// ports at or past `num_players` are zero.
    ///
    /// Wire: tag, `num_players` (2 to 4), `start_frame` (LE `u32`), a count
    /// byte, then `count * num_players` bytes. 1 to
    /// [`Self::MAX_CONFIRMED_BATCH`] frames; any other count, player count or
    /// length decodes to `None`.
    ConfirmedInputs {
        /// Players in the match (2 to 4).
        num_players: u8,
        /// The frame of `inputs[0]`.
        start_frame: u32,
        /// One entry per frame, every port's input.
        inputs: Vec<[u8; crate::session::MAX_PLAYERS]>,
    },

    /// v3.7.0 (protocol 10) — one piece of a `.rns` core snapshot of the
    /// machine ENTERING `frame`, from which a spectator joins mid-session
    /// over a direct link (`crate::edge`). An edge relay never carries it: the
    /// relay forwards inputs only.
    ///
    /// Wire: tag, `frame` (LE `u32`), `total` (LE `u32`, at most
    /// [`crate::edge::MAX_CHECKPOINT_LEN`]), `offset` (LE `u32`), a LE `u16`
    /// length (at most [`Self::MAX_FORENSIC_CHUNK`]), then the bytes.
    StateCheckpoint {
        /// The frame the snapshot enters.
        frame: u32,
        /// The snapshot's full length.
        total: u32,
        /// Where `data` starts in it.
        offset: u32,
        /// The bytes.
        data: Vec<u8>,
    },
}

impl NetMessage {
    /// The expected value of [`NetMessage::Sync::magic`].
    ///
    /// `"RNE5"` since protocol 5 (v2.9.8); `"RNES"` before. A v4 decoder reads
    /// the magic and the 32-byte ROM hash and ignores the rest, so had v5 kept
    /// v4's magic, a v4 peer would accept v5's longer `Sync` as its own and
    /// consider the session synced while the v5 side waited for a reply it
    /// refuses. Every version compares the magic, so a changed one is
    /// rejected on both sides.
    pub const SYNC_MAGIC: u32 = 0x524E_3130; // "RN10"

    /// `RustyNES`'s own earlier `Sync` magics: protocol 4 (`"RNES"`, v2.5.x to
    /// v2.9.7), protocol 5 (`"RNE5"`, v2.9.8 and v2.9.9) and protocol 6
    /// (`"RNE6"`, v3.0.0 and v3.0.1). Recognised so a peer on an older version
    /// is refused with a reason ([`SessionIdentity::check_sync`]). Code that
    /// needs one protocol names its constant below rather than an index, so
    /// adding a protocol to this list cannot silently re-point a check.
    pub const OLDER_SYNC_MAGICS: [u32; 6] = [
        Self::PROTOCOL_4_SYNC_MAGIC,
        Self::PROTOCOL_5_SYNC_MAGIC,
        Self::PROTOCOL_6_SYNC_MAGIC,
        Self::PROTOCOL_7_SYNC_MAGIC,
        Self::PROTOCOL_8_SYNC_MAGIC,
        Self::PROTOCOL_9_SYNC_MAGIC,
    ];
    /// Protocol 4's `Sync` magic, `"RNES"` (v2.5.x to v2.9.7): a 36-byte
    /// payload with no config hash and no epoch.
    pub const PROTOCOL_4_SYNC_MAGIC: u32 = 0x524E_4553;
    /// Protocol 5's `Sync` magic, `"RNE5"` (v2.9.8 and v2.9.9): a 68-byte
    /// payload with both hashes and no epoch.
    pub const PROTOCOL_5_SYNC_MAGIC: u32 = 0x524E_4535;
    /// Protocol 6's `Sync` magic, `"RNE6"` (v3.0.0 and v3.0.1): today's layout,
    /// epoch included, so a refusal can name the peer's epoch.
    pub const PROTOCOL_6_SYNC_MAGIC: u32 = 0x524E_4536;
    /// Protocol 7's `Sync` magic, `"RNE7"` (v3.1.x): today's layout, epoch
    /// included. Refused because a protocol 7 peer cannot decode
    /// [`Self::InputBatch`].
    pub const PROTOCOL_7_SYNC_MAGIC: u32 = 0x524E_4537;
    /// Protocol 8's `Sync` magic, `"RNE8"` (v3.2.x and v3.3.x): a 72-byte
    /// payload, epoch included and no key share. Refused because a protocol
    /// 8 peer neither seals nor opens a sealed datagram (protocol 9).
    pub const PROTOCOL_8_SYNC_MAGIC: u32 = 0x524E_4538;
    /// Protocol 9's `Sync` magic, `"RNE9"` (v3.4.x to v3.6.x): today's 88-byte
    /// layout, epoch and key share included. Refused because a protocol 9
    /// peer drops the forensics and edge-spectator tags (protocol 10).
    pub const PROTOCOL_9_SYNC_MAGIC: u32 = 0x524E_4539;
    /// The most inputs one [`Self::InputBatch`] carries: what its count byte
    /// can express. The session's retransmit window is far smaller.
    pub const MAX_INPUT_BATCH: usize = u8::MAX as usize;

    // Tag bytes for the hand-rolled encoding.
    const TAG_INPUT: u8 = 0;
    const TAG_INPUT_ACK: u8 = 1;
    /// The `Sync` tag byte. `pub(crate)` so a sealed transport can recognise
    /// an unsealed handshake straggler by its first byte alone, without
    /// parsing it (`crate::connection`, `crate::mesh_net`).
    pub(crate) const TAG_SYNC: u8 = 2;
    const TAG_CHECKSUM: u8 = 3;
    const TAG_QUALITY: u8 = 4;
    const TAG_ROSTER: u8 = 5;
    const TAG_INPUT_BATCH: u8 = 6;
    const TAG_STATE_DIGEST: u8 = 7;
    const TAG_FORENSIC_CHUNK: u8 = 8;
    const TAG_FORENSIC_ACK: u8 = 9;
    const TAG_CONFIRMED_INPUTS: u8 = 10;
    const TAG_STATE_CHECKPOINT: u8 = 11;
    // 12 and 13 are the native transports' own (`crate::ping`, v3.8.3), and no message.

    /// The most frames one [`Self::ConfirmedInputs`] carries (4 bytes a frame
    /// for four players, so a full one is 263 bytes).
    pub const MAX_CONFIRMED_BATCH: usize = 64;

    /// The most frames one [`Self::StateDigest`] carries (41 bytes each, so
    /// a full one is 334 bytes, well inside one datagram).
    pub const MAX_STATE_DIGESTS: usize = 8;
    /// The most body bytes one [`Self::ForensicChunk`] carries: with its
    /// 17-byte header and the sealed transport's framing, one datagram stays
    /// under the 1,200 bytes a path MTU of 1,280 leaves for UDP payload.
    pub const MAX_FORENSIC_CHUNK: usize = 1024;

    // IP-family tags inside a `Roster` entry's address encoding.
    const IP_V4: u8 = 4;
    const IP_V6: u8 = 6;

    /// The largest peer roster a [`Self::Roster`] may carry. Four players is the
    /// Four Score ceiling; a count byte beyond this is rejected as malformed so
    /// a hostile datagram cannot make [`Self::from_bytes`] allocate unbounded.
    pub const MAX_ROSTER: usize = 4;

    /// Serialize to a canonical, versioned little-endian byte buffer.
    ///
    /// Provided so the Stage 2 UDP transport has a stable encoding without
    /// touching the session. The session itself moves `NetMessage` values
    /// directly (the in-memory transport never serializes), so this is not
    /// on any Stage 1 hot path.
    #[must_use]
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(40);
        match *self {
            Self::Input {
                player,
                frame,
                input,
            } => {
                out.push(Self::TAG_INPUT);
                out.push(player);
                out.extend_from_slice(&frame.to_le_bytes());
                out.push(input);
            }
            Self::InputBatch {
                player,
                start_frame,
                ref inputs,
            } => {
                // The count byte and the payload must agree, so a batch
                // longer than the count can express is cut to
                // MAX_INPUT_BATCH rather than written whole under a wrapped
                // or saturated count (the receiver would mis-frame it). The
                // session never builds one that long.
                let inputs = &inputs[..inputs.len().min(Self::MAX_INPUT_BATCH)];
                out.push(Self::TAG_INPUT_BATCH);
                out.push(player);
                out.extend_from_slice(&start_frame.to_le_bytes());
                out.push(u8::try_from(inputs.len()).unwrap_or(u8::MAX));
                out.extend_from_slice(inputs);
            }
            Self::InputAck { player, frame } => {
                out.push(Self::TAG_INPUT_ACK);
                out.extend_from_slice(&frame.to_le_bytes());
                out.push(player);
            }
            Self::Sync {
                magic,
                identity,
                key_share,
            } => {
                out.push(Self::TAG_SYNC);
                out.extend_from_slice(&magic.to_le_bytes());
                // v3.0.0 (protocol 6): the emulation epoch.
                out.extend_from_slice(&identity.epoch.to_le_bytes());
                out.extend_from_slice(&identity.rom_hash);
                out.extend_from_slice(&identity.config_hash);
                // v3.4.0 (protocol 9): the key share.
                out.extend_from_slice(&key_share);
            }
            Self::Checksum {
                frame,
                hash,
                fb_hash,
            } => {
                out.push(Self::TAG_CHECKSUM);
                out.extend_from_slice(&frame.to_le_bytes());
                out.extend_from_slice(&hash.to_le_bytes());
                out.extend_from_slice(&fb_hash.to_le_bytes());
            }
            Self::Quality {
                ping_ms,
                frame_advantage,
            } => {
                out.push(Self::TAG_QUALITY);
                out.extend_from_slice(&ping_ms.to_le_bytes());
                out.extend_from_slice(&frame_advantage.to_le_bytes());
            }
            Self::StateDigest { .. }
            | Self::ForensicChunk { .. }
            | Self::ForensicAck { .. }
            | Self::ConfirmedInputs { .. }
            | Self::StateCheckpoint { .. } => {
                self.encode_forensics(&mut out);
            }
            Self::Roster { ref peers } => {
                out.push(Self::TAG_ROSTER);
                // A count byte (peers.len() <= MAX_ROSTER fits a u8 trivially),
                // then each `(player, addr)` entry.
                out.push(u8::try_from(peers.len().min(u8::MAX as usize)).unwrap_or(u8::MAX));
                for &(player, addr, share) in peers {
                    out.push(player);
                    Self::encode_addr(&mut out, addr);
                    out.extend_from_slice(&share);
                }
            }
        }
        out
    }

    /// v3.8.2 -- the datagram that tells a refused peer why: our identity, in the
    /// protocol of the `Sync` it sent (`magic`).
    ///
    /// A peer ignores a magic newer than its own, so an answer under
    /// [`Self::SYNC_MAGIC`] left every older version waiting for its time-out. Since
    /// v3.0.0 each version refuses a `Sync` of its own protocol that carries another
    /// epoch and prints both, and that is what this is. Protocols 4 and 5 carry no
    /// epoch, so nothing would tell those peers the truth, and there is `None`: an
    /// answer is never longer than what it answers.
    ///
    /// No handshake can complete on this datagram. From protocol 9 on the key share is
    /// zero. The protocols before it have no key share, and there it is the identity
    /// that cannot match: each was last spoken under an older epoch than this build's.
    #[cfg(not(target_arch = "wasm32"))] // its callers speak UDP
    pub(crate) fn refusal(magic: u32, identity: SessionIdentity) -> Option<Vec<u8>> {
        let (magic, share) = match magic {
            Self::PROTOCOL_6_SYNC_MAGIC
            | Self::PROTOCOL_7_SYNC_MAGIC
            | Self::PROTOCOL_8_SYNC_MAGIC => (magic, false),
            Self::PROTOCOL_9_SYNC_MAGIC | Self::SYNC_MAGIC => (magic, true),
            _ => return None,
        };
        let mut out = Self::Sync {
            magic,
            identity,
            key_share: [0; KEY_SHARE_LEN],
        }
        .to_bytes();
        if !share {
            // Before protocol 9 a `Sync` ended at the configuration hash.
            out.truncate(out.len() - KEY_SHARE_LEN);
        }
        Some(out)
    }

    /// The encoding of the protocol 10 messages (forensics and edge
    /// spectating), split out
    /// of [`Self::to_bytes`] to keep it readable.
    fn encode_forensics(&self, out: &mut Vec<u8>) {
        match *self {
            Self::StateDigest {
                player,
                start_frame,
                ref digests,
            } => {
                let digests = &digests[..digests.len().min(Self::MAX_STATE_DIGESTS)];
                out.push(Self::TAG_STATE_DIGEST);
                out.push(player);
                out.extend_from_slice(&start_frame.to_le_bytes());
                out.push(u8::try_from(digests.len()).unwrap_or(u8::MAX));
                for entry in digests {
                    for d in entry {
                        out.extend_from_slice(&d.to_le_bytes());
                    }
                }
            }
            Self::ForensicChunk {
                player,
                frame,
                section,
                total,
                offset,
                ref data,
            } => {
                let data = &data[..data.len().min(Self::MAX_FORENSIC_CHUNK)];
                out.push(Self::TAG_FORENSIC_CHUNK);
                out.push(player);
                out.extend_from_slice(&frame.to_le_bytes());
                out.push(section);
                out.extend_from_slice(&total.to_le_bytes());
                out.extend_from_slice(&offset.to_le_bytes());
                out.extend_from_slice(&u16::try_from(data.len()).unwrap_or(u16::MAX).to_le_bytes());
                out.extend_from_slice(data);
            }
            Self::ForensicAck {
                player,
                frame,
                section,
                have,
            } => {
                out.push(Self::TAG_FORENSIC_ACK);
                out.push(player);
                out.extend_from_slice(&frame.to_le_bytes());
                out.push(section);
                out.extend_from_slice(&have.to_le_bytes());
            }
            Self::ConfirmedInputs {
                num_players,
                start_frame,
                ref inputs,
            } => {
                let inputs = &inputs[..inputs.len().min(Self::MAX_CONFIRMED_BATCH)];
                let n = usize::from(num_players.clamp(2, 4));
                out.push(Self::TAG_CONFIRMED_INPUTS);
                out.push(num_players);
                out.extend_from_slice(&start_frame.to_le_bytes());
                out.push(u8::try_from(inputs.len()).unwrap_or(u8::MAX));
                for frame in inputs {
                    out.extend_from_slice(&frame[..n]);
                }
            }
            Self::StateCheckpoint {
                frame,
                total,
                offset,
                ref data,
            } => {
                let data = &data[..data.len().min(Self::MAX_FORENSIC_CHUNK)];
                out.push(Self::TAG_STATE_CHECKPOINT);
                out.extend_from_slice(&frame.to_le_bytes());
                out.extend_from_slice(&total.to_le_bytes());
                out.extend_from_slice(&offset.to_le_bytes());
                out.extend_from_slice(&u16::try_from(data.len()).unwrap_or(u16::MAX).to_le_bytes());
                out.extend_from_slice(data);
            }
            _ => {}
        }
    }

    /// The body of a [`Self::ConfirmedInputs`] (after its tag).
    fn decode_confirmed_inputs(rest: &[u8]) -> Option<Self> {
        let num_players = *rest.first()?;
        if !(2..=4).contains(&num_players) {
            return None;
        }
        let n = usize::from(num_players);
        let start_frame = u32::from_le_bytes(rest.get(1..5)?.try_into().ok()?);
        let count = usize::from(*rest.get(5)?);
        let body = rest.get(6..)?;
        if count == 0 || count > Self::MAX_CONFIRMED_BATCH || body.len() != count * n {
            return None;
        }
        let inputs = body
            .chunks(n)
            .map(|c| {
                let mut f = [0u8; crate::session::MAX_PLAYERS];
                f[..n].copy_from_slice(c);
                f
            })
            .collect();
        Some(Self::ConfirmedInputs {
            num_players,
            start_frame,
            inputs,
        })
    }

    /// The body of a [`Self::StateCheckpoint`] (after its tag).
    fn decode_state_checkpoint(rest: &[u8]) -> Option<Self> {
        let frame = u32::from_le_bytes(rest.get(0..4)?.try_into().ok()?);
        let total = u32::from_le_bytes(rest.get(4..8)?.try_into().ok()?);
        let offset = u32::from_le_bytes(rest.get(8..12)?.try_into().ok()?);
        let len = usize::from(u16::from_le_bytes(rest.get(12..14)?.try_into().ok()?));
        let data = rest.get(14..)?;
        // An empty checkpoint is refused (#646 review): it would complete at
        // once and take the place of the real one a spectator is waiting for.
        if data.len() != len
            || total == 0
            || len > Self::MAX_FORENSIC_CHUNK
            || total as usize > crate::edge::MAX_CHECKPOINT_LEN
            || (offset as usize).checked_add(len)? > total as usize
        {
            return None;
        }
        Some(Self::StateCheckpoint {
            frame,
            total,
            offset,
            data: data.to_vec(),
        })
    }

    /// Append one [`SocketAddr`] to `out`: a 1-byte family tag, the raw address
    /// bytes (4 for v4, 16 for v6), then the port as a little-endian `u16`.
    fn encode_addr(out: &mut Vec<u8>, addr: SocketAddr) {
        match addr.ip() {
            IpAddr::V4(v4) => {
                out.push(Self::IP_V4);
                out.extend_from_slice(&v4.octets());
            }
            IpAddr::V6(v6) => {
                out.push(Self::IP_V6);
                out.extend_from_slice(&v6.octets());
            }
        }
        out.extend_from_slice(&addr.port().to_le_bytes());
    }

    /// Decode one [`SocketAddr`] from the front of `buf`, returning it plus the
    /// remaining bytes. `None` on a truncated / unknown-family encoding.
    fn decode_addr(buf: &[u8]) -> Option<(SocketAddr, &[u8])> {
        let (&family, rest) = buf.split_first()?;
        match family {
            Self::IP_V4 => {
                let octets: [u8; 4] = rest.get(0..4)?.try_into().ok()?;
                let port = u16::from_le_bytes(rest.get(4..6)?.try_into().ok()?);
                let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::from(octets)), port);
                Some((addr, &rest[6..]))
            }
            Self::IP_V6 => {
                let octets: [u8; 16] = rest.get(0..16)?.try_into().ok()?;
                let port = u16::from_le_bytes(rest.get(16..18)?.try_into().ok()?);
                let addr = SocketAddr::new(IpAddr::V6(Ipv6Addr::from(octets)), port);
                Some((addr, &rest[18..]))
            }
            _ => None,
        }
    }

    /// The body of an [`Self::InputBatch`] (after its tag): player, LE start
    /// frame, a count byte, then exactly `count` inputs, at least one. An
    /// empty batch carries nothing, and a short or long payload is not this
    /// encoding; both are `None`.
    fn decode_input_batch(rest: &[u8]) -> Option<Self> {
        let player = *rest.first()?;
        let start_frame = u32::from_le_bytes(rest.get(1..5)?.try_into().ok()?);
        let count = usize::from(*rest.get(5)?);
        let inputs = rest.get(6..)?;
        if count == 0 || inputs.len() != count {
            return None;
        }
        Some(Self::InputBatch {
            player,
            start_frame,
            inputs: inputs.to_vec(),
        })
    }

    /// The body of a [`Self::StateDigest`] (after its tag): exactly `count`
    /// entries, 1 to [`Self::MAX_STATE_DIGESTS`].
    fn decode_state_digest(rest: &[u8]) -> Option<Self> {
        const ENTRY: usize = 8 * crate::forensics::SECTION_COUNT;
        let player = *rest.first()?;
        let start_frame = u32::from_le_bytes(rest.get(1..5)?.try_into().ok()?);
        let count = usize::from(*rest.get(5)?);
        let body = rest.get(6..)?;
        if count == 0 || count > Self::MAX_STATE_DIGESTS || body.len() != count * ENTRY {
            return None;
        }
        let (entries, _) = body.as_chunks::<ENTRY>();
        let digests = entries
            .iter()
            .map(|entry| {
                let mut d = [0u64; crate::forensics::SECTION_COUNT];
                let (words, _) = entry.as_chunks::<8>();
                for (slot, word) in d.iter_mut().zip(words) {
                    *slot = u64::from_le_bytes(*word);
                }
                d
            })
            .collect();
        Some(Self::StateDigest {
            player,
            start_frame,
            digests,
        })
    }

    /// The body of a [`Self::ForensicChunk`] (after its tag). The piece must
    /// lie inside a body no longer than [`crate::forensics::MAX_SECTION_LEN`],
    /// and its length field must match the bytes that follow.
    fn decode_forensic_chunk(rest: &[u8]) -> Option<Self> {
        let player = *rest.first()?;
        let frame = u32::from_le_bytes(rest.get(1..5)?.try_into().ok()?);
        let section = crate::forensics::checked_section(*rest.get(5)?)?;
        let total = u32::from_le_bytes(rest.get(6..10)?.try_into().ok()?);
        let offset = u32::from_le_bytes(rest.get(10..14)?.try_into().ok()?);
        let len = usize::from(u16::from_le_bytes(rest.get(14..16)?.try_into().ok()?));
        let data = rest.get(16..)?;
        if data.len() != len
            || len > Self::MAX_FORENSIC_CHUNK
            || total as usize > crate::forensics::MAX_SECTION_LEN
            || (offset as usize).checked_add(len)? > total as usize
        {
            return None;
        }
        Some(Self::ForensicChunk {
            player,
            frame,
            section,
            total,
            offset,
            data: data.to_vec(),
        })
    }

    /// The body of a [`Self::Sync`] (after its tag), in any layout this build
    /// recognises: protocol 9's 88 bytes under any magic, and the older
    /// layouts each at exactly its own length under its own magic, so the
    /// handshake can refuse an older peer with a reason (`check_sync`).
    fn decode_sync(rest: &[u8]) -> Option<Self> {
        let magic = u32::from_le_bytes(rest.get(0..4)?.try_into().ok()?);
        match rest.len() {
            // Protocols 9 and 10: magic + epoch + two hashes + the key share.
            // Exactly that length: a longer payload is a later
            // protocol's, not this one's with junk on the end.
            88 => {
                let epoch = u32::from_le_bytes(rest.get(4..8)?.try_into().ok()?);
                let rom_hash: [u8; 32] = rest.get(8..40)?.try_into().ok()?;
                let config_hash: [u8; 32] = rest.get(40..72)?.try_into().ok()?;
                let key_share: [u8; KEY_SHARE_LEN] = rest.get(72..88)?.try_into().ok()?;
                Some(Self::Sync {
                    magic,
                    identity: SessionIdentity {
                        epoch,
                        rom_hash,
                        config_hash,
                    },
                    key_share,
                })
            }
            // Protocols 6, 7 and 8 (v3.0.x to v3.3.x): the same without
            // a key share, accepted only under one of their own magics
            // so the handshake can refuse them naming the epoch
            // (`check_sync`).
            72 if matches!(
                magic,
                Self::PROTOCOL_6_SYNC_MAGIC
                    | Self::PROTOCOL_7_SYNC_MAGIC
                    | Self::PROTOCOL_8_SYNC_MAGIC
            ) =>
            {
                let epoch = u32::from_le_bytes(rest.get(4..8)?.try_into().ok()?);
                let rom_hash: [u8; 32] = rest.get(8..40)?.try_into().ok()?;
                let config_hash: [u8; 32] = rest.get(40..72)?.try_into().ok()?;
                Some(Self::Sync {
                    magic,
                    identity: SessionIdentity {
                        epoch,
                        rom_hash,
                        config_hash,
                    },
                    key_share: [0; KEY_SHARE_LEN],
                })
            }
            // An older RustyNES's `Sync`, accepted only at exactly its
            // own length AND under its own magic, so the handshake can
            // refuse it with a reason (`check_sync`). Its hashes are
            // never compared; the epoch field is meaningless (0).
            68 if magic == Self::PROTOCOL_5_SYNC_MAGIC => Some(Self::Sync {
                magic,
                identity: SessionIdentity {
                    epoch: 0,
                    rom_hash: rest.get(4..36)?.try_into().ok()?,
                    config_hash: rest.get(36..68)?.try_into().ok()?,
                },
                key_share: [0; KEY_SHARE_LEN],
            }),
            36 if magic == Self::PROTOCOL_4_SYNC_MAGIC => Some(Self::Sync {
                magic,
                identity: SessionIdentity {
                    epoch: 0,
                    rom_hash: rest.get(4..36)?.try_into().ok()?,
                    config_hash: [0; 32],
                },
                key_share: [0; KEY_SHARE_LEN],
            }),
            _ => None,
        }
    }

    /// Parse a buffer produced by [`Self::to_bytes`]. Returns `None` on a
    /// malformed / truncated / unknown-tag buffer (the UDP transport drops
    /// such datagrams rather than panicking).
    #[must_use]
    pub fn from_bytes(buf: &[u8]) -> Option<Self> {
        let (&tag, rest) = buf.split_first()?;
        match tag {
            Self::TAG_INPUT => {
                let player = *rest.first()?;
                let frame = u32::from_le_bytes(rest.get(1..5)?.try_into().ok()?);
                let input = *rest.get(5)?;
                Some(Self::Input {
                    player,
                    frame,
                    input,
                })
            }
            Self::TAG_INPUT_ACK => {
                let frame = u32::from_le_bytes(rest.get(0..4)?.try_into().ok()?);
                let player = *rest.get(4)?;
                Some(Self::InputAck { player, frame })
            }
            Self::TAG_INPUT_BATCH => Self::decode_input_batch(rest),
            Self::TAG_STATE_DIGEST => Self::decode_state_digest(rest),
            Self::TAG_CONFIRMED_INPUTS => Self::decode_confirmed_inputs(rest),
            Self::TAG_STATE_CHECKPOINT => Self::decode_state_checkpoint(rest),
            Self::TAG_FORENSIC_CHUNK => Self::decode_forensic_chunk(rest),
            Self::TAG_FORENSIC_ACK => {
                if rest.len() != 10 {
                    return None;
                }
                Some(Self::ForensicAck {
                    player: rest[0],
                    frame: u32::from_le_bytes(rest.get(1..5)?.try_into().ok()?),
                    section: crate::forensics::checked_section(rest[5])?,
                    have: u32::from_le_bytes(rest.get(6..10)?.try_into().ok()?),
                })
            }
            Self::TAG_SYNC => Self::decode_sync(rest),
            Self::TAG_CHECKSUM => {
                let frame = u32::from_le_bytes(rest.get(0..4)?.try_into().ok()?);
                let hash = u64::from_le_bytes(rest.get(4..12)?.try_into().ok()?);
                let fb_hash = u64::from_le_bytes(rest.get(12..20)?.try_into().ok()?);
                Some(Self::Checksum {
                    frame,
                    hash,
                    fb_hash,
                })
            }
            Self::TAG_QUALITY => {
                let ping_ms = u32::from_le_bytes(rest.get(0..4)?.try_into().ok()?);
                let frame_advantage = i32::from_le_bytes(rest.get(4..8)?.try_into().ok()?);
                Some(Self::Quality {
                    ping_ms,
                    frame_advantage,
                })
            }
            Self::TAG_ROSTER => {
                let (&count, mut cursor) = rest.split_first()?;
                let count = count as usize;
                // Reject an oversized count before allocating (hostile input).
                if count > Self::MAX_ROSTER {
                    return None;
                }
                let mut peers = Vec::with_capacity(count);
                for _ in 0..count {
                    let (&player, after_player) = cursor.split_first()?;
                    let (addr, after_addr) = Self::decode_addr(after_player)?;
                    let share: [u8; KEY_SHARE_LEN] =
                        after_addr.get(..KEY_SHARE_LEN)?.try_into().ok()?;
                    peers.push((player, addr, share));
                    cursor = &after_addr[KEY_SHARE_LEN..];
                }
                // Trailing bytes after a well-formed roster ⇒ malformed.
                if cursor.is_empty() {
                    Some(Self::Roster { peers })
                } else {
                    None
                }
            }
            _ => None,
        }
    }
}

/// FNV-1a 64-bit hash.
///
/// Used for the [`NetMessage::Checksum`] state digest — cheap, allocation-
/// free, and good enough to catch desyncs (a divergent snapshot almost
/// certainly hashes differently). Not used for any security purpose.
#[must_use]
pub fn fnv1a64(data: &[u8]) -> u64 {
    const OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let mut hash = OFFSET;
    for &b in data {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(PRIME);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roundtrip(msg: &NetMessage) {
        let bytes = msg.to_bytes();
        let back = NetMessage::from_bytes(&bytes).expect("decode");
        assert_eq!(*msg, back);
    }

    /// v3.8.4: a disk is its own save, so two with other contents are two machines, though the
    /// original is the same one.
    #[test]
    fn a_disk_is_part_of_the_identity() {
        const SIDE: usize = 65_500;
        let mut bios = vec![0u8; 8192];
        bios[..3].copy_from_slice(&[0x4C, 0x00, 0xE0]);
        bios[0x1FFA..].copy_from_slice(&[0x00, 0xE0, 0x00, 0xE0, 0x00, 0xE0]);
        let mut disk = vec![0u8; SIDE];
        disk[..15].copy_from_slice(b"\x01*NINTENDO-HVC*");
        let of = |disk: &[u8]| SessionIdentity::of(&Nes::from_disk(disk, &bios).expect("a disk"));
        let ours = of(&disk);
        assert_eq!(ours, of(&disk));
        let mut ejected = Nes::from_disk(&disk, &bios).expect("a disk");
        ejected.set_disk_side(None);
        assert_ne!(ours.config_hash, SessionIdentity::of(&ejected).config_hash);
        disk[100] ^= 1;
        assert_ne!(ours.config_hash, of(&disk).config_hash);
    }

    #[test]
    fn all_variants_roundtrip() {
        roundtrip(&NetMessage::Input {
            player: 3,
            frame: 0x1234_5678,
            input: 0xAB,
        });
        roundtrip(&NetMessage::InputAck {
            player: 1,
            frame: 99,
        });
        roundtrip(&NetMessage::Sync {
            magic: NetMessage::SYNC_MAGIC,
            identity: SessionIdentity::new([7u8; 32], [9u8; 32]),
            key_share: [0; crate::message::KEY_SHARE_LEN],
        });
        roundtrip(&NetMessage::Checksum {
            frame: 42,
            hash: 0xDEAD_BEEF_CAFE_F00D,
            fb_hash: 0x0123_4567_89AB_CDEF,
        });
        roundtrip(&NetMessage::Quality {
            ping_ms: 33,
            frame_advantage: -4,
        });
    }

    /// v2.9.8 (`CodeRabbit` on the review slice #580) — a v4 peer cannot take a
    /// v5 `Sync` for its own. A v4 decoder reads the magic and the 32-byte ROM
    /// hash and ignores what follows, so with v4's magic it accepted v5's
    /// longer message and marked the session synced while the v5 side, which
    /// refuses v4's shorter reply, timed out. v5 changes the magic, which v4
    /// compares, and decodes only a payload of exactly its own length.
    #[test]
    fn a_v5_sync_is_not_a_v4_sync() {
        const V4_SYNC_MAGIC: u32 = 0x524E_4553; // "RNES"
        assert_ne!(NetMessage::SYNC_MAGIC, V4_SYNC_MAGIC);
        let mut bytes = NetMessage::Sync {
            magic: NetMessage::SYNC_MAGIC,
            identity: SessionIdentity::new([7u8; 32], [9u8; 32]),
            key_share: [0; crate::message::KEY_SHARE_LEN],
        }
        .to_bytes();
        bytes.push(0);
        assert_eq!(
            NetMessage::from_bytes(&bytes),
            None,
            "trailing byte accepted"
        );
    }

    /// v3.0.0 (ADR 0045) — a protocol-6 `Sync` carries the emulation epoch
    /// (72-byte payload), and a peer on another epoch is refused as another
    /// emulator, checked before the ROM and the configuration.
    #[test]
    fn a_sync_carries_the_epoch_and_another_epoch_is_refused() {
        let ours = SessionIdentity::new([7u8; 32], [9u8; 32]);
        assert_eq!(ours.epoch, rustynes_core::EMULATION_EPOCH);
        let bytes = NetMessage::Sync {
            magic: NetMessage::SYNC_MAGIC,
            identity: ours,
            key_share: [0; crate::message::KEY_SHARE_LEN],
        }
        .to_bytes();
        // v3.4.0 (protocol 9): 72 bytes of identity plus the 16-byte share.
        assert_eq!(bytes.len(), 1 + 88);
        assert_eq!(&bytes[5..9], &ours.epoch.to_le_bytes());

        let mut theirs = ours;
        theirs.epoch += 1;
        theirs.rom_hash = [1u8; 32]; // a ROM difference too: the epoch wins
        assert_eq!(
            ours.check_sync(NetMessage::SYNC_MAGIC, &theirs),
            SyncVerdict::Refuse(IdentityMismatch::Emulator {
                ours: ours.epoch,
                theirs: Some(theirs.epoch),
            })
        );
        assert_eq!(
            ours.check_sync(NetMessage::SYNC_MAGIC, &ours),
            SyncVerdict::Accept
        );
    }

    /// v3.0.0 — `RustyNES`'s own older `Sync` messages (protocol 5 `"RNE5"`,
    /// 68 bytes; protocol 4 `"RNES"`, 36 bytes) decode at exactly their own
    /// length under their own magic, and are refused as another emulator
    /// version with no epoch. Until v3.0.0 they were dropped as foreign, so a
    /// session across versions timed out with no reason. A foreign magic is
    /// still ignored, and an older length under the wrong magic is not
    /// decoded at all.
    #[test]
    fn an_older_rustynes_sync_is_refused_with_a_reason() {
        let ours = SessionIdentity::new([7u8; 32], [9u8; 32]);
        for (magic, payload) in [
            (NetMessage::PROTOCOL_5_SYNC_MAGIC, 68usize),
            (NetMessage::PROTOCOL_4_SYNC_MAGIC, 36usize),
        ] {
            let mut bytes = vec![NetMessage::TAG_SYNC];
            bytes.extend_from_slice(&magic.to_le_bytes());
            bytes.resize(1 + payload, 0x5A);
            let Some(NetMessage::Sync {
                magic: got,
                identity,
                ..
            }) = NetMessage::from_bytes(&bytes)
            else {
                panic!("an older RustyNES Sync of {payload} bytes must decode");
            };
            assert_eq!(got, magic);
            assert_eq!(
                ours.check_sync(got, &identity),
                SyncVerdict::Refuse(IdentityMismatch::Emulator {
                    ours: ours.epoch,
                    theirs: None,
                })
            );
            // The same length under a magic that is not that protocol's.
            bytes[1..5].copy_from_slice(&0xDEAD_BEEFu32.to_le_bytes());
            assert_eq!(NetMessage::from_bytes(&bytes), None);
        }
        assert_eq!(ours.check_sync(0xDEAD_BEEF, &ours), SyncVerdict::Ignore);
    }

    /// v3.1.0 (protocol 7) — a v3.0.x peer's `"RNE6"` `Sync` has OUR length
    /// (72 bytes) but hashes its options with the v3.0.x encoding, so even
    /// with identical settings its configuration hash differs from ours. It
    /// must be refused as another emulator version, naming its epoch (the
    /// layout carries one), not as a settings mismatch and not ignored.
    #[test]
    fn a_protocol_6_peer_is_refused_as_another_version_naming_its_epoch() {
        let ours = SessionIdentity::new([7u8; 32], [9u8; 32]);
        let theirs = SessionIdentity {
            epoch: 2,
            rom_hash: [7u8; 32],
            config_hash: [1u8; 32],
        };
        let bytes = NetMessage::Sync {
            magic: NetMessage::PROTOCOL_6_SYNC_MAGIC,
            identity: theirs,
            key_share: [0; crate::message::KEY_SHARE_LEN],
        }
        .to_bytes();
        let Some(NetMessage::Sync {
            magic, identity, ..
        }) = NetMessage::from_bytes(&bytes)
        else {
            panic!("a protocol-6 Sync decodes");
        };
        assert_eq!(
            ours.check_sync(magic, &identity),
            SyncVerdict::Refuse(IdentityMismatch::Emulator {
                ours: ours.epoch,
                theirs: Some(2),
            })
        );
        assert_ne!(NetMessage::SYNC_MAGIC, NetMessage::PROTOCOL_6_SYNC_MAGIC);
    }

    /// A 72-byte `Sync` (protocols 6 to 8: no key share) under `magic`,
    /// carrying `identity`, as a v3.0.x to v3.3.x peer sends it.
    fn sync_72(magic: u32, identity: SessionIdentity) -> Vec<u8> {
        let mut bytes = NetMessage::Sync {
            magic,
            identity,
            key_share: [0; KEY_SHARE_LEN],
        }
        .to_bytes();
        bytes.truncate(1 + 72);
        bytes
    }

    /// v3.2.0 (protocol 8) — a v3.1.x peer's `"RNE7"` `Sync` could even
    /// carry our epoch and hashes, but it cannot decode an `InputBatch`, so it
    /// is refused as another emulator version, naming the epoch its layout
    /// carries.
    #[test]
    fn a_protocol_7_peer_is_refused_as_another_version_naming_its_epoch() {
        let ours = SessionIdentity::new([7u8; 32], [9u8; 32]);
        // The same identity as ours, but under protocol 7's magic.
        let bytes = sync_72(NetMessage::PROTOCOL_7_SYNC_MAGIC, ours);
        let Some(NetMessage::Sync {
            magic, identity, ..
        }) = NetMessage::from_bytes(&bytes)
        else {
            panic!("a protocol-7 Sync decodes");
        };
        assert_eq!(
            ours.check_sync(magic, &identity),
            SyncVerdict::Refuse(IdentityMismatch::Emulator {
                ours: ours.epoch,
                theirs: Some(ours.epoch),
            })
        );
    }

    /// v3.4.0 (protocol 9) — a v3.2.x/v3.3.x peer's `"RNE8"` `Sync` (72
    /// bytes, no key share) is decoded and refused as another emulator
    /// version naming its epoch: it neither seals nor opens a sealed
    /// datagram, so a session with it could not exchange one message. The
    /// same 72 bytes under a magic that is not protocol 6, 7 or 8's are not
    /// decoded at all, and our own magic needs the 88-byte layout.
    #[test]
    fn a_protocol_8_peer_is_refused_as_another_version_naming_its_epoch() {
        let ours = SessionIdentity::new([7u8; 32], [9u8; 32]);
        let mut bytes = sync_72(NetMessage::PROTOCOL_8_SYNC_MAGIC, ours);
        let Some(NetMessage::Sync {
            magic,
            identity,
            key_share,
        }) = NetMessage::from_bytes(&bytes)
        else {
            panic!("a protocol-8 Sync decodes");
        };
        assert_eq!(key_share, [0; KEY_SHARE_LEN], "protocol 8 carries no share");
        assert_eq!(
            ours.check_sync(magic, &identity),
            SyncVerdict::Refuse(IdentityMismatch::Emulator {
                ours: ours.epoch,
                theirs: Some(ours.epoch),
            })
        );
        assert!(NetMessage::OLDER_SYNC_MAGICS.contains(&NetMessage::PROTOCOL_8_SYNC_MAGIC));
        bytes[1..5].copy_from_slice(&NetMessage::SYNC_MAGIC.to_le_bytes());
        assert_eq!(NetMessage::from_bytes(&bytes), None, "RN10 is 88 bytes");
    }

    /// v3.7.0 (protocol 10) — a v3.4.x-v3.6.x peer's 88-byte `"RNE9"` `Sync`
    /// decodes, and is refused as another emulator version naming its epoch,
    /// rather than accepted: it would drop every forensics and edge-spectator
    /// message.
    #[test]
    fn a_protocol_9_peer_is_refused_as_another_version_naming_its_epoch() {
        let ours = SessionIdentity::new([7u8; 32], [9u8; 32]);
        let bytes = NetMessage::Sync {
            magic: NetMessage::PROTOCOL_9_SYNC_MAGIC,
            identity: ours,
            key_share: [5; KEY_SHARE_LEN],
        }
        .to_bytes();
        assert_eq!(
            bytes.len(),
            89,
            "protocol 9 and 10 share the 88-byte layout"
        );
        let Some(NetMessage::Sync {
            magic, identity, ..
        }) = NetMessage::from_bytes(&bytes)
        else {
            panic!("a protocol-9 Sync decodes");
        };
        assert_eq!(
            ours.check_sync(magic, &identity),
            SyncVerdict::Refuse(IdentityMismatch::Emulator {
                ours: ours.epoch,
                theirs: Some(ours.epoch),
            })
        );
        assert!(NetMessage::OLDER_SYNC_MAGICS.contains(&NetMessage::PROTOCOL_9_SYNC_MAGIC));
        assert_eq!(
            ours.check_sync(NetMessage::SYNC_MAGIC, &identity),
            SyncVerdict::Accept
        );
        assert_eq!(NetMessage::SYNC_MAGIC, 0x524E_3130, "\"RN10\"");
        assert_eq!(PROTOCOL_VERSION, 10);
    }

    /// v3.7.0 (protocol 10) — the edge-spectator messages round-trip and
    /// reject malformed payloads.
    #[test]
    fn edge_messages_encode_decode_and_reject_malformed_payloads() {
        let two = NetMessage::ConfirmedInputs {
            num_players: 2,
            start_frame: 300,
            inputs: vec![[1, 2, 0, 0], [3, 4, 0, 0], [0x80, 0x7F, 0, 0]],
        };
        roundtrip(&two);
        assert_eq!(two.to_bytes().len(), 1 + 1 + 4 + 1 + 6, "two bytes a frame");
        roundtrip(&NetMessage::ConfirmedInputs {
            num_players: 4,
            start_frame: 0,
            inputs: vec![[9, 8, 7, 6]; NetMessage::MAX_CONFIRMED_BATCH],
        });
        let mut bad = two.to_bytes();
        bad[1] = 5;
        assert_eq!(NetMessage::from_bytes(&bad), None, "five players");
        let mut short = two.to_bytes();
        short.pop();
        assert_eq!(NetMessage::from_bytes(&short), None, "truncated");
        let mut zero = two.to_bytes();
        zero[6] = 0;
        zero.truncate(7);
        assert_eq!(NetMessage::from_bytes(&zero), None, "no frames");

        let cp = NetMessage::StateCheckpoint {
            frame: 600,
            total: 250_000,
            offset: 2_048,
            data: vec![7; 1_024],
        };
        roundtrip(&cp);
        let past = NetMessage::StateCheckpoint {
            frame: 1,
            total: 10,
            offset: 5,
            data: vec![0; 6],
        };
        assert_eq!(NetMessage::from_bytes(&past.to_bytes()), None);
        // #646 review: an empty checkpoint completes at once and would take the
        // place of the real one a spectator is waiting for; none is ever empty.
        let empty = NetMessage::StateCheckpoint {
            frame: 1,
            total: 0,
            offset: 0,
            data: Vec::new(),
        };
        assert_eq!(
            NetMessage::from_bytes(&empty.to_bytes()),
            None,
            "an empty checkpoint"
        );
    }

    /// v3.7.0 (protocol 10) — the forensics messages round-trip and reject
    /// malformed payloads.
    #[test]
    fn forensics_messages_encode_decode_and_reject_malformed_payloads() {
        let digest = NetMessage::StateDigest {
            player: 1,
            start_frame: 77,
            digests: vec![[1, 2, 3, 4, 5], [6, 7, 8, 9, 10]],
        };
        roundtrip(&digest);
        let mut bytes = digest.to_bytes();
        bytes.pop();
        assert_eq!(NetMessage::from_bytes(&bytes), None, "truncated entry");
        let mut empty = digest.to_bytes();
        empty[6] = 0;
        empty.truncate(7);
        assert_eq!(NetMessage::from_bytes(&empty), None, "no entries");

        let chunk = NetMessage::ForensicChunk {
            player: 0,
            frame: 91,
            section: 1,
            total: 2_000,
            offset: 1_024,
            data: vec![0xAB; 976],
        };
        roundtrip(&chunk);
        let NetMessage::ForensicChunk { .. } = chunk else {
            unreachable!()
        };
        // A piece reaching past the announced total.
        let past = NetMessage::ForensicChunk {
            player: 0,
            frame: 91,
            section: 1,
            total: 1_000,
            offset: 990,
            data: vec![0; 20],
        };
        assert_eq!(NetMessage::from_bytes(&past.to_bytes()), None);
        // A section index past the order.
        let mut bad = chunk.to_bytes();
        bad[6] = 5;
        assert_eq!(NetMessage::from_bytes(&bad), None);
        // A total past the cap.
        let huge = NetMessage::ForensicChunk {
            player: 0,
            frame: 1,
            section: 0,
            total: u32::try_from(crate::forensics::MAX_SECTION_LEN + 1).expect("fits"),
            offset: 0,
            data: vec![1],
        };
        assert_eq!(NetMessage::from_bytes(&huge.to_bytes()), None);

        let ack = NetMessage::ForensicAck {
            player: 1,
            frame: 91,
            section: 4,
            have: 4_096,
        };
        roundtrip(&ack);
        let mut long = ack.to_bytes();
        long.push(0);
        assert_eq!(NetMessage::from_bytes(&long), None, "trailing byte");
    }

    /// v3.4.0 — the key share round-trips at the end of a protocol 9 `Sync`
    /// and of every roster entry.
    #[test]
    fn the_key_share_is_on_the_wire() {
        let share = [0xC3; KEY_SHARE_LEN];
        let msg = NetMessage::Sync {
            magic: NetMessage::SYNC_MAGIC,
            identity: SessionIdentity::new([1; 32], [2; 32]),
            key_share: share,
        };
        let bytes = msg.to_bytes();
        assert_eq!(&bytes[1 + 72..], &share);
        roundtrip(&msg);
    }

    /// v3.2.0 — the `InputBatch` wire form, byte for byte, and its bounds.
    #[test]
    fn input_batch_encodes_decodes_and_rejects_malformed_payloads() {
        let msg = NetMessage::InputBatch {
            player: 1,
            start_frame: 0x0102_0304,
            inputs: vec![0xAA, 0x00, 0x55],
        };
        let bytes = msg.to_bytes();
        assert_eq!(
            bytes,
            [6, 1, 0x04, 0x03, 0x02, 0x01, 3, 0xAA, 0x00, 0x55],
            "tag, player, LE frame, count, inputs"
        );
        assert_eq!(NetMessage::from_bytes(&bytes), Some(msg));

        // Truncated anywhere, padded, or empty: refused.
        for cut in 1..bytes.len() {
            assert_eq!(NetMessage::from_bytes(&bytes[..cut]), None, "cut at {cut}");
        }
        let mut long = bytes;
        long.push(0);
        assert_eq!(NetMessage::from_bytes(&long), None, "trailing byte");
        assert_eq!(
            NetMessage::from_bytes(&[6, 0, 0, 0, 0, 0, 0]),
            None,
            "an empty batch"
        );

        // The largest batch round-trips; a longer one is cut to the cap so
        // the count byte and the payload still agree.
        let full = NetMessage::InputBatch {
            player: 0,
            start_frame: 9,
            inputs: vec![7; NetMessage::MAX_INPUT_BATCH],
        };
        roundtrip(&full);
        let over = NetMessage::InputBatch {
            player: 0,
            start_frame: 9,
            inputs: vec![7; NetMessage::MAX_INPUT_BATCH + 10],
        };
        assert_eq!(NetMessage::from_bytes(&over.to_bytes()), Some(full));
    }

    #[test]
    fn roster_roundtrips_v4_and_v6() {
        use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
        // A mixed v4/v6 roster of the full four players.
        roundtrip(&NetMessage::Roster {
            peers: vec![
                (
                    0,
                    SocketAddr::new(Ipv4Addr::new(192, 168, 1, 5).into(), 7000),
                    [1; KEY_SHARE_LEN],
                ),
                (
                    1,
                    SocketAddr::new(Ipv4Addr::LOCALHOST.into(), 0xABCD),
                    [2; KEY_SHARE_LEN],
                ),
                (
                    2,
                    SocketAddr::new(Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 1).into(), 65535),
                    [3; KEY_SHARE_LEN],
                ),
                (
                    3,
                    SocketAddr::new(Ipv6Addr::LOCALHOST.into(), 1),
                    [0xFE; KEY_SHARE_LEN],
                ),
            ],
        });
        // An empty roster is well-formed too.
        roundtrip(&NetMessage::Roster { peers: vec![] });
    }

    #[test]
    fn roster_rejects_oversized_count() {
        // A count byte beyond MAX_ROSTER must be rejected before allocating.
        let buf = [NetMessage::TAG_ROSTER, 200];
        assert!(NetMessage::from_bytes(&buf).is_none());
    }

    #[test]
    fn roster_rejects_truncated_and_trailing() {
        use std::net::{Ipv4Addr, SocketAddr};
        // Claims one entry but provides no body.
        assert!(NetMessage::from_bytes(&[NetMessage::TAG_ROSTER, 1]).is_none());
        // A valid one-entry roster with one extra trailing byte ⇒ malformed.
        let mut buf = NetMessage::Roster {
            peers: vec![(
                0,
                SocketAddr::new(Ipv4Addr::LOCALHOST.into(), 5),
                [7; KEY_SHARE_LEN],
            )],
        }
        .to_bytes();
        buf.push(0xFF);
        assert!(NetMessage::from_bytes(&buf).is_none());
    }

    #[test]
    fn truncated_decodes_to_none() {
        assert!(NetMessage::from_bytes(&[]).is_none());
        assert!(NetMessage::from_bytes(&[NetMessage::TAG_SYNC, 1, 2]).is_none());
        assert!(NetMessage::from_bytes(&[250, 0, 0]).is_none());
    }

    #[test]
    fn fnv1a64_known_vector() {
        // FNV-1a of the empty string is the offset basis.
        assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
        // Distinct inputs hash differently.
        assert_ne!(fnv1a64(b"a"), fnv1a64(b"b"));
    }
}
