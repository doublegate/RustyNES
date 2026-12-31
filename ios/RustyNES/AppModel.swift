//
//  AppModel.swift
//
//  The app-wide observable state: the library, the active emulation session, the
//  selected video filter / mute, and the input plumbing (touch mask OR hardware
//  pad mask -> the core). Held by the App and shared down the view tree.
//

import Combine
import Foundation
import SwiftUI
import UIKit

/// Small app-level errors surfaced to the user (v1.9.6).
enum AppError: LocalizedError {
    case noGame
    case fileAccessDenied
    var errorDescription: String? {
        switch self {
        case .noGame: return String(localized: "No game is running.")
        case .fileAccessDenied: return String(localized: "Could not access the selected file.")
        }
    }
}

@MainActor
final class AppModel: ObservableObject {
    let library = ROMLibrary()
    let saveStates = SaveStateManager()
    let audioSession = AudioSession()

    /// iCloud (CloudKit) save-state sync (v1.9.7). Opt-in / off by default; gracefully
    /// no-ops when iCloud is unavailable. Mirrors `.rns` slots across the user's
    /// devices without ever blocking local save/load.
    lazy var cloudSaveStates = CloudSaveStateSync(saveStates: saveStates)

    // Power-user stores (v1.9.5).
    let palettes = PaletteManager()
    let hdpacks = HDPackStore()
    let movies = MovieManager()
    let overrides = GameOverrides()

    // Connectivity & scripting (v1.9.6). Both opt-in / off by default.
    let ra = RetroAchievementsModel()
    let netplay = NetplayModel()

    // Creator / power tools (v1.9.9 "Workshop"). Host output-only audio DSP;
    // off by default (a flat / disabled config is a bit-exact passthrough).
    let audioDepth = AudioDepthModel()

    // Store-readiness additions (v1.9.8). Gameplay capture (ReplayKit) + opt-in Game
    // Center sign-in; both no-op gracefully when unavailable.
    let recorder = ScreenRecorder()
    let gameCenter = GameCenterModel()

    /// The currently-running game, or nil when on the library screen.
    @Published var emulator: EmulatorCore?
    /// The library entry backing `emulator` (for save-state keying / metadata).
    @Published var currentEntry: LibraryEntry?
    /// v2.9.7 "Tandem" (plan item 6): a disk failed to load for want of the FDS BIOS;
    /// the ContentView presents a file picker while this is true, and the chosen
    /// file goes to `installFdsBios(from:)`, which re-opens `pendingFdsEntry`.
    @Published var needsFdsBios = false
    private var pendingFdsEntry: LibraryEntry?
    /// A transient error to surface to the user (load/import failures). v3.8.3: one that comes
    /// while another is shown waits for it, where it replaced it; `nil` puts the shown one away.
    var errorMessage: String? {
        get { shownError }
        set {
            guard let message = newValue else {
                shownError = nil
                showWaitingError()
                return
            }
            // The question of an unsaved game has the alert (v3.8.4): what comes meanwhile waits.
            if shownError == nil, !alertIsGoing, unsaved == nil {
                shownError = message
            } else if shownError != message, !waitingErrors.contains(message), waitingErrors.count < 8 {
                waitingErrors.append(message)
            }
        }
    }

    /// v3.8.3: tells of the running session's saves that could not be written, and when they are.
    private var saveReports: SaveReports?

    /// The last warning that told of saves which are written now.
    private var savedAgain: String?

    private func makeSaveReports(title: String) -> SaveReports {
        SaveReports(title: title) { [weak self] text, failed in
            // The main queue keeps the order of the writes; tasks need not.
            DispatchQueue.main.async {
                MainActor.assumeIsolated {
                    guard let self else { return }
                    // "It is saved now" would be shown after the next failure, when it is not.
                    if self.warningMessage == self.savedAgain { self.warningMessage = nil }
                    self.savedAgain = failed ? nil : text
                    if failed { self.errorMessage = text } else { self.warningMessage = text }
                }
            }
        }
    }

    /// The next one, when the alert of the last is gone: SwiftUI shows no alert anew whose
    /// condition was never false. What comes in between waits behind the others.
    private func showWaitingError() {
        guard !alertIsGoing else { return }
        alertIsGoing = true
        Task { @MainActor [weak self] in
            try? await Task.sleep(nanoseconds: 500_000_000)
            guard let self else { return }
            self.alertIsGoing = false
            if !self.waitingErrors.isEmpty { self.shownError = self.waitingErrors.removeFirst() }
        }
    }

    /// The last alert was just put away, and is still on its way out.
    private var alertIsGoing = false
    @Published private var shownError: String?
    private var waitingErrors: [String] = []

    /// A transient, non-blocking *notice* to surface to the user — distinct from
    /// `errorMessage` (an operation succeeded, but the host wants to caveat it).
    /// v2.0.5 "Landfall": carries the drained `HostWarning` text (e.g. a pre-Timebase
    /// `.rnm` load), the iOS analogue of the Android warning toast.
    @Published var warningMessage: String?

    // Settings (persisted lightly via UserDefaults + mirrored to iCloud, v1.9.5).
    @Published var filter: VideoFilter = .none {
        didSet {
            // During a cloud pull each property is set in turn; defer the (expensive)
            // re-apply to a single call at the end of `pullCloudConfig()`.
            if !isApplyingCloud { applyDisplaySettings() }
            UserDefaults.standard.set(Int(filter.rawValue), forKey: "filter")
            if !isApplyingCloud { cloud.setInt(Int(filter.rawValue), forKey: "filter") }
        }
    }
    /// v3.7.0 (`T-MOBILE-GAME-CORRECTIONS`, ADR 0051) — the per-game picture
    /// corrections (Rad Racer's coherent mid-line copy), on by default as on the
    /// desktop and in libretro; off draws the hardware's own picture. Applied to the
    /// running core at once (a movie or netplay session keeps its recorded choice
    /// until it ends: the bridge holds it). UNCOMPILED at v3.7.0.
    @Published var gameCorrections: Bool = UserDefaults.standard.object(forKey: "gameCorrections") as? Bool ?? true {
        didSet {
            UserDefaults.standard.set(gameCorrections, forKey: "gameCorrections")
            emulator?.setGameCorrectionsEnabled(gameCorrections)
        }
    }

    /// v3.8.2 (`T-MOBILE-CHIP-REVISIONS`) — the late 2A03's repeated sample fetch and the
    /// MMC5A, both off by default as on the desktop. Hardware options: a movie or a
    /// netplay session keeps its own until it ends (the bridge holds it).
    @Published var late2A03: Bool = UserDefaults.standard.bool(forKey: "late2a03") {
        didSet {
            UserDefaults.standard.set(late2A03, forKey: "late2a03")
            emulator?.setLate2A03(late2A03)
        }
    }
    @Published var mmc5a: Bool = UserDefaults.standard.bool(forKey: "mmc5a") {
        didSet {
            UserDefaults.standard.set(mmc5a, forKey: "mmc5a")
            emulator?.setMmc5a(mmc5a)
        }
    }

    @Published var muted: Bool = false {
        didSet {
            emulator?.isMuted = muted
            UserDefaults.standard.set(muted, forKey: "muted")
            if !isApplyingCloud { cloud.setBool(muted, forKey: "muted") }
        }
    }
    /// The global default palette id (an imported `.pal` stem), or "" for the
    /// built-in NES palette. Per-game overrides can pick a different palette.
    @Published var globalPaletteId: String = "" {
        didSet {
            if !isApplyingCloud { applyDisplaySettings() }
            UserDefaults.standard.set(globalPaletteId, forKey: "paletteId")
            if !isApplyingCloud { cloud.setString(globalPaletteId, forKey: "paletteId") }
        }
    }
    /// Whether a TAS movie is being recorded / played (reactive mirror of the core's
    /// `movieIsRecording` / `movieIsPlaying`, updated by the movie control methods).
    @Published var movieRecording = false
    /// v3.8.3: a recording whose file could not be written, and the game's name.
    @Published private(set) var unsavedMovie: (Data, String)?
    @Published var moviePlaying = false

    // Per-filter shader parameters (the tunable knobs the renderer's filter pipelines
    // read). Each maps into the gfx `p0..p3` per `filterParams(_:)`, matching the
    // gfx_metal.rs param layout (Scanlines [intensity]; CRT [intensity, mask]; NTSC
    // [saturation, sharpness, tint, phase]). Defaults match the Android knob set.
    // `didSet` re-applies live to the running renderer and persists to UserDefaults.
    @Published var scanlineIntensity: Float = 0.5 {
        didSet { persistParam(scanlineIntensity, key: "scanlineIntensity") }
    }
    @Published var crtMask: Float = 0.10 {
        didSet { persistParam(crtMask, key: "crtMask") }
    }
    @Published var ntscSaturation: Float = 0.55 {
        didSet { persistParam(ntscSaturation, key: "ntscSaturation") }
    }
    @Published var ntscSharpness: Float = 0.08 {
        didSet { persistParam(ntscSharpness, key: "ntscSharpness") }
    }
    @Published var ntscTint: Float = 0.0 {
        didSet { persistParam(ntscTint, key: "ntscTint") }
    }
    @Published var ntscPhase: Float = 0.0 {
        didSet { persistParam(ntscPhase, key: "ntscPhase") }
    }
    /// Optional Core Haptics feedback on on-screen button presses (OFF by default).
    @Published var hapticsEnabled: Bool = false {
        didSet {
            haptics.isEnabled = hapticsEnabled
            if hapticsEnabled { haptics.prepare() }
            UserDefaults.standard.set(hapticsEnabled, forKey: "hapticsEnabled")
            if !isApplyingCloud { cloud.setBool(hapticsEnabled, forKey: "hapticsEnabled") }
        }
    }

    /// Cancel opposite directions (v2.9.7 "Tandem", plan item 8): Up + Down, or
    /// Left + Right, held together reach the console as neither (neutral SOCD).
    /// **On by default** -- the behaviour since v2.9.2 and the desktop's
    /// `[input] allow_opposing_directions = false`. Off passes every combination
    /// through, for games and TAS-style play that depend on it. Device-local (not
    /// cloud-synced), like the crash-report switch. Re-pushes every port so a held
    /// opposing pair changes at once.
    @Published var cancelOpposites: Bool = true {
        didSet {
            UserDefaults.standard.set(cancelOpposites, forKey: "cancelOpposites")
            for port in 0..<4 { pushInput(port: port) }
        }
    }

    /// Opt-in crash reporting (v2.0.6 "Parity"): **off by default**, privacy-first.
    /// When on, an uncaught-`NSException` handler writes local crash logs the user can
    /// view / copy from Settings; RustyNES uploads nothing, so the "Data Not Collected"
    /// privacy label holds. Not cloud-synced — a device-local diagnostic preference.
    @Published var crashReportingEnabled: Bool = false {
        didSet {
            UserDefaults.standard.set(crashReportingEnabled, forKey: CrashReporter.enabledKey)
            // Install lazily on opt-in; the handler re-checks the live flag at crash
            // time, so opting back out stops new logs without needing to uninstall.
            if crashReportingEnabled { CrashReporter.install(enabled: true) }
        }
    }

    /// Persist one shader param: re-apply to the renderer, write UserDefaults, and
    /// mirror to iCloud (unless we are currently applying a remote change).
    private func persistParam(_ value: Float, key: String) {
        // Skip the per-knob re-apply during a cloud pull; `pullCloudConfig()`
        // applies once after all values are set.
        if !isApplyingCloud { applyDisplaySettings() }
        UserDefaults.standard.set(value, forKey: key)
        if !isApplyingCloud { cloud.setFloat(value, forKey: key) }
    }

    /// True while applying a remote iCloud change, so the property `didSet`s don't
    /// echo it back to the cloud store (which would fight a concurrent remote edit).
    private var isApplyingCloud = false

    /// The config keys mirrored to iCloud (the global Settings scalars — NOT
    /// save-states or ROMs, and NOT per-game overrides, which stay local).
    private static let cloudKeys = [
        "filter", "muted", "hapticsEnabled", "paletteId",
        "scanlineIntensity", "crtMask",
        "ntscSaturation", "ntscSharpness", "ntscTint", "ntscPhase",
    ]

    /// The iCloud key-value sync (v1.9.5). Lazy so it is created after the stored
    /// managers; pulls remote config on an external change. Gracefully no-ops when
    /// iCloud is unavailable.
    private lazy var cloud: CloudConfigSync = {
        let sync = CloudConfigSync(keys: Self.cloudKeys)
        // The store posts its change notification on the main queue, but hop to the
        // main actor explicitly (matching the audio-session callbacks) so the
        // `@MainActor` pull is well-formed under any concurrency checking.
        sync.onExternalChange = { [weak self] in
            Task { @MainActor in self?.pullCloudConfig() }
        }
        return sync
    }()

    /// The multi-controller (P1-P4) hardware-pad manager. Exposed so SettingsView can
    /// list controllers, reassign ports, and edit the remap.
    let gamepads = GameControllerManager()
    private let haptics = HapticsManager()

    private var touchMask: UInt8 = 0
    /// Per-port hardware-pad masks (P1-P4). Touch input ORs into port 0 only.
    private var padMasks: [UInt8] = Array(repeating: 0, count: GameControllerManager.maxPlayers)

    /// Whether the device can play haptics (drives the Settings toggle's enabled state).
    var hapticsSupported: Bool { haptics.isSupported }

    init() {
        // Suppress cloud echo while restoring the persisted local values (the
        // property `didSet`s would otherwise push the just-restored values back).
        isApplyingCloud = true
        if let raw = UserDefaults.standard.object(forKey: "filter") as? Int,
           let f = VideoFilter(rawValue: UInt8(raw)) {
            filter = f
        }
        muted = UserDefaults.standard.bool(forKey: "muted")
        hapticsEnabled = UserDefaults.standard.bool(forKey: "hapticsEnabled")
        crashReportingEnabled = UserDefaults.standard.bool(forKey: CrashReporter.enabledKey)
        // v2.9.7: default ON when never written (`bool(forKey:)` would read false).
        cancelOpposites = UserDefaults.standard.object(forKey: "cancelOpposites") as? Bool ?? true
        globalPaletteId = UserDefaults.standard.string(forKey: "paletteId") ?? ""
        // Restore the persisted shader params, falling back to the defaults above when
        // a key was never written (UserDefaults.float returns 0 for a missing key, so
        // probe `object(forKey:)` to distinguish "unset" from a stored 0).
        let defaults = UserDefaults.standard
        func storedFloat(_ key: String, _ fallback: Float) -> Float {
            defaults.object(forKey: key) == nil ? fallback : defaults.float(forKey: key)
        }
        scanlineIntensity = storedFloat("scanlineIntensity", scanlineIntensity)
        crtMask = storedFloat("crtMask", crtMask)
        ntscSaturation = storedFloat("ntscSaturation", ntscSaturation)
        ntscSharpness = storedFloat("ntscSharpness", ntscSharpness)
        ntscTint = storedFloat("ntscTint", ntscTint)
        ntscPhase = storedFloat("ntscPhase", ntscPhase)
        // A property's `didSet` does NOT run for in-init assignment, so sync the
        // haptics engine to the persisted value explicitly (otherwise a stored
        // `true` would leave the generator unprepared until the user re-toggles).
        haptics.isEnabled = hapticsEnabled
        // Install the opt-in crash handler at launch if the user previously enabled it
        // (a property `didSet` does NOT run for in-init assignment, so install here).
        CrashReporter.install(enabled: crashReportingEnabled)
        isApplyingCloud = false

        // Reconcile with iCloud at launch: pull any values another device wrote
        // (last-writer-wins — the cloud value wins when present). A no-op when
        // iCloud is unavailable. Done after local restore so a fresh install
        // adopts the user's synced config.
        pullCloudConfig()

        // Audio interruptions (phone call / Siri) and route changes (headphones
        // unplugged) flow through the run-state composition so they don't fight the
        // scene/menu pause gates: set a sticky `audioInterrupted` flag and recompute.
        // AVAudioSession interruption / route-change notifications are delivered on
        // an arbitrary (often background) thread, so hop to the main actor before
        // touching this `@MainActor` model.
        audioSession.onShouldPause = { [weak self] in
            Task { @MainActor in
                self?.audioInterrupted = true
                self?.applyRunState()
            }
        }
        audioSession.onShouldResume = { [weak self] in
            Task { @MainActor in
                self?.audioInterrupted = false
                self?.applyRunState()
            }
        }
        // v2.7.4: headphones unplugged. Paused until the player's next menu close
        // (or a fresh foreground) -- no "resume" event follows a route loss.
        audioSession.onRouteLost = { [weak self] in
            Task { @MainActor in
                self?.routePaused = true
                self?.applyRunState()
            }
        }
        // v2.7.4 (IOS-08): media services were reset. Re-configure the session,
        // then rebuild the output sink over the running core.
        audioSession.onMediaServicesReset = { [weak self] in
            Task { @MainActor in
                guard let self else { return }
                self.audioSession.configure()
                self.emulator?.rebuildAudioSink()
                self.applyRunState()
            }
        }
        gamepads.onMaskChanged = { [weak self] port, mask in
            guard let self else { return }
            let p = Int(port)
            guard p >= 0, p < self.padMasks.count else { return }
            self.padMasks[p] = mask
            self.pushInput(port: p)
        }
        gamepads.start()

        // v2.7.4 (frontend audit IOS-11): nothing reacted to the device heating
        // up. At `.serious` / `.critical` thermal state the video filter is
        // suspended (see `applyDisplaySettings`); the core itself is cheap and
        // keeps running at full speed. The notification arrives on an arbitrary
        // thread, so hop to the main actor.
        NotificationCenter.default.addObserver(
            forName: ProcessInfo.thermalStateDidChangeNotification,
            object: nil,
            queue: .main
        ) { [weak self] _ in
            Task { @MainActor in self?.updateThermalState() }
        }
        updateThermalState()

        // Re-apply the host audio-depth DSP to the running core whenever a setting
        // changes (no-op when no game is running). v1.9.9.
        audioDepth.onChange = { [weak self] in self?.applyAudioDepth() }

        ra.onProgressWritten = { [weak self] error in self?.saveReports?.wrote(.progress, error: error) }

        // Check the iCloud account status at launch so the save-state sync indicator
        // and reconciliation are ready by the time a game opens (a no-op when the
        // sync toggle is off / iCloud is unavailable).
        cloudSaveStates.start()

        // Authenticate Game Center at launch only if the user previously opted in
        // (a no-op when the toggle is off / Game Center is unavailable). v1.9.8.
        gameCenter.start()
    }

    // MARK: - Session lifecycle

    /// The last opening that was asked for, for the next one to wait for.
    private var opening: Task<Void, Never>?

    /// Open a library entry. One at a time and in the order asked for (v3.8.4, as on Android
    /// since v3.8.3): an opening waits for files twice, and of two the first could be ready
    /// last and take the place of the second.
    func openGame(_ entry: LibraryEntry) async {
        let before = opening
        let mine = Task { @MainActor in
            await before?.value
            await self.openNow(entry)
        }
        opening = mine
        await mine.value
    }

    /// Read its bytes, build a fresh EmulatorCore, and start.
    /// The ROM read runs off the main actor (see `ROMLibrary.romData`).
    private func openNow(_ entry: LibraryEntry) async {
        do {
            audioSession.configure()
            let data = try await library.romData(for: entry)
            // v2.9.7: the stored FDS BIOS rides along (a cartridge or NSF ignores it).
            let core = try EmulatorCore(romData: data, fdsBios: FdsBiosStore.load())
            // v2.9.9 (re-audit NF-21): key this game by the core's identity. An
            // entry from before v2.9.9 is keyed by the whole file's hash; move it,
            // then its saves, states, RA progress and overrides, once. The library
            // goes first: when it cannot move, the old key stays for this session
            // and nothing else moves, so the stores never split between two keys.
            let entry = await migrateKey(entry, to: core.romIdentity)
            // v3.2.0: an FDS disk boots the copy it saved last session, under the
            // pristine disk's identity (`bootSavedDisk`), so `entry.sha` keys
            // everything, the save file included. On any failure the pristine disk
            // stays loaded. Before the battery and the auto-resume state, which are
            // newer.
            //
            // The OUTGOING game's disk is flushed first: reopening the running FDS
            // game used to boot the file before its newest writes reached it, and
            // the flush that followed was then overwritten by the new core's first
            // disk write (CodeRabbit on #605). `currentEntry` and `emulator` are
            // still the outgoing game's here (both change below), so the flush
            // keys and reads the outgoing disk, as it did when it ran later.
            //
            // v3.8.4: and if what it writes does not get to its file, the game stays until the
            // player has said that its progress may go.
            if let why = unsavedProgress() {
                askToDiscard(why, thenOpen: entry)
                return
            }
            // One that is still being asked was about the game that goes now.
            putUnsavedAway()
            flushBatteryNow()
            let diskNotice = bootSavedDiskIfAny(core, sha: entry.sha)
            core.isMuted = muted
            // v2.9.2 (AUD-14): pace the gamepad turbo pulse by emulated frames.
            // Captures the manager (a plain class), not `self`, so the closure
            // touches no main-actor state of this model.
            let pads = gamepads
            core.onFrameWillRun = { [weak pads] in pads?.advanceTurboFrame() }
            core.onRendererReady = { [weak self] in Task { @MainActor in self?.applyRunState() } }
            core.onRendererFailed = { [weak self] in
                Task { @MainActor in
                    self?.errorMessage = String(
                        localized: "The picture could not be set up. The game waits, and the app goes on trying."
                    )
                }
            }
            // v2.7.4 (MOB-05): the outgoing game's final battery write (done above,
            // with its disk), then the incoming game's `.sav`, loaded before its
            // first frame.
            let reports = makeSaveReports(title: entry.name)
            let batteryNotice = attachBattery(core: core, sha: entry.sha, reports: reports)
            // Tear any prior session's connectivity state down before freeing its core
            // (RA persists per-game progress; netplay ends on a ROM swap).
            ra.detachFromGame()
            // Its progress was the last write of the game that goes.
            saveReports?.ended()
            saveReports = reports
            netplay.detach()
            emulator?.shutdown()
            emulator = core
            startWarningPoll()
            for notice in [batteryNotice, diskNotice].compactMap({ $0 }) { errorMessage = notice }
            currentEntry = entry
            // After `emulator` and `currentEntry` name the new game, so the
            // first tick keys and reads its disk (v3.6.0).
            startFdsPoll()
            library.markPlayed(entry.sha, info: core.info)
            // Apply this game's per-game overrides if any, else the global defaults
            // (filter + shader params + palette + HD-pack).
            applyDisplaySettings()
            applyAudioDepth()
            // v3.7.0: the player's correction setting on the new core.
            core.setGameCorrectionsEnabled(gameCorrections)
            // v3.8.2: and the chip revisions.
            core.setLate2A03(late2A03)
            core.setMmc5a(mmc5a)
            loadFourScreens(core, sha: entry.sha)
            // v3.7.0 (D24 rows 1-2): the widget's last-played game, and the
            // external display's frame source.
            ResumeWidgetStore.publish(name: entry.name, sha: entry.sha)
            ExternalDisplayHub.shared.frameSource = { [weak core] in core?.lastFrame }
            syncMovieState()
            // Wire connectivity & scripting into the fresh core (no-ops when disabled).
            ra.attach(core: core, romData: data, sha: entry.sha)
            netplay.attach(core: core)
            // Reconcile this game's cloud save-states (pull any newer-remote slots).
            cloudSaveStates.setCurrentGame(sha: entry.sha)
        } catch MobileError.MissingFdsBios {
            // v2.9.7: ask for disksys.rom once, then open this disk again.
            pendingFdsEntry = entry
            needsFdsBios = true
        } catch {
            errorMessage = "Could not load \(entry.name): \(error.localizedDescription)"
        }
    }

    /// v2.9.9 (re-audit NF-21) — the one-time move of `entry` from the whole-file
    /// key to `identity` (see `RomKeyMigration`). Returns the entry to open: the
    /// moved one, the one already keyed by `identity`, or `entry` itself when the
    /// keys are equal or the library entry could not move.
    ///
    /// Recoverable after a partial failure: the library rekey records the old key
    /// in the entry (`pendingLegacyKey`, in the same index save), and every open of
    /// an entry still carrying it re-runs the file and override moves, which are
    /// idempotent. The marker is cleared only when both report nothing pending, so
    /// a battery, state or RA file whose move failed on one launch is retried on
    /// the next instead of being stranded under a key nothing names any more.
    private func migrateKey(_ entry: LibraryEntry, to identity: String) async -> LibraryEntry {
        let legacy: String
        var current = entry
        if entry.sha != identity {
            legacy = entry.sha
            guard let moved = library.rekey(from: legacy, to: identity) else { return entry }
            current = moved
        } else if let pending = entry.pendingLegacyKey, pending != identity {
            legacy = pending
        } else {
            return entry
        }
        let files = await Task.detached(priority: .userInitiated) {
            RomKeyMigration.migrateFiles(legacy: legacy, identity: identity)
        }.value
        moveFourScreens(from: legacy, to: identity)
        let overridesDone = overrides.rekey(from: legacy, to: identity)
        guard files.isComplete, overridesDone else {
            NSLog("%@", "RustyNES: key migration of \(identity) left \(files.pending) file(s) pending; retried on next open")
            return current
        }
        return library.finishMigration(of: identity, from: legacy) ?? current
    }

    /// The player closed the picker without a file (v3.8.3): say what the disk needs, as on Android.
    func cancelFdsBios() {
        pendingFdsEntry = nil
        errorMessage = "FDS disks need the BIOS: open the disk again and choose disksys.rom."
    }

    /// v2.9.7 "Tandem" (plan item 6): store the FDS BIOS the user picked (checked at
    /// 8 KiB, kept in Application Support) and re-open the disk that needed it.
    func installFdsBios(from url: URL) async {
        let entry = pendingFdsEntry
        pendingFdsEntry = nil
        let scoped = url.startAccessingSecurityScopedResource()
        defer { if scoped { url.stopAccessingSecurityScopedResource() } }
        guard let bytes = try? Data(contentsOf: url), FdsBiosStore.save(bytes) else {
            errorMessage = "Not an FDS BIOS: disksys.rom is exactly \(FdsBiosStore.size) bytes."
            return
        }
        if let entry { await openGame(entry) }
    }

    /// Import a ROM from a picked URL and immediately open it. The import read +
    /// the subsequent ROM read both run off the main actor.
    func importAndOpen(_ url: URL) async {
        do {
            let entry = try await library.importROM(from: url)
            await openGame(entry)
        } catch {
            errorMessage = "Import failed: \(error.localizedDescription)"
        }
    }

    /// v3.7.0 (D24 row 1) — reopen the last-played game, for the home-screen
    /// widget's `rustynes://resume` link. A no-op when the library no longer has it.
    func resumeLastPlayed() async {
        guard let last = ResumeWidgetShared.read(),
              let entry = library.entries.first(where: { $0.sha == last.sha })
        else { return }
        if currentEntry?.sha == entry.sha, emulator != nil { return }
        await openGame(entry)
    }

    /// What of a game could not be saved when the player was about to end it (v3.8.4).
    struct UnsavedGame {
        /// What, and why.
        let why: String
        /// The game that was to be opened in its place, or nil to go back to the library.
        let next: LibraryEntry?
    }

    /// Set while the player is asked whether that may be lost.
    @Published private(set) var unsaved: UnsavedGame?

    /// The player leaves the running game. If its progress cannot be saved the game stays, and
    /// the player is asked: a game that is gone cannot be saved any more. (A write to its disk
    /// that the game leaves half done is no such failure; it counts as lost, and is told.)
    func closeGame() {
        if let why = unsavedProgress() {
            askToDiscard(why, thenOpen: nil)
        } else {
            endGame()
        }
    }

    /// Ask, unless the player is reading something else: then this is said after it, and the
    /// game stays all the same.
    private func askToDiscard(_ why: String, thenOpen next: LibraryEntry?) {
        if shownError == nil, warningMessage == nil, !alertIsGoing {
            unsaved = UnsavedGame(why: why, next: next)
        } else {
            errorMessage = why + " " + String(localized: "The game was not closed.")
        }
    }

    /// The question is answered, and its alert goes.
    func putUnsavedAway() {
        guard unsaved != nil else { return }
        unsaved = nil
        // A notice that came meanwhile is shown when the alert is gone, as the errors are.
        let notice = warningMessage
        warningMessage = nil
        showWaitingError()
        guard let notice else { return }
        Task { @MainActor [weak self] in
            try? await Task.sleep(nanoseconds: 600_000_000)
            if self?.warningMessage == nil { self?.warningMessage = notice }
        }
    }

    /// The answer was that `game`'s progress may go.
    func discardProgress(of game: UnsavedGame) {
        endGame()
        if let next = game.next { Task { await openGame(next) } }
    }

    /// Close the running game and return to the library.
    private func endGame() {
        // v2.7.4 (MOB-05): the final battery write while the core is still alive.
        flushBatteryNow()
        battery = nil
        batteryTimer?.invalidate()
        batteryTimer = nil
        // Persist RA progress + end any netplay session while the core is still alive.
        ra.detachFromGame()
        saveReports?.ended()
        saveReports = nil
        netplay.detach()
        cloudSaveStates.setCurrentGame(sha: nil)
        warningTimer?.invalidate()
        warningTimer = nil
        fdsTimer?.invalidate()
        fdsTimer = nil
        emulator?.shutdown()
        emulator = nil
        currentEntry = nil
        fourScreens = nil
        ExternalDisplayHub.shared.frameSource = nil
        movieRecording = false
        moviePlaying = false
        audioSession.deactivate()
    }

    // MARK: - Lua scripting (v1.9.6)

    /// The last script text entered in the Lua console, persisted for convenience.
    var lastLuaScript: String {
        get { UserDefaults.standard.string(forKey: "luaLastScript") ?? "" }
        set { UserDefaults.standard.set(newValue, forKey: "luaLastScript") }
    }

    /// Load a Lua script into the running game (persisting the text).
    /// - Throws: `MobileError.script` if it fails to compile / load.
    func loadLuaScript(_ src: String) throws {
        guard let emulator else { throw AppError.noGame }
        // Persist the text BEFORE attempting the load so a failed compile (syntax
        // error) still keeps the user's edit; the load error is rethrown so the
        // caller can surface it.
        lastLuaScript = src
        try emulator.loadScript(src)
    }

    func unloadLuaScript() { emulator?.unloadScript() }
    var luaIsLoaded: Bool { emulator?.scriptIsLoaded ?? false }
    func drainLuaLog() -> [String] { emulator?.drainScriptLog() ?? [] }

    // MARK: - Audio depth (v1.9.9)

    /// Apply the current host audio-depth (EQ / pan / reverb / crossfeed) config to
    /// the running core (no-op when no game is running).
    func applyAudioDepth() { audioDepth.apply(to: emulator) }

    // MARK: - Foreign movie import (v1.9.9)

    /// Import a foreign movie (`.fm2` / `.bk2` / `.fcm` / `.fmv` / `.vmv`) at `url`,
    /// transcode it to a native `.rnm` for the running game, save it under the game's
    /// name, and start playback. The file read runs off the main actor; the core call
    /// + state update hop back. A malformed file surfaces a clean error (never a crash).
    func importForeignMovie(at url: URL) {
        guard let emulator else { errorMessage = String(localized: "No game is running."); return }
        let ext = url.pathExtension.lowercased()
        // Reject unsupported extensions synchronously on the main actor.
        guard ["fm2", "bk2", "fcm", "fmv", "vmv"].contains(ext) else {
            errorMessage = String(
                format: String(localized: "Unsupported movie format: %@"), ext
            )
            return
        }
        Task {
            // Acquire the security scope on the main actor and hold it across the
            // off-main read. Security-scoped access is actor-bound, so it must NOT be
            // started inside the detached task. The detached task only reads bytes
            // (`Data` is Sendable); the non-Sendable `emulator` never crosses into it.
            guard url.startAccessingSecurityScopedResource() else {
                self.errorMessage = AppError.fileAccessDenied.localizedDescription
                return
            }
            defer { url.stopAccessingSecurityScopedResource() }

            let data: Data
            do {
                // Read off the main actor so a large file doesn't block the UI.
                data = try await Task.detached(priority: .userInitiated) {
                    try Data(contentsOf: url)
                }.value
            } catch {
                self.errorMessage = String(
                    format: String(localized: "Movie import failed: %@"),
                    error.localizedDescription
                )
                return
            }

            // Transcode on the main actor with the returned `Data`: the bridge call
            // computes rom_sha256 internally and locks the core. Movies are small
            // (worst case a 16 MiB `.bk2`), so the transcode on main is acceptable
            // and keeps the non-Sendable `emulator` off any detached task.
            let rnm: Data
            do {
                switch ext {
                case "fm2": rnm = try emulator.movieImportFm2(data)
                case "bk2": rnm = try emulator.movieImportBk2(data)
                case "fcm": rnm = try emulator.movieImportFcm(data)
                case "fmv": rnm = try emulator.movieImportFmv(data)
                default: rnm = try emulator.movieImportVmv(data)
                }
            } catch {
                self.errorMessage = String(
                    format: String(localized: "Movie import failed: %@"),
                    error.localizedDescription
                )
                return
            }

            // Save, play, sync.
            let name = (self.currentEntry?.name ?? "movie") + "-" + ext
            var notKept: Error?
            do {
                try self.movies.save(rnm, gameName: name)
            } catch {
                notKept = error
            }
            do {
                try emulator.moviePlay(rnm)
                self.syncMovieState()
                self.surfaceWarnings()
                // It plays all the same, but the player will not find it in the list (v3.8.4).
                if let notKept {
                    self.errorMessage = String(
                        format: String(localized: "The movie plays, but it was not kept: %@"),
                        notKept.localizedDescription
                    )
                }
            } catch {
                self.errorMessage = String(
                    format: String(localized: "Movie import failed: %@"),
                    error.localizedDescription
                )
            }
        }
    }

    // MARK: - Input fan-in

    /// The on-screen pad reports its combined multi-touch mask here; merged with the
    /// P1 hardware-pad mask. A rising edge (any newly pressed button) fires a haptic.
    /// The mask is the RAW touch union (v2.9.7): opposite directions are cancelled
    /// in `pushInput`, on touch and hardware combined. The haptic compares the
    /// cleaned masks, so a second finger on the opposite arm does not tick.
    func setTouchMask(_ mask: UInt8) {
        var before = NesButtonMask(bits: touchMask)
        var after = NesButtonMask(bits: mask)
        before.cancelOpposingDirections(enabled: cancelOpposites)
        after.cancelOpposingDirections(enabled: cancelOpposites)
        let newlyPressed = after.bits & ~before.bits
        touchMask = mask
        if newlyPressed != 0 { haptics.tap() }
        pushInput(port: 0)
    }

    /// Forward one port's effective mask to the core. Port 0 is touch OR P1 pad; the
    /// other ports are their pad mask alone.
    private func pushInput(port: Int) {
        guard let emulator else { return }
        // AUD-10: opposing directions are cancelled on the COMBINED mask, as the
        // desktop does per player -- the touch pad cleans its own union, but a
        // touch direction plus the opposite on a hardware pad would otherwise
        // still reach the core. (CodeRabbit on #563.)
        var m = NesButtonMask(bits: port == 0 ? touchMask | padMasks[0] : padMasks[port])
        m.cancelOpposingDirections(enabled: cancelOpposites)
        emulator.setButtons(port: UInt32(port), mask: m.bits)
    }

    // MARK: - Settings application

    /// Apply the effective display settings (filter + shader params + palette +
    /// HD-pack) for the running game to the renderer/core: the per-game override if
    /// one exists, else the global defaults. Idempotent — safe to call after any
    /// settings change. A no-op when no game is running.
    func applyDisplaySettings() {
        guard let emulator else { return }
        let e = effectiveDisplay()
        applyFilter()
        // Palette: "" means the built-in NES palette; a "builtin.*" id selects a v1.9.8
        // accessibility palette; otherwise it is an imported `.pal` stem. An
        // unknown/missing id falls back to the built-in palette.
        let paletteBytes: Data? = e.paletteId.isEmpty
            ? nil
            : (AccessibilityPalettes.bytes(id: e.paletteId) ?? palettes.bytes(id: e.paletteId))
        if let bytes = paletteBytes {
            do {
                try emulator.loadPalette(bytes)
            } catch {
                // Revert to a known renderer state (built-in palette) so the UI
                // selection doesn't claim a palette that isn't actually loaded.
                emulator.clearPalette()
                errorMessage = String(format: String(localized: "Could not load palette: %@"), error.localizedDescription)
            }
        } else {
            emulator.clearPalette()
        }
        // HD-pack: "" means none; an unknown/missing id unloads.
        if e.hdpackId.isEmpty {
            emulator.unloadHDPack()
        } else if let bytes = hdpacks.bytes(id: e.hdpackId) {
            do {
                try emulator.loadHDPack(bytes)
            } catch {
                // Unload so a stale/failed pack isn't left active, and surface it.
                emulator.unloadHDPack()
                errorMessage = String(format: String(localized: "Could not load HD-pack: %@"), error.localizedDescription)
            }
        } else {
            emulator.unloadHDPack()
        }
    }

    /// The resolved display settings for the running game: the per-game override if
    /// present, else the global defaults.
    private func effectiveDisplay()
        -> (filter: VideoFilter, params: (Float, Float, Float, Float), paletteId: String, hdpackId: String) {
        if let sha = currentEntry?.sha, let o = overrides.settings(for: sha) {
            let f = VideoFilter(rawValue: o.filter) ?? .none
            return (
                f,
                Self.params(
                    for: f, scan: o.scanlineIntensity, mask: o.crtMask,
                    sat: o.ntscSaturation, sharp: o.ntscSharpness, tint: o.ntscTint, phase: o.ntscPhase
                ),
                o.paletteId, o.hdpackId
            )
        }
        return (filter, filterParams(filter), globalPaletteId, "")
    }

    /// The four `p0..p3` shader params for `filter`, in the order the renderer's
    /// pipelines expect (gfx_metal.rs): Scanlines = [intensity]; CRT = [intensity,
    /// mask]; NTSC = [saturation, sharpness, tint, phase]. None / Bisqwit run at
    /// neutral params (Bisqwit's per-frame phase + picture knobs are handled in the
    /// renderer via `set_index_frame` / aux, so it has no host-tunable sliders).
    func filterParams(_ filter: VideoFilter) -> (Float, Float, Float, Float) {
        Self.params(
            for: filter, scan: scanlineIntensity, mask: crtMask,
            sat: ntscSaturation, sharp: ntscSharpness, tint: ntscTint, phase: ntscPhase
        )
    }

    /// Pure mapping of named knob values to the renderer's `p0..p3` layout (shared
    /// by the global defaults and the per-game overrides).
    static func params(
        for filter: VideoFilter,
        scan: Float, mask: Float, sat: Float, sharp: Float, tint: Float, phase: Float
    ) -> (Float, Float, Float, Float) {
        switch filter {
        case .none: return (0, 0, 0, 0)
        case .scanlines: return (scan, 0, 0, 0)
        case .crt: return (scan, mask, 0, 0)
        case .ntsc: return (sat, sharp, tint, phase)
        case .bisqwit: return (0, 0, 0, 0)
        }
    }

    // MARK: - Per-game overrides (v1.9.5)

    /// Whether the running game has a per-game override.
    var currentGameHasOverride: Bool {
        guard let sha = currentEntry?.sha else { return false }
        return overrides.has(sha)
    }

    /// The running game's override, or nil.
    var currentGameOverride: GameDisplaySettings? {
        guard let sha = currentEntry?.sha else { return nil }
        return overrides.settings(for: sha)
    }

    /// Enable a per-game override for the running game, seeded from the current
    /// global defaults, then apply it.
    func enableCurrentGameOverride() {
        guard let sha = currentEntry?.sha else { return }
        let seed = GameDisplaySettings(
            filter: filter.rawValue,
            scanlineIntensity: scanlineIntensity,
            crtMask: crtMask,
            ntscSaturation: ntscSaturation,
            ntscSharpness: ntscSharpness,
            ntscTint: ntscTint,
            ntscPhase: ntscPhase,
            paletteId: globalPaletteId,
            hdpackId: ""
        )
        overrides.set(seed, for: sha)
        applyDisplaySettings()
    }

    /// Replace the running game's override and re-apply.
    func updateCurrentGameOverride(_ settings: GameDisplaySettings) {
        guard let sha = currentEntry?.sha else { return }
        overrides.set(settings, for: sha)
        applyDisplaySettings()
    }

    /// Remove the running game's override (revert to the global defaults) and
    /// re-apply.
    func clearCurrentGameOverride() {
        guard let sha = currentEntry?.sha else { return }
        overrides.clear(for: sha)
        applyDisplaySettings()
    }

    // MARK: - TAS movies (v1.9.5)

    func startMovieRecordFromPowerOn() {
        emulator?.movieRecordFromPowerOn()
        syncMovieState()
        if movieRecording { unsavedMovie = nil }
    }

    func startMovieRecordFromHere() {
        emulator?.movieRecordFromHere()
        syncMovieState()
        if movieRecording { unsavedMovie = nil }
    }

    /// Stop recording, save the `.rnm` to the sandbox under the game's name.
    ///
    /// The core gives a recording away once. One whose file could not be written waits in
    /// `unsavedMovie` (v3.8.3) and is written by the next call. A later recording, or the
    /// player stopping one without saving it, ends the wait.
    func stopAndSaveMovie() {
        if let emulator, emulator.movieIsRecording {
            let bytes = emulator.movieStopRecording()
            syncMovieState()
            unsavedMovie = bytes.isEmpty ? nil : (bytes, currentEntry?.name ?? "movie")
        }
        guard let (bytes, name) = unsavedMovie else { return }
        do {
            try movies.save(bytes, gameName: name)
            unsavedMovie = nil
        } catch {
            errorMessage = "Could not save movie: \(error.localizedDescription). It is kept: save it again."
        }
    }

    /// Load + play a saved or imported `.rnm` at `url`. The file read can block on a
    /// large or security-scoped file, so it runs off the main actor; the core call +
    /// state update hop back to the main actor.
    func playMovie(at url: URL) {
        Task {
            let scoped = url.startAccessingSecurityScopedResource()
            let data: Data
            do {
                data = try await Task.detached(priority: .userInitiated) {
                    try Data(contentsOf: url)
                }.value
            } catch {
                if scoped { url.stopAccessingSecurityScopedResource() }
                self.errorMessage = "Could not read movie file: \(error.localizedDescription)"
                return
            }
            if scoped { url.stopAccessingSecurityScopedResource() }
            do {
                try self.emulator?.moviePlay(data)
                self.syncMovieState()
                self.surfaceWarnings()
            } catch {
                self.errorMessage = "Movie playback failed: \(error.localizedDescription)"
            }
        }
    }

    func stopMovie() {
        if emulator?.movieIsRecording == true { unsavedMovie = nil }
        emulator?.movieStop()
        syncMovieState()
    }

    /// Refresh the reactive `movieRecording` / `moviePlaying` mirrors from the core.
    private func syncMovieState() {
        movieRecording = emulator?.movieIsRecording ?? false
        moviePlaying = emulator?.movieIsPlaying ?? false
    }

    /// Drain any host warnings the core queued during the last movie load and surface
    /// them once (v2.0.5 "Landfall"). Called after a successful `moviePlay`: a
    /// pre-v2.0.0 `.rnm` still plays back, but the core queues a `HostWarning` so the
    /// user learns byte-exact reproduction isn't guaranteed across the ADR-0028
    /// timebase change. Non-blocking — routed through `warningMessage`, not
    /// `errorMessage`, since the operation succeeded.
    private func surfaceWarnings() {
        guard let warnings = emulator?.drainWarnings(), !warnings.isEmpty else { return }
        warningMessage = warnings.joined(separator: "\n")
    }

    /// Polls `surfaceWarnings` once a second while a game is open (v2.7.4). The
    /// bridge also queues `recoveredFromInternalError` when it contains a panic
    /// (MOB-07), and nothing drained the queue outside a movie load, so that
    /// message never reached the screen.
    private var warningTimer: Timer?

    private func startWarningPoll() {
        warningTimer?.invalidate()
        warningTimer = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
            Task { @MainActor in self?.surfaceWarnings() }
        }
    }

    // MARK: - iCloud config sync (v1.9.5)

    /// Pull the cloud config values into the local model (last-writer-wins: a
    /// present cloud value overrides the local one). Guarded so the resulting
    /// property `didSet`s don't echo back to the cloud store.
    private func pullCloudConfig() {
        isApplyingCloud = true
        if let raw = cloud.int(forKey: "filter"), let f = VideoFilter(rawValue: UInt8(clamping: raw)) {
            filter = f
            UserDefaults.standard.set(raw, forKey: "filter")
        }
        if let v = cloud.bool(forKey: "muted") {
            muted = v
            UserDefaults.standard.set(v, forKey: "muted")
        }
        if let v = cloud.bool(forKey: "hapticsEnabled") {
            hapticsEnabled = v
            UserDefaults.standard.set(v, forKey: "hapticsEnabled")
        }
        if let v = cloud.string(forKey: "paletteId") {
            globalPaletteId = v
            UserDefaults.standard.set(v, forKey: "paletteId")
        }
        func pullFloat(_ key: String, _ assign: (Float) -> Void) {
            if let v = cloud.float(forKey: key) {
                assign(v)
                UserDefaults.standard.set(v, forKey: key)
            }
        }
        pullFloat("scanlineIntensity") { scanlineIntensity = $0 }
        pullFloat("crtMask") { crtMask = $0 }
        pullFloat("ntscSaturation") { ntscSaturation = $0 }
        pullFloat("ntscSharpness") { ntscSharpness = $0 }
        pullFloat("ntscTint") { ntscTint = $0 }
        pullFloat("ntscPhase") { ntscPhase = $0 }
        // Clear the guard, then apply the merged settings to a running game ONCE
        // (the per-property `didSet`s skipped their own re-apply above).
        isApplyingCloud = false
        applyDisplaySettings()
    }

    // MARK: - Save states

    func saveSlot(_ slot: Int) {
        guard let emulator, let sha = currentEntry?.sha else { return }
        let blob = emulator.saveState()
        let frame = emulator.frame()
        let thumbnail = emulator.snapshotPNG()
        do {
            try saveStates.write(blob, sha: sha, slot: slot, frame: frame, thumbnailPNG: thumbnail)
        } catch {
            // Say so, and do not mirror a slot whose write failed to iCloud
            // (v3.6.0 review: the failure was swallowed and the upload ran).
            errorMessage = "The state could not be saved: \(error.localizedDescription)"
            return
        }
        // Mirror to iCloud in the background (no-op when sync is off / unavailable).
        cloudSaveStates.upload(sha: sha, slot: slot)
    }

    func loadSlot(_ slot: Int) {
        // RetroAchievements hardcore mode forbids loading save-states (it would
        // invalidate a hardcore run). Refuse and explain, matching the desktop rule.
        // v3.8.3: asked of the bridge, as the menus do. The switch may be on and hardcore
        // not in force: a login that came during a movie waits for the next power-on.
        if emulator?.raHardcore() == true {
            errorMessage = "Loading save-states is disabled in RetroAchievements hardcore mode."
            return
        }
        guard let emulator, let sha = currentEntry?.sha,
              let data = saveStates.read(sha: sha, slot: slot) else { return }
        do {
            try emulator.loadState(data)
            // A state has the setting it was made with (v3.8.2).
            showFourScreens(emulator)
        } catch {
            errorMessage = "Load state failed: \(error.localizedDescription)"
        }
    }

    func deleteSlot(_ slot: Int) {
        guard let sha = currentEntry?.sha else { return }
        saveStates.clear(sha: sha, slot: slot)
        // Remove the cloud record too (best-effort; no-op when sync is off).
        cloudSaveStates.delete(sha: sha, slot: slot)
    }

    func slots() -> [SaveSlot] {
        guard let sha = currentEntry?.sha else { return [] }
        return saveStates.slots(for: sha)
    }

    /// Quick-save / quick-load map to slot 1 (the desktop F1/F4 analogue).
    func quickSave() { saveSlot(SaveStateManager.quickSlot) }
    func quickLoad() { loadSlot(SaveStateManager.quickSlot) }

    // MARK: - App lifecycle (foreground/background + in-game-menu pause)

    /// Whether the scene is foreground-active and whether an in-game menu/sheet is
    /// holding the emulator paused. Tracked separately so neither clobbers the other
    /// (e.g. foregrounding with a sheet still open must NOT resume emulation).
    private var sceneActive = true
    private var menuPaused = false
    /// Sticky while an audio interruption (call/Siri) or a silencing route change is
    /// in effect; cleared by the matching "resume" event or by a fresh foreground.
    private var audioInterrupted = false
    // MARK: - Battery saves (v2.7.4, frontend audit MOB-05)

    /// The running game's battery save, or nil without a battery.
    private var battery: BatterySaver?
    /// Compares the save RAM once a second and writes it on a change.
    private var batteryTimer: Timer?

    /// v3.2.0 -- an FDS disk's saved image, `Application Support/RustyNES/
    /// fds-saves/<identity>.fds.sav` (the desktop's layout). FDS games save to
    /// the disk itself, so the whole image is the save. Keyed by the PRISTINE
    /// disk's identity and booted through `bootSavedDisk`, which keeps it; the
    /// first v3.2.0 draft loaded the saved file as the ROM, which changed the
    /// game's identity at its first disk write.
    static func fdsSaveUrl(forSha sha: String) -> URL {
        let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        return base.appendingPathComponent("RustyNES/fds-saves/\(sha).fds.sav")
    }

    /// Boot the saved disk copy for `sha`, if there is one; keep the pristine
    /// disk on any failure, and return words for the player.
    ///
    /// v3.8.2: a save that is there and cannot be read is not the same as none.
    /// The game's first disk write would replace it, so it is never written, and
    /// the returned text says so. A damaged one is copied first, since the game's
    /// next write replaces it; when no copy can be made it is not written either.
    private func bootSavedDiskIfAny(_ core: EmulatorCore, sha: String) -> String? {
        let url = AppModel.fdsSaveUrl(forSha: sha)
        fdsSaver.setKeepOut(sha, false)
        guard FileManager.default.fileExists(atPath: url.path) else { return nil }
        let saved: Data
        do {
            // As on Android: no disk image comes near it.
            let size = try url.resourceValues(forKeys: [.fileSizeKey]).fileSize ?? 0
            guard size <= 16 * 1024 * 1024 else { throw CocoaError(.fileReadTooLarge) }
            saved = try Data(contentsOf: url)
        } catch {
            NSLog("%@", "RustyNES: the disk save cannot be read, and will not be written: \(error)")
            fdsSaver.setKeepOut(sha, true)
            return "The disk save could not be read. It was left untouched and this session will not be saved."
        }
        do {
            try core.bootSavedDisk(saved)
        } catch {
            NSLog("%@", "RustyNES: saved FDS disk not used: \(error)")
            let start = "The disk save is damaged; the game starts from the original disk"
            do {
                try FdsDiskSaver.setAside(saved, of: url)
                return "\(start) (a copy is kept beside it)."
            } catch {
                NSLog("%@", "RustyNES: no copy of the damaged disk save: \(error)")
                fdsSaver.setKeepOut(sha, true)
                return "\(start). No copy could be kept, so it was left untouched and this session will not be saved."
            }
        }
        return nil
    }

    /// v3.8.2 (`T-MIRRORING-SETTING-HOSTS`): the loaded game's four-screen switch,
    /// nil when the game takes none. A game's own setting, kept as a list of ROM
    /// identities: `GameOverrides` holds display settings only, and this changes
    /// what the console does.
    @Published private(set) var fourScreens: Bool?
    private static let fourScreenGamesKey = "fourScreenGames"

    private func loadFourScreens(_ core: EmulatorCore, sha: String) {
        let games = UserDefaults.standard.stringArray(forKey: Self.fourScreenGamesKey) ?? []
        if games.contains(sha) { _ = core.setFourScreens(true) }
        showFourScreens(core)
    }

    /// v3.8.4: the setting goes with the game's key, whichever try moves that. Done twice it
    /// changes nothing.
    private func moveFourScreens(from legacy: String, to identity: String) {
        var games = UserDefaults.standard.stringArray(forKey: Self.fourScreenGamesKey) ?? []
        guard games.contains(legacy) else { return }
        games.removeAll { $0 == legacy || $0 == identity }
        games.append(identity)
        UserDefaults.standard.set(games, forKey: Self.fourScreenGamesKey)
    }

    private func showFourScreens(_ core: EmulatorCore) {
        fourScreens = core.fourScreensAvailable ? core.fourScreens : nil
    }

    /// Read the switch off the console again, as the settings open: a movie's start
    /// brings the setting it was made with, as a save state does.
    func refreshFourScreens() {
        if let core = emulator { showFourScreens(core) }
    }

    /// Refused, and nothing changes, while a movie or netplay has the console.
    func setFourScreens(_ on: Bool) {
        guard let core = emulator, let sha = currentEntry?.sha, core.setFourScreens(on) else { return }
        var games = UserDefaults.standard.stringArray(forKey: Self.fourScreenGamesKey) ?? []
        games.removeAll { $0 == sha }
        if on { games.append(sha) }
        UserDefaults.standard.set(games, forKey: Self.fourScreenGamesKey)
        showFourScreens(core)
    }

    /// v3.6.0 (`T-IOS-FDS-PERIODIC`): the FDS disk writer (off the main actor,
    /// retrying a failed write) and its once-a-second tick.
    private let fdsSaver = FdsDiskSaver()
    private var fdsTimer: Timer?

    /// Write the running disk if the game changed it (or its last write failed),
    /// durably (`DurableWrite`). `wait` false is the periodic tick; the session
    /// endings (backgrounding, a game switch, closing) wait for it.
    ///
    /// The dirty flag is cleared BEFORE the image is copied: the three bridge
    /// calls are separately locked and the emulation thread keeps running, so
    /// clearing after the write discarded a disk write that landed in between
    /// (Cursor on #605, for Android; the same shape here). A write after the
    /// clear sets the flag again; a failed file write is retried (`FdsDiskSaver`).
    ///
    /// v3.8.2 (`T-FDS-REFUSAL-REPORT`): a write of the game's that is not in the
    /// image is logged, as the other platforms do; `closing` when the game goes
    /// with this call, so that one it leaves half done counts as lost too.
    private func flushFdsDiskIfDirty(wait: Bool = true, closing: Bool = false) {
        guard let core = emulator, let sha = currentEntry?.sha else { return }
        if let why = core.diskSaveRefusal(closing: closing) {
            NSLog("%@", "RustyNES: the last FDS disk write was not saved: \(why)")
            saveReports?.said(String(
                format: String(localized: "The game's last write to its disk was not kept: %@"), why
            ))
        }
        fdsSaver.flush(
            core, sha: sha, to: AppModel.fdsSaveUrl(forSha: sha), wait: wait,
            onWritten: { [saveReports] in saveReports?.wrote(.disk, error: $0) }
        )
    }

    /// v3.6.0 (`T-IOS-FDS-PERIODIC`): check the running disk once a second, as
    /// Android does (#605's review), so a process killed between lifecycle
    /// events keeps the game's disk writes. Until v3.6.0 iOS wrote the disk only
    /// on backgrounding and game switches, and the 1 s timer existed only for
    /// battery cartridges. Cheap for a cartridge: `diskIsDirty` is one bridge
    /// call that answers false.
    private func startFdsPoll() {
        fdsTimer?.invalidate()
        fdsTimer = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
            Task { @MainActor in
                self?.flushFdsDiskIfDirty(wait: false)
            }
        }
    }

    /// Bind `core`'s battery RAM to its `.sav` and load it. Returns a message
    /// when an existing save could not be used (that session is then not saved,
    /// so the file is never overwritten).
    private func attachBattery(core: EmulatorCore, sha: String, reports: SaveReports) -> String? {
        battery = nil
        batteryTimer?.invalidate()
        batteryTimer = nil
        guard core.hasBattery else { return nil }
        let url = BatterySaver.url(forSha: sha)
        let saver = BatterySaver(
            url: url,
            storeShared: core.storeMainUnit,
            onWritten: { reports.wrote(.battery, error: $0) },
            onShared: { reports.sharedWrote($0) }
        )
        var notice: String?
        var usable = true
        // v3.8.3: a save that an earlier version made longer is copied first.
        core.keepLongerSave(url.path)
        // v3.4.0: the bridge names the sizes the cartridge takes (a board
        // whose save grew still loads its earlier file).
        switch saver.read(expected: core.batteryRam().count, accepts: { core.acceptsBatteryRamLen($0) }) {
        case .found(let data):
            do {
                try core.loadBatteryRam(data)
            } catch {
                saver.disable()
                usable = false
                notice = "Battery save not loaded: \(error.localizedDescription)"
            }
        case .unusable(let reason):
            usable = false
            notice = reason
        case .none:
            break
        }
        // v3.8.3: a Datach game finds what the adapter holds; the game before has stored its
        // own by now (`flushBatteryNow`).
        if usable { notice = core.openMainUnit(url.path) }
        saver.baseline(core.batteryRam())
        battery = saver
        batteryTimer = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] _ in
            Task { @MainActor in
                guard let self, let core = self.emulator, let saver = self.battery else { return }
                saver.flushLater(core.batteryRam())
            }
        }
        return notice
    }

    /// Write all that the app keeps of the running game now, and wait for it; the game goes on
    /// (v3.8.4). Returns what is not in its file and why, or nil. A session that does not save
    /// at all has nothing that failed: the player was told when it began.
    private func unsavedProgress() -> String? {
        guard let core = emulator, let reports = saveReports else { return nil }
        // The caller asks the player, so the reports do not tell the same beside it.
        reports.quietly {
            flushFdsDiskIfDirty(wait: true)
            battery?.flushNow(core.batteryRam())
            ra.saveProgress()
        }
        return reports.trouble
    }

    /// Write the running game's saves now, and wait for them, because the game goes
    /// away with this call: a disk write it leaves half done counts as lost. While
    /// it goes on (the app in the background), `flushBatteryInBackground`.
    private func flushBatteryNow() {
        saveReports?.ending()
        flushFdsDiskIfDirty(closing: true)
        guard let saver = battery, let core = emulator else { return }
        saver.flushNow(core.batteryRam())
    }

    /// Write the battery save as the app backgrounds, inside a background task so
    /// iOS does not suspend the process mid-write (the IOS-04 pattern). The write
    /// is a few KiB, so it runs synchronously within the task rather than handing
    /// a mutable task id across threads.
    private func flushBatteryInBackground() {
        guard let core = emulator else { return }
        do {
            // Whatever the flags say (v3.8.3). The once-a-second write clears the dirty
            // flag BEFORE it is done, so with one on its way the disk looks stored; the
            // app was then suspended in the middle of it. `flush` waits for that one,
            // and does nothing for a game without a disk.
            let task = BackgroundTask(name: "RustyNES FDS save")
            defer { task.end() }
            flushFdsDiskIfDirty(wait: true)
        }
        do {
            // An app in the background is often ended without another word, and what the
            // achievements have counted was only written when the game was closed.
            let task = BackgroundTask(name: "RustyNES achievement progress")
            defer { task.end() }
            ra.saveProgress()
        }
        guard let saver = battery else { return }
        let task = BackgroundTask(name: "RustyNES battery save")
        defer { task.end() }
        saver.flushNow(core.batteryRam())
    }

    /// Whether the device is hot enough to shed optional GPU work (IOS-11).
    private var thermallyConstrained = false

    /// Re-read the thermal state and re-apply the display settings on a change.
    private func updateThermalState() {
        let state = ProcessInfo.processInfo.thermalState
        let constrained = state == .serious || state == .critical
        guard constrained != thermallyConstrained else { return }
        thermallyConstrained = constrained
        // Only the filter: `applyDisplaySettings` also re-reads the palette and
        // HD pack from disk, which a hot device should be spared.
        applyFilter()
    }

    /// Apply the effective video filter (v2.7.4, IOS-11): while the device is
    /// hot, drop the shader passes -- the one expensive, optional GPU work --
    /// until it cools. The chosen filter is untouched and comes back on its own.
    private func applyFilter() {
        guard let emulator else { return }
        if thermallyConstrained {
            emulator.setFilter(.none)
        } else {
            let e = effectiveDisplay()
            emulator.setFilter(e.filter, p0: e.params.0, p1: e.params.1, p2: e.params.2, p3: e.params.3)
        }
    }

    /// Sticky after the audio route went away (headphones unplugged). v2.7.4: its
    /// own flag, cleared on the next menu close as well as on a fresh foreground,
    /// so the player can resume without leaving the app.
    private var routePaused = false

    func handleScenePhase(_ active: Bool) {
        sceneActive = active
        // v2.7.4 (MOB-05): write the battery save as the app leaves the foreground,
        // inside a background task so iOS lets the write finish.
        if !active { flushBatteryInBackground() }
        // A fresh foreground clears any stale audio gate: a route change (e.g.
        // headphones unplugged) pauses without ever emitting a "resume" event, so
        // without this the emulator could stay wedged after returning to the app.
        if active {
            audioInterrupted = false
            routePaused = false
        }
        applyRunState()
    }

    /// Pause/resume the emulator for an in-game menu (Settings / Save States), so it
    /// doesn't keep running (losing progress / playing audio) behind the sheet.
    func setMenuPaused(_ paused: Bool) {
        menuPaused = paused
        // Closing a menu is the player saying "carry on": it also clears a pause
        // left by an unplugged headset (v2.7.4).
        if !paused { routePaused = false }
        applyRunState()
    }

    /// Resume only when the scene is active AND no menu is open AND no audio
    /// interruption is in effect; otherwise pause. (We deliberately declare NO
    /// background-audio mode, so backgrounding pauses.)
    private func applyRunState() {
        let isRunning = sceneActive && !menuPaused && !audioInterrupted && !routePaused
        UIApplication.shared.isIdleTimerDisabled = isRunning
        if isRunning {
            emulator?.resume()
        } else {
            emulator?.pause()
        }
    }
}

/// The Famicom Disk System BIOS the user chose (v2.9.7 "Tandem", plan item 6).
///
/// FDS disks boot only with `disksys.rom`, an 8 KiB Nintendo BIOS the app never
/// ships. The first disk that fails with `MobileError.missingFdsBios` asks for it
/// once; the copy kept here serves every later disk. The bridge re-checks the size.
enum FdsBiosStore {
    /// The exact size of the FDS BIOS.
    static let size = 8 * 1024

    private static var url: URL {
        let base = FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0]
        return base.appendingPathComponent("RustyNES/fds/disksys.rom")
    }

    /// The stored BIOS, or nil when none was chosen (or it is not 8 KiB).
    static func load() -> Data? {
        guard let data = try? Data(contentsOf: url), data.count == size else { return nil }
        return data
    }

    /// Store `data` as the BIOS; false (nothing stored) unless it is 8 KiB.
    static func save(_ data: Data) -> Bool {
        guard data.count == size else { return false }
        do {
            try FileManager.default.createDirectory(
                at: url.deletingLastPathComponent(), withIntermediateDirectories: true
            )
            try DurableWrite.write(data, to: url)
            return true
        } catch {
            return false
        }
    }
}
