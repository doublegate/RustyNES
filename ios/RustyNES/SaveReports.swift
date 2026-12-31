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
    /// Why the Datach's memory, which has a file of its own, is not written, while it is not.
    private var shared: String?
    /// The player was told of a failure, and not yet that it is over.
    private var isOpen = false
    /// The last writes are under way: what fails now is not tried again. Nothing is told until
    /// `ended`, for a later one of them may still go the other way.
    private var isEnding = false
    /// Somebody else tells of what fails now ([`quietly`]).
    private var isQuiet = false
    private var hasEnded = false
    /// What was `said` while the session ended.
    private var held: [String] = []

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
            guard !isEnding else { return }
            isOpen = true
            guard !isQuiet else { return }
            let goesOn = String(
                localized: "RustyNES will try again. If you close the game before that works, new progress is lost."
            )
            tell("\(title): \(thing.notWritten) (\(Self.reason(error))). \(goesOn)", true)
        } else if let known {
            failing.remove(at: known)
            if !isEnding { tellIfWritten() }
        }
    }

    /// The Datach's memory was to be written: why not, in its own words, or `nil`. As `wrote`.
    func sharedWrote(_ failure: String?) {
        lock.lock()
        defer { lock.unlock() }
        guard !hasEnded else { return }
        let before = shared
        shared = failure
        guard !isEnding else { return }
        if let failure {
            guard before == nil else { return }
            isOpen = true
            guard !isQuiet else { return }
            tell("\(title): \(failure)", true)
        } else if before != nil {
            tellIfWritten()
        }
    }

    /// A failure in its own words, which no later write makes good.
    func said(_ words: String) {
        lock.lock()
        defer { lock.unlock() }
        guard !hasEnded else { return }
        if isEnding { held.append(words) } else { tell("\(title): \(words)", true) }
    }

    /// Do `writes`, whose failures the caller tells of (`trouble`, v3.8.4). They count as told,
    /// so that the player hears when they are made good.
    func quietly(_ writes: () -> Void) {
        setQuiet(true)
        writes()
        setQuiet(false)
    }

    private func setQuiet(_ quiet: Bool) {
        lock.lock()
        defer { lock.unlock() }
        isQuiet = quiet
    }

    /// What is not written as things stand, and why, or nil.
    var trouble: String? {
        lock.lock()
        defer { lock.unlock() }
        var parts = failing.map { "\($0.thing.notWritten) (\(Self.reason($0.error)))" }
        if let shared { parts.append(shared.hasSuffix(".") ? String(shared.dropLast()) : shared) }
        return parts.isEmpty ? nil : "\(title): " + parts.joined(separator: ". ") + "."
    }

    /// The last writes come now. Then `ended`.
    func ending() {
        lock.lock()
        defer { lock.unlock() }
        isEnding = true
    }

    /// They are done, and one text tells how it ended. What is not written by now is lost.
    func ended() {
        lock.lock()
        defer { lock.unlock() }
        guard !hasEnded else { return }
        hasEnded = true
        var parts = held
        if let shared { parts.insert(shared, at: 0) }
        if failing.isEmpty, parts.isEmpty {
            tellIfWritten()
            return
        }
        if !failing.isEmpty {
            var reasons: [String] = []
            for failure in failing {
                let why = Self.reason(failure.error)
                if !reasons.contains(why) { reasons.append(why) }
            }
            let things = failing.map { $0.thing.notWritten }.joined(separator: ". ")
            parts.insert("\(things) (\(reasons.joined(separator: "; ")))", at: 0)
        }
        let lost = parts.map { $0.hasSuffix(".") ? String($0.dropLast()) : $0 }.joined(separator: ". ")
        tell("\(title): \(lost). " + String(localized: "The game is closed, and the new progress is lost."), true)
    }

    private func tellIfWritten() {
        guard isOpen, failing.isEmpty, shared == nil else { return }
        isOpen = false
        tell("\(title): " + String(localized: "What could not be saved before is saved now."), false)
    }

    private static func reason(_ error: Error) -> String {
        isStorageFull(error)
            ? String(localized: "the storage is full, please free some space")
            : error.localizedDescription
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
