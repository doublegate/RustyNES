//
//  SaveReports.swift
//  RustyNES (iOS)
//
//  v3.8.3: which saves of one session, from the opening of a game to its last write,
//  could not be written, and what of that is said.
//
//  The battery save and the disk are tried again every second, the achievements'
//  progress when the app goes to the background and when the game is closed, so a
//  row of failures is said when it begins and when it ends. Until then they went
//  into the system's log alone, and the player learnt of it by the loss. The same
//  rule as Android's `SaveReports`, whose tests hold it.
//
//  Of a session and not of a game, which may be opened again: each `openGame` makes
//  one, and its writers have it with them.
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

    private let title: String
    /// The text, and whether it tells a failure. Called under `lock`, so in the order of the
    /// writes: it must hand the text on and return.
    private let tell: @Sendable (String, Bool) -> Void

    private let lock = NSLock()
    /// In the order of their first failure.
    private var failing: [(thing: Thing, error: Error)] = []
    /// The last writes are under way: what fails now is not tried again.
    private var isEnding = false
    private var hasEnded = false

    /// `title`: what the player knows the game by.
    init(title: String, tell: @escaping @Sendable (String, Bool) -> Void) {
        self.title = title
        self.tell = tell
    }

    /// A write of `thing` ended, with `error` or without. After `ended` it changes nothing.
    func wrote(_ thing: Thing, error: Error?) {
        lock.lock()
        defer { lock.unlock() }
        guard !hasEnded else { return }
        let known = failing.firstIndex { $0.thing == thing }
        if let error {
            if let known {
                failing[known].error = error
                return
            }
            failing.append((thing, error))
            if !isEnding { tellFailure(thing, error) }
        } else if let known {
            failing.remove(at: known)
            if failing.isEmpty {
                tell("\(title): " + String(localized: "What could not be saved before is saved now."), false)
            }
        }
    }

    /// The last writes come now. Then `ended`.
    func ending() {
        lock.lock()
        defer { lock.unlock() }
        isEnding = true
    }

    /// They are done. What is not written by now is lost.
    func ended() {
        lock.lock()
        defer { lock.unlock() }
        hasEnded = true
        for failure in failing { tellFailure(failure.thing, failure.error) }
        failing = []
    }

    private func tellFailure(_ thing: Thing, _ error: Error) {
        let why = Self.isStorageFull(error)
            ? String(localized: "the storage is full, please free some space")
            : error.localizedDescription
        let follows = hasEnded
            ? String(localized: "The game is closed, and the new progress is lost.")
            : String(localized: "RustyNES will try again. If you close the game before that works, new progress is lost.")
        tell("\(title): \(thing.notWritten) (\(why)). \(follows)", true)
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
