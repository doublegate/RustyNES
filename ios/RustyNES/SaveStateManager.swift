//
//  SaveStateManager.swift
//
//  Per-ROM `.rns` save-state slots, stored in the app sandbox at
//  Application Support/RustyNES/states/<sha256>/slot-<n>.rns. The blob is the
//  platform-independent snapshot the core produces (it loads on desktop / Android /
//  iOS alike). Mirrors the Android States.kt slot model.
//
//  v1.9.3: each slot now records sidecar metadata (a `slot-<n>.json` with the
//  frame index + save timestamp) and an optional `slot-<n>.png` thumbnail (the
//  most-recent NES framebuffer at save time). The `.rns` blob format is unchanged
//  and stays the single source of truth for the state itself.
//

import Foundation
import UIKit

/// One save-state slot for a game.
struct SaveSlot: Identifiable {
    let index: Int
    /// When the slot was last written, or nil if empty.
    let savedAt: Date?
    /// The core frame index captured at save time, or nil if unknown/empty.
    let frame: UInt64?
    /// A small preview of the framebuffer at save time, if one was captured.
    let thumbnail: UIImage?

    var id: Int { index }
    var isEmpty: Bool { savedAt == nil }
}

/// Reads/writes per-ROM save-state slots in the sandbox.
///
/// SAFETY (`@unchecked Sendable`): instances are effectively stateless -- the only
/// stored properties are `FileManager.default`, which Apple documents as safe to use
/// concurrently from multiple threads for independent operations, and the lock that makes
/// the changes of a slot one after another. This lets the CloudKit sync (v1.9.7) call it from a detached task to keep
/// blob file I/O off the main thread.
final class SaveStateManager: @unchecked Sendable {
    /// Number of slots offered per game (matches the Android UI).
    static let slotCount = 4

    /// The slot the quick-save / quick-load shortcuts target (slot 1, zero-based 0).
    static let quickSlot = 0

    private let fileManager = FileManager.default

    /// One change of the slots at a time (v3.8.3). A slot is three files, and the player
    /// saves on the main actor while the iCloud import writes from a task of its own.
    private let changes = NSLock()

    /// Sidecar metadata persisted next to each `.rns` blob.
    private struct SlotMeta: Codable {
        var frame: UInt64
        var savedAt: TimeInterval
    }

    private var statesRoot: URL {
        let base = fileManager.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        return base.appendingPathComponent("RustyNES/states", isDirectory: true)
    }

    private func dir(for sha: String) -> URL {
        statesRoot.appendingPathComponent(sha, isDirectory: true)
    }

    private func slotURL(sha: String, slot: Int) -> URL {
        dir(for: sha).appendingPathComponent("slot-\(slot).rns")
    }

    private func metaURL(sha: String, slot: Int) -> URL {
        dir(for: sha).appendingPathComponent("slot-\(slot).json")
    }

    private func thumbURL(sha: String, slot: Int) -> URL {
        dir(for: sha).appendingPathComponent("slot-\(slot).png")
    }

    /// The current state of every slot for a game.
    func slots(for sha: String) -> [SaveSlot] {
        (0..<Self.slotCount).map { i in slot(sha: sha, index: i) }
    }

    /// The current state of one slot.
    func slot(sha: String, index: Int) -> SaveSlot {
        let stateURL = slotURL(sha: sha, slot: index)
        guard fileManager.fileExists(atPath: stateURL.path) else {
            return SaveSlot(index: index, savedAt: nil, frame: nil, thumbnail: nil)
        }

        // Prefer the sidecar metadata; fall back to the blob's modification date so
        // older slots (written before v1.9.3) still show a timestamp.
        let meta = readMeta(sha: sha, slot: index)
        let savedAt: Date?
        if let meta {
            savedAt = Date(timeIntervalSince1970: meta.savedAt)
        } else {
            let attrs = try? fileManager.attributesOfItem(atPath: stateURL.path)
            savedAt = attrs?[.modificationDate] as? Date
        }

        let thumb = UIImage(contentsOfFile: thumbURL(sha: sha, slot: index).path)
        return SaveSlot(index: index, savedAt: savedAt, frame: meta?.frame, thumbnail: thumb)
    }

    /// Write a `.rns` blob to a slot, plus its metadata and optional thumbnail PNG.
    func write(_ data: Data, sha: String, slot: Int, frame: UInt64 = 0, thumbnailPNG: Data? = nil) throws {
        changes.lock()
        defer { changes.unlock() }
        try fileManager.createDirectory(at: dir(for: sha), withIntermediateDirectories: true)
        try DurableWrite.write(data, to: slotURL(sha: sha, slot: slot))

        // The sidecar's failure is the caller's to see (v3.6.0 review): its
        // `savedAt` drives CloudKit's last-writer-wins, so a swallowed failure
        // left the previous slot's timestamp paired with this state.
        let meta = SlotMeta(frame: frame, savedAt: Date().timeIntervalSince1970)
        try DurableWrite.write(try JSONEncoder().encode(meta), to: metaURL(sha: sha, slot: slot))

        let thumb = thumbURL(sha: sha, slot: slot)
        if let png = thumbnailPNG {
            try? DurableWrite.write(png, to: thumb)
        } else {
            try? fileManager.removeItem(at: thumb)
        }
    }

    /// Read a slot's `.rns` blob, or nil if the slot is empty.
    func read(sha: String, slot: Int) -> Data? {
        try? Data(contentsOf: slotURL(sha: sha, slot: slot))
    }

    // MARK: - CloudKit sync support (v1.9.7)

    /// The on-disk URLs for a slot's blob / metadata / thumbnail. Exposed so the
    /// CloudKit sync can hand the blob + thumbnail to `CKAsset(fileURL:)` directly
    /// (no manual read into memory) when uploading.
    func fileURLs(sha: String, slot: Int) -> (state: URL, meta: URL, thumbnail: URL) {
        (slotURL(sha: sha, slot: slot), metaURL(sha: sha, slot: slot), thumbURL(sha: sha, slot: slot))
    }

    /// Write a slot pulled from the cloud, PRESERVING the remote `savedAt` (unlike
    /// `write`, which stamps "now"). Keeping the original timestamp is what makes the
    /// last-writer-wins reconciliation stable across repeated launches.
    ///
    /// Writes nothing and returns false unless the slot is still as it was at `known`,
    /// the `savedAt` (nil for an empty slot) by which the remote copy was found to be the
    /// newer one (v3.8.3). The player can save, or delete, between that and this.
    func importRemote(
        stateData: Data, sha: String, slot: Int,
        frame: UInt64, savedAt: Date, thumbnailPNG: Data?, over known: Date?
    ) throws -> Bool {
        changes.lock()
        defer { changes.unlock() }
        guard self.slot(sha: sha, index: slot).savedAt == known else { return false }
        try fileManager.createDirectory(at: dir(for: sha), withIntermediateDirectories: true)
        try DurableWrite.write(stateData, to: slotURL(sha: sha, slot: slot))

        // As in `write`: the sidecar carries the timestamp reconciliation reads.
        let meta = SlotMeta(frame: frame, savedAt: savedAt.timeIntervalSince1970)
        try DurableWrite.write(try JSONEncoder().encode(meta), to: metaURL(sha: sha, slot: slot))

        let thumb = thumbURL(sha: sha, slot: slot)
        if let png = thumbnailPNG {
            try? DurableWrite.write(png, to: thumb)
        } else {
            try? fileManager.removeItem(at: thumb)
        }
        return true
    }

    /// Delete a slot's saved state and its sidecars.
    func clear(sha: String, slot: Int) {
        changes.lock()
        defer { changes.unlock() }
        try? fileManager.removeItem(at: slotURL(sha: sha, slot: slot))
        try? fileManager.removeItem(at: metaURL(sha: sha, slot: slot))
        try? fileManager.removeItem(at: thumbURL(sha: sha, slot: slot))
    }

    private func readMeta(sha: String, slot: Int) -> SlotMeta? {
        guard let data = try? Data(contentsOf: metaURL(sha: sha, slot: slot)) else { return nil }
        return try? JSONDecoder().decode(SlotMeta.self, from: data)
    }
}
