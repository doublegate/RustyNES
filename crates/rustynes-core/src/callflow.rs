// SPDX-License-Identifier: GPL-3.0-or-later
//! 6502 control-flow facts shared by the debugger's call-stack consumers.
//!
//! Moved here in v3.7.4 (DB-3) from the frontend's `debugger/callstack.rs`,
//! which keeps using them, so the guest profiler (`crate::profiler`, the
//! `guest-profiler` feature) reconstructs calls from the same opcode table
//! rather than a second copy that could drift. Everything here is a pure
//! function of an opcode byte: nothing reads or touches the machine, and the
//! module is compiled only with `debug-hooks`, so the default (headless /
//! `no_std`) build carries none of it.
//!
//! The byte lengths are the 6502's encodings (nesdev *CPU unofficial
//! opcodes* table for the undocumented ones): three bytes for the absolute
//! forms and `JSR` / `JMP`, two for immediate, zero-page and relative, one
//! for implied, accumulator and the `KIL` / `JAM` group.

/// `BRK`, the software interrupt.
pub const OP_BRK: u8 = 0x00;
/// `JSR abs`.
pub const OP_JSR: u8 = 0x20;
/// `RTI`.
pub const OP_RTI: u8 = 0x40;
/// `RTS`.
pub const OP_RTS: u8 = 0x60;
/// `JMP abs`.
pub const OP_JMP_ABS: u8 = 0x4C;
/// `JMP (ind)`.
pub const OP_JMP_IND: u8 = 0x6C;

/// The encoded byte length of a 6502 instruction by opcode. Covers the
/// official plus the unofficial encodings; anything not listed is 1 (the
/// implied / accumulator forms and the `KIL` / `JAM` opcodes).
#[must_use]
pub const fn opcode_len(opcode: u8) -> u8 {
    match opcode {
        // 3-byte: absolute / absolute-indexed / indirect + JSR/JMP-abs.
        0x0C | 0x0D | 0x0E | 0x0F | 0x19 | 0x1B | 0x1C | 0x1D | 0x1E | 0x1F | 0x20 | 0x2C
        | 0x2D | 0x2E | 0x2F | 0x39 | 0x3B | 0x3C | 0x3D | 0x3E | 0x3F | 0x4C | 0x4D | 0x4E
        | 0x4F | 0x59 | 0x5B | 0x5C | 0x5D | 0x5E | 0x5F | 0x6C | 0x6D | 0x6E | 0x6F | 0x79
        | 0x7B | 0x7C | 0x7D | 0x7E | 0x7F | 0x8C | 0x8D | 0x8E | 0x8F | 0x99 | 0x9B | 0x9C
        | 0x9D | 0x9E | 0x9F | 0xAC | 0xAD | 0xAE | 0xAF | 0xB9 | 0xBB | 0xBC | 0xBD | 0xBE
        | 0xBF | 0xCC | 0xCD | 0xCE | 0xCF | 0xD9 | 0xDB | 0xDC | 0xDD | 0xDE | 0xDF | 0xEC
        | 0xED | 0xEE | 0xEF | 0xF9 | 0xFB | 0xFC | 0xFD | 0xFE | 0xFF => 3,
        // 2-byte: immediate / zero-page / zp-indexed / (ind,X)/(ind),Y / relative.
        0x01 | 0x03 | 0x04 | 0x05 | 0x06 | 0x07 | 0x09 | 0x0B | 0x10 | 0x11 | 0x13 | 0x14
        | 0x15 | 0x16 | 0x17 | 0x21 | 0x23 | 0x24 | 0x25 | 0x26 | 0x27 | 0x29 | 0x2B | 0x30
        | 0x31 | 0x33 | 0x34 | 0x35 | 0x36 | 0x37 | 0x41 | 0x43 | 0x44 | 0x45 | 0x46 | 0x47
        | 0x49 | 0x4B | 0x50 | 0x51 | 0x53 | 0x54 | 0x55 | 0x56 | 0x57 | 0x61 | 0x63 | 0x64
        | 0x65 | 0x66 | 0x67 | 0x69 | 0x6B | 0x70 | 0x71 | 0x73 | 0x74 | 0x75 | 0x76 | 0x77
        | 0x80 | 0x81 | 0x82 | 0x83 | 0x84 | 0x85 | 0x86 | 0x87 | 0x89 | 0x8B | 0x90 | 0x91
        | 0x93 | 0x94 | 0x95 | 0x96 | 0x97 | 0xA0 | 0xA1 | 0xA2 | 0xA3 | 0xA4 | 0xA5 | 0xA6
        | 0xA7 | 0xA9 | 0xAB | 0xB0 | 0xB1 | 0xB3 | 0xB4 | 0xB5 | 0xB6 | 0xB7 | 0xC0 | 0xC1
        | 0xC2 | 0xC3 | 0xC4 | 0xC5 | 0xC6 | 0xC7 | 0xC9 | 0xCB | 0xD0 | 0xD1 | 0xD3 | 0xD4
        | 0xD5 | 0xD6 | 0xD7 | 0xE0 | 0xE1 | 0xE2 | 0xE3 | 0xE4 | 0xE5 | 0xE6 | 0xE7 | 0xE9
        | 0xEB | 0xF0 | 0xF1 | 0xF3 | 0xF4 | 0xF5 | 0xF6 | 0xF7 => 2,
        _ => 1,
    }
}

/// The PC that follows `pc` if the instruction there falls through linearly.
#[must_use]
pub const fn fallthrough(pc: u16, opcode: u8) -> u16 {
    pc.wrapping_add(opcode_len(opcode) as u16)
}

/// `true` for the eight relative branches (`BPL` / `BMI` / `BVC` / `BVS` /
/// `BCC` / `BCS` / `BNE` / `BEQ`), whose taken target is not the fall-through.
#[must_use]
pub const fn is_branch(opcode: u8) -> bool {
    matches!(
        opcode,
        0x10 | 0x30 | 0x50 | 0x70 | 0x90 | 0xB0 | 0xD0 | 0xF0
    )
}

/// `true` if `opcode` is a control-flow instruction whose successor need not
/// be the linear fall-through (`JMP`, `JSR`, `RTS`, `RTI`, `BRK`, the
/// branches), so a non-sequential PC after it is not by itself an interrupt.
#[must_use]
pub const fn is_control_flow(opcode: u8) -> bool {
    matches!(
        opcode,
        OP_BRK | OP_JSR | OP_RTI | OP_RTS | OP_JMP_ABS | OP_JMP_IND
    ) || is_branch(opcode)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths_match_the_encodings() {
        assert_eq!(opcode_len(OP_JSR), 3);
        assert_eq!(opcode_len(OP_JMP_IND), 3);
        assert_eq!(opcode_len(0xA9), 2, "LDA #imm");
        assert_eq!(opcode_len(0xD0), 2, "BNE");
        // The immediate unofficials, including `ANE` / `XAA #imm` ($8B), which
        // the table moved from the frontend had missed.
        for op in [
            0x0B, 0x2B, 0x4B, 0x6B, 0x8B, 0xAB, 0xCB, 0xEB, 0x80, 0x82, 0x89, 0xC2, 0xE2,
        ] {
            assert_eq!(opcode_len(op), 2, "${op:02X} is immediate");
        }
        assert_eq!(opcode_len(OP_RTS), 1);
        assert_eq!(opcode_len(0xEA), 1, "NOP");
        assert_eq!(fallthrough(0xFFFF, 0xEA), 0x0000, "wraps");
        assert!(is_control_flow(OP_BRK) && is_control_flow(0xF0));
        assert!(!is_control_flow(0xEA));
    }
}
