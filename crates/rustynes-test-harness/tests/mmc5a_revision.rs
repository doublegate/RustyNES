//! v3.7.4 wave 5 (AO-12): the MMC5 die revision is configuration, kept by
//! the bus across a power cycle and a restore, the way the MMC3 revision
//! override is (`mmc3.rs`).
//!
//! The ROM is synthetic (mapper 5, 128 KiB PRG of `$FF`, 8 KiB CHR), so the
//! test needs no committed ROM. `$5010` bit 0 is the observable: "Revision (0
//! = Letterless MMC5. 1 = MMC5A.)" (`nesdev_wiki/MMC5_audio.xhtml`), read
//! with the side-effect-free bus peek.

use rustynes_core::Nes;
use rustynes_core::rustynes_mappers::Mmc5Revision;

fn mmc5_rom() -> Vec<u8> {
    let mut r = vec![0xFFu8; 16 + 128 * 1024 + 8 * 1024];
    r[..16].copy_from_slice(&[
        b'N', b'E', b'S', 0x1A, 8, 1, 0x50, 0x00, 0, 0, 0, 0, 0, 0, 0, 0,
    ]);
    r
}

fn revision_bit(nes: &mut Nes) -> u8 {
    nes.cpu_bus_peek(0x5010) & 0x01
}

#[test]
fn the_mmc5_revision_survives_a_power_cycle_and_a_restore() {
    let mut nes = Nes::from_rom(&mmc5_rom()).expect("mapper 5 parses");
    assert_eq!(nes.mmc5_revision(), Mmc5Revision::Mmc5, "the default");
    assert_eq!(revision_bit(&mut nes), 0);

    assert!(
        nes.set_mmc5_revision(Mmc5Revision::Mmc5A),
        "an MMC5 applies it"
    );
    assert_eq!(revision_bit(&mut nes), 1);
    nes.power_cycle();
    assert_eq!(revision_bit(&mut nes), 1, "the rebuilt board kept it");

    let under_a = nes.snapshot();
    nes.set_mmc5_revision(Mmc5Revision::Mmc5);
    nes.restore(&under_a).expect("restore");
    assert_eq!(
        revision_bit(&mut nes),
        0,
        "a state saved under the MMC5A does not bring it back"
    );

    let letterless = nes.snapshot();
    nes.set_mmc5_revision(Mmc5Revision::Mmc5A);
    nes.restore(&letterless).expect("restore");
    assert_eq!(
        revision_bit(&mut nes),
        1,
        "nor does one saved without it drop it"
    );
}

#[test]
fn a_non_mmc5_board_ignores_the_revision() {
    // NROM (mapper 0): the setting is kept but nothing applies it.
    let mut r = vec![0xFFu8; 16 + 32 * 1024 + 8 * 1024];
    r[..16].copy_from_slice(&[b'N', b'E', b'S', 0x1A, 2, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    let mut nes = Nes::from_rom(&r).expect("NROM parses");
    assert!(!nes.set_mmc5_revision(Mmc5Revision::Mmc5A));
    assert_eq!(nes.mmc5_revision(), Mmc5Revision::Mmc5A, "kept");
}
