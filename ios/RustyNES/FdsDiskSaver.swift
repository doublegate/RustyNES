//
//  FdsDiskSaver.swift
//
//  v3.6.0 (`T-IOS-FDS-PERIODIC`, #605's review): an FDS disk's save, written
//  once a second while the game changes it, as Android has done since #605's
//  review (`FdsSaves.flushIfDirty` on the emulation loop's 60-frame cadence) and
//  the desktop does every frame.
//
//  v3.2.0 wrote an FDS disk only at the lifecycle points: backgrounding, a game
//  switch, closing the game. A process that died between them -- a crash, a
//  jetsam kill under memory pressure, the debugger stopping it, a force-quit
//  from the app switcher while it was still active -- lost every disk write
//  since the last one, which for an FDS game is every in-game save. The
//  battery timer existed only for battery cartridges (`attachBattery`).
//
//  The write runs on this class's serial queue, never on the main actor: a disk
//  image is about 65 KiB a side, and `DurableWrite` syncs it through the drive's
//  cache, which can take milliseconds. The rules are `BatterySaver`'s:
//
//  - the dirty flag is cleared BEFORE the image is copied, so a disk write that
//    lands during the copy sets it again and is caught by the next tick (the
//    shape Cursor found on Android in #605);
//  - a failed write marks the disk for a retry, and the next tick writes it
//    again even though the flag is clear;
//  - the paths that end a session wait (`wait: true`): they first let any write
//    already queued finish, so its outcome is known before deciding whether a
//    retry is due.
//
//  Never compiled on the machine that wrote it (Linux); the device check is row
//  T14 of `docs/mobile-v2.9.3-run-sheet.md`.
//

import Foundation

/// SAFETY (`@unchecked Sendable`): `retry` is touched only under `lock`; writes
/// are serialised on `queue`.
final class FdsDiskSaver: @unchecked Sendable {
    private let queue = DispatchQueue(label: "com.doublegate.rustynes.fds")
    private let lock = NSLock()
    /// Disks (by identity) whose last write failed.
    private var retry: Set<String> = []
    /// v3.8.2: disks whose save is there and could not be read, or is damaged and
    /// could not be copied. Nothing writes those files until a load says otherwise.
    private var keepOut: Set<String> = []

    func setKeepOut(_ sha: String, _ on: Bool) {
        lock.lock()
        defer { lock.unlock() }
        if on { keepOut.insert(sha) } else { keepOut.remove(sha) }
    }

    private func isKeptOut(_ sha: String) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        return keepOut.contains(sha)
    }

    /// Every name for a copy of a damaged save is taken.
    struct NoNameLeft: Error {}

    /// v3.8.2: keep `data`, the content of a save that did not parse, beside `url`
    /// before the save is written over: `<file>.corrupt.bak`, the desktop's name
    /// for it, then `.corrupt.2.bak` and on, because a later damaged save must not
    /// cost an earlier copy. The same bytes are kept once.
    static func setAside(_ data: Data, of url: URL) throws {
        let names = (1...9).map { n in
            url.appendingPathExtension(n == 1 ? "corrupt.bak" : "corrupt.\(n).bak")
        }
        // Asked of the name itself, which follows no link: a link to the save would
        // go with it. A copy of another size is another save's, and is not read.
        let kept = names.contains { copy in
            let found = try? FileManager.default.attributesOfItem(atPath: copy.path)
            return found?[.type] as? FileAttributeType == .typeRegular
                && (found?[.size] as? NSNumber)?.intValue == data.count
                && (try? Data(contentsOf: copy)) == data
        }
        if kept { return }
        // A link is a name taken, wherever it leads: `fileExists` would follow it.
        guard let free = names.first(where: isFree) else {
            throw NoNameLeft()
        }
        try DurableWrite.write(data, to: free)
    }

    /// Whether nothing has the name `url`. Only "no such file" says so: after any
    /// other error something may be there, and the copy would replace it.
    private static func isFree(_ url: URL) -> Bool {
        do {
            _ = try FileManager.default.attributesOfItem(atPath: url.path)
            return false
        } catch let error as CocoaError {
            return error.code == .fileReadNoSuchFile || error.code == .fileNoSuchFile
        } catch {
            return false
        }
    }

    /// Whether the last write of `sha`'s disk failed.
    func needsRetry(_ sha: String) -> Bool {
        lock.lock()
        defer { lock.unlock() }
        return retry.contains(sha)
    }

    /// Write `core`'s disk to `url` if the game changed it since the last write,
    /// or if the last write of `sha` failed. `wait` false is the periodic tick
    /// (the write is queued and this returns at once); `wait` true is a session
    /// ending, which returns only after the write is done.
    /// `onWritten` is called on this saver's queue after the write, if there is one, with the
    /// error if it failed (v3.8.3).
    func flush(
        _ core: EmulatorCore, sha: String, to url: URL, wait: Bool, onWritten: @escaping @Sendable (Error?) -> Void
    ) {
        if wait { queue.sync {} } // an earlier queued write finishes and records first
        guard !isKeptOut(sha), core.diskIsDirty || needsRetry(sha) else { return }
        core.clearDiskDirty()
        let bytes = core.diskImageBytes()
        let job = { onWritten(self.write(bytes, sha: sha, to: url)) }
        if wait {
            queue.sync(execute: job)
        } else {
            queue.async(execute: job)
        }
    }

    /// Runs on `queue`.
    private func write(_ bytes: Data, sha: String, to url: URL) -> Error? {
        var failure: Error?
        do {
            try DurableWrite.write(bytes, to: url)
        } catch {
            failure = error
            NSLog("%@", "RustyNES: FDS disk save failed: \(error)")
        }
        lock.lock()
        if failure == nil { retry.remove(sha) } else { retry.insert(sha) }
        lock.unlock()
        return failure
    }
}
