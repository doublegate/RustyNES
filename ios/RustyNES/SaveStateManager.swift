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
/// SAFETY (`@unchecked Sendable`): the stored properties are `FileManager.default`, which
/// Apple documents as safe to use concurrently from multiple threads for independent
/// operations; the lock that makes the changes of a slot one after another; and
/// `generations`, which is touched only by who holds that lock. This lets the CloudKit sync (v1.9.7) call it from a detached task to keep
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

    /// v3.8.4: how often each slot has changed since the app began, saved, imported or
    /// deleted, by its file's path. Under `changes`. What the cloud sync has found out about a
    /// slot is true of the slot as it was then; a time cannot say so of one that was deleted.
    private var generations: [String: UInt64] = [:]

    /// Sidecar metadata persisted next to each `.rns` blob.
    private struct SlotMeta: Codable {
        var frame: UInt64
        var savedAt: TimeInterval
        /// v3.8.4: the state it is about (SHA-256). The two are two files, and if the second
        /// cannot be written the first is there with the older one's time beside it: the
        /// cloud's copy then counted as newer and replaced it. Nil in a slot from before.
        var state: String?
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
        changes.lock()
        defer { changes.unlock() }
        return slotUnlocked(sha: sha, index: index)
    }

    /// The same for who holds `changes`: a slot's files are read as one change left them
    /// (v3.8.4, `T-IOS-SLOT-READ-LOCK`).
    private func slotUnlocked(sha: String, index: Int) -> SaveSlot {
        let stateURL = slotURL(sha: sha, slot: index)
        guard fileManager.fileExists(atPath: stateURL.path) else {
            return SaveSlot(index: index, savedAt: nil, frame: nil, thumbnail: nil)
        }

        // Prefer the sidecar metadata; fall back to the blob's modification date so
        // older slots (written before v1.9.3) still show a timestamp.
        // So does one whose metadata is of another state.
        let meta = readMeta(sha: sha, slot: index).flatMap { meta in
            meta.state == nil || meta.state == digest(of: stateURL) ? meta : nil
        }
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
        changed(sha: sha, slot: slot)
        try DurableWrite.write(data, to: slotURL(sha: sha, slot: slot))

        // Without its sidecar the state is still saved (v3.8.4), as one from before v1.9.3:
        // with the time of its file. The older sidecar goes: one from before v3.8.4 does not
        // say which state it is about.
        let meta = SlotMeta(
            frame: frame, savedAt: Date().timeIntervalSince1970, state: RomIdentity.sha256Hex(data)
        )
        do {
            try DurableWrite.write(try JSONEncoder().encode(meta), to: metaURL(sha: sha, slot: slot))
        } catch {
            NSLog("%@", "RustyNES: the slot's details were not saved: \(error)")
            try? fileManager.removeItem(at: metaURL(sha: sha, slot: slot))
        }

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

    /// One state of a slot, in files that nothing changes, for `CKAsset(fileURL:)`.
    struct Upload {
        let savedAt: Date
        let frame: UInt64
        let state: URL
        /// Nil for a state without a picture.
        let thumbnail: URL?
        let generation: UInt64
        /// Holds the two; the caller removes it when the upload is over.
        let folder: URL
    }

    /// Copy what the slot holds now, for an upload, or nil if it is empty (v3.8.4). The slot's
    /// own files were handed to CloudKit until then, which reads them later: a state saved
    /// meanwhile went up with the time of the one before.
    func copyForUpload(sha: String, slot: Int) throws -> Upload? {
        changes.lock()
        defer { changes.unlock() }
        let now = slotUnlocked(sha: sha, index: slot)
        guard let savedAt = now.savedAt else { return nil }
        let folder = fileManager.temporaryDirectory
            .appendingPathComponent("upload-\(UUID().uuidString)", isDirectory: true)
        try fileManager.createDirectory(at: folder, withIntermediateDirectories: true)
        do {
            let state = folder.appendingPathComponent("state.rns")
            try fileManager.copyItem(at: slotURL(sha: sha, slot: slot), to: state)
            var thumbnail: URL?
            let picture = thumbURL(sha: sha, slot: slot)
            if fileManager.fileExists(atPath: picture.path) {
                let copy = folder.appendingPathComponent("picture.png")
                try fileManager.copyItem(at: picture, to: copy)
                thumbnail = copy
            }
            return Upload(
                savedAt: savedAt, frame: now.frame ?? 0, state: state, thumbnail: thumbnail,
                generation: generations[slotURL(sha: sha, slot: slot).path] ?? 0, folder: folder
            )
        } catch {
            try? fileManager.removeItem(at: folder)
            throw error
        }
    }

    /// How often the slot has changed (`generations`).
    func generation(sha: String, slot: Int) -> UInt64 {
        changes.lock()
        defer { changes.unlock() }
        return generations[slotURL(sha: sha, slot: slot).path] ?? 0
    }

    /// Whoever holds `changes` is about to change the slot.
    private func changed(sha: String, slot: Int) {
        generations[slotURL(sha: sha, slot: slot).path, default: 0] += 1
    }

    /// Write a slot pulled from the cloud, PRESERVING the remote `savedAt` (unlike
    /// `write`, which stamps "now"). Keeping the original timestamp is what makes the
    /// last-writer-wins reconciliation stable across repeated launches.
    ///
    /// Writes nothing and returns false unless the slot has not changed since `generation`,
    /// asked for before the cloud was (v3.8.3; until v3.8.4 it was the slot's time, asked for
    /// afterwards). The player can save, or delete, between that and this.
    func importRemote(
        stateData: Data, sha: String, slot: Int,
        frame: UInt64, savedAt: Date, thumbnailPNG: Data?, since generation: UInt64
    ) throws -> Bool {
        changes.lock()
        defer { changes.unlock() }
        guard generations[slotURL(sha: sha, slot: slot).path] ?? 0 == generation else { return false }
        try fileManager.createDirectory(at: dir(for: sha), withIntermediateDirectories: true)
        changed(sha: sha, slot: slot)
        try DurableWrite.write(stateData, to: slotURL(sha: sha, slot: slot))

        // The sidecar carries the timestamp reconciliation reads. If it fails the caller hears
        // of it, and the slot has the time of its file, which is later than the cloud's.
        let meta = SlotMeta(
            frame: frame, savedAt: savedAt.timeIntervalSince1970, state: RomIdentity.sha256Hex(stateData)
        )
        do {
            try DurableWrite.write(try JSONEncoder().encode(meta), to: metaURL(sha: sha, slot: slot))
        } catch {
            try? fileManager.removeItem(at: metaURL(sha: sha, slot: slot))
            throw error
        }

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
        changed(sha: sha, slot: slot)
        try? fileManager.removeItem(at: slotURL(sha: sha, slot: slot))
        try? fileManager.removeItem(at: metaURL(sha: sha, slot: slot))
        try? fileManager.removeItem(at: thumbURL(sha: sha, slot: slot))
    }

    private func digest(of url: URL) -> String? {
        (try? Data(contentsOf: url)).map { RomIdentity.sha256Hex($0) }
    }

    private func readMeta(sha: String, slot: Int) -> SlotMeta? {
        guard let data = try? Data(contentsOf: metaURL(sha: sha, slot: slot)) else { return nil }
        return try? JSONDecoder().decode(SlotMeta.self, from: data)
    }
}
