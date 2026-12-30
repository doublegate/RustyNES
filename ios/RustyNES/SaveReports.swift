//
//  SaveReports.swift
//  RustyNES (iOS)
//
//  v3.8.3: which saves of a game could not be written, and what of that is said.
//
//  The battery save and the disk are tried again every second, for as long as the
//  storage is full, so a row of failures is said when it begins and when it ends.
//  Until then they went into the system's log alone, and the player learnt of it by
//  the loss. The same rule as Android's `SaveReports`, whose tests hold it.
//
//  Never compiled on the machine that wrote it (Linux).
//

import Foundation

final class SaveReports: @unchecked Sendable {
    /// What the app writes of a game by itself.
    enum Thing: Hashable {
        case battery, disk, progress

        var notWritten: String {
            switch self {
            case .battery: return String(localized: "Your save could not be written")
            case .disk: return String(localized: "The disk save could not be written")
            case .progress: return String(localized: "Your achievement progress could not be kept")
            }
        }
    }

    private struct Save: Hashable {
        let sha: String
        let thing: Thing
    }

    private let lock = NSLock()
    private var failing: Set<Save> = []
    /// The text, and whether it tells a failure. On any thread.
    private let tell: @Sendable (String, Bool) -> Void

    init(tell: @escaping @Sendable (String, Bool) -> Void) {
        self.tell = tell
    }

    /// A write of `thing` ended, with `error` or without, for the game `sha` that the player
    /// knows as `title`.
    func wrote(_ thing: Thing, sha: String, title: String, error: Error?) {
        let save = Save(sha: sha, thing: thing)
        lock.lock()
        let changed = error != nil ? failing.insert(save).inserted : failing.remove(save) != nil
        let allWritten = !failing.contains { $0.sha == sha }
        lock.unlock()
        guard changed else { return }
        if let error {
            let why = Self.isStorageFull(error)
                ? String(localized: "the storage is full, please free some space")
                : error.localizedDescription
            let goesOn = String(
                localized: "RustyNES keeps trying while the game runs. If you close it before that works, new progress is lost."
            )
            tell("\(title): \(thing.notWritten) (\(why)). \(goesOn)", true)
        } else if allWritten {
            tell("\(title): " + String(localized: "What could not be saved before is saved now."), false)
        }
    }

    /// Whether a write failed for want of room, which the player can do something about.
    static func isStorageFull(_ error: Error) -> Bool {
        if let write = error as? DurableWrite.Failure { return write.code == ENOSPC || write.code == EDQUOT }
        var next: NSError? = error as NSError
        while let e = next {
            if e.domain == NSPOSIXErrorDomain, e.code == Int(ENOSPC) || e.code == Int(EDQUOT) { return true }
            if e.domain == NSCocoaErrorDomain, e.code == NSFileWriteOutOfSpaceError { return true }
            next = e.userInfo[NSUnderlyingErrorKey] as? NSError
        }
        return false
    }
}
