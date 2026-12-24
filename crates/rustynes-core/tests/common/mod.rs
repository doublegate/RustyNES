//! Shared by the PPU telemetry tests: a ROM that shows any sprite table.

/// What the ROM of [`sprite_rom`] shows.
pub struct Scene {
    /// The 256 bytes sent to OAM in every vertical blank.
    pub oam: [u8; 256],
    /// 8 KiB of CHR ROM.
    pub chr: Vec<u8>,
    /// Palette RAM, `$3F00-$3F1F`.
    pub palette: [u8; 32],
    /// The `$2000` value (bit 5: 8x16 sprites; no NMI is handled).
    pub ctrl: u8,
    /// The `$2001` value.
    pub mask: u8,
}

impl Default for Scene {
    /// Every sprite off the screen, one solid tile (1, colour 1), and the
    /// background and sprites shown to the left edge. The nametable is all
    /// tile 0, which is transparent.
    fn default() -> Self {
        let mut chr = vec![0u8; 8 * 1024];
        chr[0x10..0x18].fill(0xFF);
        let mut palette = [0u8; 32];
        for (i, p) in palette.iter_mut().enumerate() {
            *p = u8::try_from(i).expect("32 entries") | 0x10;
        }
        Self {
            oam: [0xFF; 256],
            chr,
            palette,
            ctrl: 0,
            mask: 0x1E,
        }
    }
}

impl Scene {
    /// Set primary OAM entry `n`: `Y` as stored (the line above the sprite),
    /// tile, attributes, `X`.
    pub fn sprite(mut self, n: usize, entry: [u8; 4]) -> Self {
        self.oam[n * 4..n * 4 + 4].copy_from_slice(&entry);
        self
    }
}

/// A 16 KiB NROM program that shows `scene`: it writes the palette once and
/// sends the sprite table by OAM DMA from ROM every frame, with OAMADDR 0.
pub fn sprite_rom(scene: &Scene) -> Vec<u8> {
    #[rustfmt::skip]
    let code = [
        0x78, 0xD8, 0xA2, 0xFF, 0x9A,             // SEI CLD LDX #$FF TXS
        0x2C, 0x02, 0x20, 0x10, 0xFB,             // vblank 1
        0x2C, 0x02, 0x20, 0x10, 0xFB,             // vblank 2
        0xA9, 0x3F, 0x8D, 0x06, 0x20,             // $2006 = $3F
        0xA2, 0x00, 0x8E, 0x06, 0x20,             // $2006 = $00
        0xBD, 0x00, 0xC2, 0x8D, 0x07, 0x20,       // $2007 = $C200,X
        0xE8, 0xE0, 0x20, 0xD0, 0xF5,             // 32 bytes
        0xA9, 0x00, 0x8D, 0x06, 0x20,             // $2006 = $00
        0x8D, 0x06, 0x20,                         // $2006 = $00
        0xA9, scene.ctrl, 0x8D, 0x00, 0x20,       // $2000
        0x2C, 0x02, 0x20, 0x10, 0xFB,             // loop: wait for vblank
        0xA9, 0x00, 0x8D, 0x03, 0x20,             // OAMADDR = 0
        0xA9, 0xC1, 0x8D, 0x14, 0x40,             // OAM DMA from $C100
        0xA9, scene.mask, 0x8D, 0x01, 0x20,       // $2001
        0x4C, 0x31, 0xC0,                         // JMP loop ($C031)
    ];
    let mut prg = vec![0xEAu8; 16 * 1024];
    prg[..code.len()].copy_from_slice(&code);
    prg[0x100..0x200].copy_from_slice(&scene.oam);
    prg[0x200..0x220].copy_from_slice(&scene.palette);
    // NMI / RESET / IRQ vectors all point at $C000.
    prg[0x3FFA..].copy_from_slice(&[0x00, 0xC0, 0x00, 0xC0, 0x00, 0xC0]);
    let mut rom = vec![b'N', b'E', b'S', 0x1A, 1, 1, 0, 0];
    rom.resize(16, 0);
    rom.extend_from_slice(&prg);
    rom.extend_from_slice(&scene.chr);
    rom
}
