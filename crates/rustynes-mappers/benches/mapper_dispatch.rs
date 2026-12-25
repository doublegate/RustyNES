#![allow(missing_docs)]
//! Criterion bench — `Box<dyn Mapper>::cpu_read` dispatch overhead.
//!
//! Per Track B6 of the gap-analysis remediation plan. Baseline numbers
//! that feed the D1 ADR ("mapper dispatch — `Box<dyn>` vs. monomorphized
//! `MapperEnum`").
//!
//! Methodology: build a representative spread of mappers via the
//! `rustynes_mappers::parse` path (using vendored test ROMs as a side-effect
//! of having real PRG/CHR bytes), then dispatch 1,024 CPU reads against
//! each. The bench measures **dispatch + mapper-internal logic**
//! together — that's the bench you can meaningfully compare against an
//! equivalent monomorphized impl.
//!
//! Two groups, because they are two subjects (v3.8.2, S3.4):
//!
//! * `mapper_dispatch_cpu_read` reads `$4020` to `$6C15`, eleven bytes apart:
//!   742 reads of the register space and 282 of PRG-RAM. Until v3.8.2 it was
//!   the only group and was described as spanning `$4020-$FFFF`; 1,024 steps of
//!   eleven end at `$6C15`, so it never read ROM, which is what a game reads
//!   most. It keeps its name and its addresses, so the recorded numbers can
//!   still be compared.
//! * `mapper_dispatch_prg_rom_read` reads `$8000-$FFFF`, 33 bytes apart, which
//!   puts about 256 reads in each 8 KiB window a board can bank.
//!
//! Each row prints how many reads went to each region and panics if one it is
//! there for got none, or if an 8 KiB window answered one value throughout (the
//! reads then did not reach ROM, whatever the addresses say). Writing this found
//! the second case: an MMC5 powers on with PRG-RAM at `$8000-$DFFF`, so its row
//! has to bank ROM in first, as a game does.
//!
//! This file vendors no ROMs of its own; it reads the committed ones under
//! `tests/roms/` relative to `$CARGO_MANIFEST_DIR`. A missing one is an error:
//! a row that is skipped in silence is a row nobody misses.

use std::fmt::Write as _;
use std::path::PathBuf;

use criterion::{BenchmarkId, Criterion, criterion_group, criterion_main};
use rustynes_mappers::{Mapper, parse};
use std::hint::black_box;

fn rom_path(rel: &str) -> PathBuf {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest
        .parent()
        .and_then(|p| p.parent())
        .expect("workspace root")
        .join("tests")
        .join("roms")
        .join(rel)
}

fn build_mapper(rel: &str) -> Box<dyn Mapper> {
    let path = rom_path(rel);
    let bytes = std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let (_cart, mapper) = parse(&bytes).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    mapper
}

/// Reads an iteration makes.
const READS: u16 = 1024;

/// The addresses of `mapper_dispatch_cpu_read`.
fn low_addresses() -> Vec<u16> {
    (0..READS).map(|i| 0x4020 + i * 0xB).collect()
}

/// The addresses of `mapper_dispatch_prg_rom_read`. 33 is odd, so the walk
/// visits every one of the 32 low-order alignments and wraps once.
fn rom_addresses() -> Vec<u16> {
    (0..READS)
        .map(|i| 0x8000 | (i.wrapping_mul(33) & 0x7FFF))
        .collect()
}

/// Say where `addresses` go, and panic if one of `regions` gets no read or, from
/// `$8000` up, if `mapper` answers every read of it with one value.
fn report_reached(
    label: &str,
    mapper: &mut dyn Mapper,
    addresses: &[u16],
    regions: &[(&str, u16, u16)],
) {
    let mut text = String::new();
    for &(name, first, last) in regions {
        let here: Vec<u16> = addresses
            .iter()
            .copied()
            .filter(|a| (first..=last).contains(a))
            .collect();
        assert!(!here.is_empty(), "{label}: no read reaches {name}");
        let first_value = mapper.cpu_read(here[0]);
        assert!(
            first < 0x8000 || here.iter().any(|&a| mapper.cpu_read(a) != first_value),
            "{label}: {name} reads ${first_value:02X} throughout, so no ROM is there"
        );
        let _ = write!(text, " {name} {}", here.len());
    }
    println!("reached: {label}:{text}");
}

fn bench_dispatch(c: &mut Criterion) {
    // One ROM per mapper family we care to bench. Some are smoke-only ROMs
    // already in the corpus; using them here is fine — we never assert on
    // their bytes, only on dispatch latency.
    let mappers: &[(&str, &str)] = &[
        ("NROM (0)", "nestest/nestest.nes"),
        ("MMC1 (1)", "blargg/instr_test_v5/all_instrs.nes"),
        ("MMC3 (4)", "blargg/mmc3_test_2/1-clocking.nes"),
        ("MMC5 (5)", "mmc5/mapper_mmc5test_v1.nes"),
        ("M34 (34)", "holy_mapperel/M34_P128K_CR8K_H.nes"),
        ("FME-7 (69)", "holy_mapperel/M69_P128K_C64K_W8K.nes"),
    ];

    let mut group = c.benchmark_group("mapper_dispatch_cpu_read");
    for (label, rel) in mappers {
        let mut mapper = build_mapper(rel);
        report_reached(
            label,
            &mut *mapper,
            &low_addresses(),
            &[("registers", 0x4020, 0x5FFF), ("PRG-RAM", 0x6000, 0x7FFF)],
        );
        group.bench_with_input(BenchmarkId::from_parameter(label), label, |b, _| {
            b.iter(|| {
                let mut sum: u32 = 0;
                let mut addr: u16 = 0x4020;
                for _ in 0..READS {
                    sum = sum.wrapping_add(u32::from(mapper.cpu_read(black_box(addr))));
                    addr = addr.wrapping_add(0xB);
                }
                sum
            });
        });
    }
    group.finish();
}

/// The writes that put ROM in every window of a board that does not power on so.
type Setup = &'static [(u16, u8)];

fn bench_prg_rom(c: &mut Criterion) {
    // Images whose banks all hold data, unlike some of those above.
    let mappers: &[(&str, &str, Setup)] = &[
        ("NROM (0)", "nestest/nestest.nes", &[]),
        ("MMC1 (1)", "holy_mapperel/M1_P128K_C32K.nes", &[]),
        (
            "MMC3 (4)",
            "holy_mapperel/M4_P128K_CR32K.nes",
            &[(0x8000, 6), (0x8001, 1), (0x8000, 7), (0x8001, 2)],
        ),
        (
            "MMC5 (5)",
            "mmc5/mapper_mmc5test_v2.nes",
            &[(0x5114, 0x80), (0x5115, 0x81), (0x5116, 0x82)],
        ),
        ("M34 (34)", "holy_mapperel/M34_P128K_CR8K_H.nes", &[]),
        (
            "FME-7 (69)",
            "holy_mapperel/M69_P128K_C64K_W8K.nes",
            &[
                (0x8000, 9),
                (0xA000, 1),
                (0x8000, 10),
                (0xA000, 2),
                (0x8000, 11),
                (0xA000, 3),
            ],
        ),
    ];
    let mut group = c.benchmark_group("mapper_dispatch_prg_rom_read");
    let addresses = rom_addresses();
    for (label, rel, setup) in mappers {
        let mut mapper = build_mapper(rel);
        for &(addr, value) in *setup {
            mapper.cpu_write(addr, value);
        }
        report_reached(
            label,
            &mut *mapper,
            &addresses,
            &[
                ("$8000", 0x8000, 0x9FFF),
                ("$A000", 0xA000, 0xBFFF),
                ("$C000", 0xC000, 0xDFFF),
                ("$E000", 0xE000, 0xFFFF),
            ],
        );
        group.bench_with_input(BenchmarkId::from_parameter(label), label, |b, _| {
            b.iter(|| {
                let mut sum: u32 = 0;
                for &addr in black_box(addresses.as_slice()) {
                    sum = sum.wrapping_add(u32::from(mapper.cpu_read(addr)));
                }
                sum
            });
        });
    }
    group.finish();
}

criterion_group!(benches, bench_dispatch, bench_prg_rom);
criterion_main!(benches);
