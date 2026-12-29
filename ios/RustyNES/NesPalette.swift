//
//  NesPalette.swift
//
//  The core's own 64 colours, for what is computed from them (the accessibility
//  palettes). v3.8.3: until then this file had a palette of its own, which was not the
//  core's, and a netplay match was drawn with it, without colour emphasis. A match now
//  shows the core's picture (`EmulatorCore.tickNetplay`).
//

import Foundation

enum NesPalette {
    /// The 64 colours without emphasis, as packed `R,G,B` triples (192 bytes), the
    /// layout `loadPalette` takes.
    static let masterRGB: [UInt8] = defaultPaletteArgb().prefix(64).flatMap { argb -> [UInt8] in
        let c = UInt32(bitPattern: argb)
        return [UInt8(c >> 16 & 0xFF), UInt8(c >> 8 & 0xFF), UInt8(c & 0xFF)]
    }
}
