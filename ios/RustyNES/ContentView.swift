//
//  ContentView.swift
//
//  Top-level navigation: the library (when no game is running) and the player
//  (when one is). Mirrors the Android adaptive shell — a library grid as the idle
//  screen, and the game view when a ROM is loaded.
//

import SwiftUI
import UniformTypeIdentifiers

struct ContentView: View {
    @EnvironmentObject private var model: AppModel
    @State private var showingImporter = false
    @State private var showingSettings = false
    // First-run onboarding gate: set true by "Get Started" / "Skip", never shown
    // again once true (persisted in UserDefaults).
    @AppStorage("didOnboard") private var didOnboard = false

    var body: some View {
        Group {
            if model.emulator != nil {
                GameView()
            } else {
                LibraryScreen(
                    showingImporter: $showingImporter,
                    showingSettings: $showingSettings
                )
            }
        }
        // v2.9.7 "Tandem": the FDS BIOS picker, raised when a disk needs disksys.rom.
        // Attached to the Group's content rather than beside the ROM importer below:
        // two `.fileImporter`s on one view compete and only one presents.
        .background(
            Color.clear.fileImporter(
                isPresented: $model.needsFdsBios,
                allowedContentTypes: [.data],
                allowsMultipleSelection: false,
                onCompletion: { result in
                    switch result {
                    case .success(let urls):
                        if let url = urls.first { Task { await model.installFdsBios(from: url) } }
                    case .failure(let error):
                        model.errorMessage = error.localizedDescription
                    }
                },
                onCancellation: { model.cancelFdsBios() }
            )
        )
        // ROM import: .nes / .fds / .nsf plus zip archives (the same set the
        // Info.plist document types register). User-provided ROMs ONLY.
        .fileImporter(
            isPresented: $showingImporter,
            allowedContentTypes: importableTypes,
            allowsMultipleSelection: false
        ) { result in
            switch result {
            case .success(let urls):
                if let url = urls.first { Task { await model.importAndOpen(url) } }
            case .failure(let error):
                model.errorMessage = error.localizedDescription
            }
        }
        .sheet(isPresented: $showingSettings) {
            SettingsView()
        }
        // Presents the GameKit sign-in controller when Game Center requests it (v1.9.8),
        // available from the library and in-game alike.
        .background(GameCenterAuthHost(model: model.gameCenter))
        .fullScreenCover(isPresented: Binding(
            // Symmetric: presenting (true) means not-yet-onboarded; any dismissal
            // (false) marks onboarding done, so the cover can't re-present in a loop.
            get: { !didOnboard },
            set: { didOnboard = !$0 }
        )) {
            OnboardingView { didOnboard = true }
                // Completion is via Skip / Get Started, not an accidental swipe.
                .interactiveDismissDisabled()
        }
        // One alert multiplexes the error channel and the v2.0.5 non-blocking notice
        // channel (a succeeded op the host wants to caveat — currently a pre-Timebase
        // `.rnm` load warning). Two chained `.alert` modifiers on one view race —
        // SwiftUI presents only one and drops the loser — so we present a single alert
        // that prefers the error when both are queued, and on dismissal clears ONLY the
        // visible channel, so a still-queued warning re-presents on the next pass after
        // an error is dismissed (and a warning never reads as a failure).
        .alert(
            "RustyNES",
            isPresented: Binding(
                get: { model.unsaved != nil || model.errorMessage != nil || model.warningMessage != nil },
                set: { presented in
                    if !presented {
                        if model.unsaved != nil {
                            model.putUnsavedAway()
                        } else if model.errorMessage != nil {
                            model.errorMessage = nil
                        } else {
                            model.warningMessage = nil
                        }
                    }
                }
            ),
            actions: {
                if let game = model.unsaved {
                    Button("Close and lose the progress", role: .destructive) {
                        model.discardProgress(of: game)
                    }
                    Button("Keep playing", role: .cancel) {}
                } else {
                    Button("OK", role: .cancel) {}
                }
            },
            message: {
                if let game = model.unsaved {
                    Text(game.why + " " + String(
                        localized: "The game is still open. If you close it now, the new progress is lost."
                    ))
                } else {
                    Text(model.errorMessage ?? model.warningMessage ?? "")
                }
            }
        )
    }

    /// The importable UTTypes — ONLY the ROM / archive types, never `.data`
    /// (`public.data` would let the picker select any file and then fail at load).
    /// v2.9.7: the bridge loads FDS disks (with the BIOS prompt) and NSF / NSFe
    /// music as well as iNES / NES 2.0, so the picker offers all their extensions
    /// (+ `.zip`). The custom types are declared in Info.plist
    /// (UTImportedTypeDeclarations); resolve them by extension so the picker shows
    /// them even before the system fully indexes the declarations.
    private var importableTypes: [UTType] {
        var types: [UTType] = [.zip]
        for ext in ["nes", "fds", "qd", "nsf", "nsfe"] {
            if let t = UTType(filenameExtension: ext) { types.append(t) }
        }
        return types
    }
}

/// The library grid + the empty-state import prompt.
private struct LibraryScreen: View {
    @EnvironmentObject private var model: AppModel
    @Binding var showingImporter: Bool
    @Binding var showingSettings: Bool
    /// v3.7.0 (D24 row 1): bumped when a cover is fetched or removed, so the
    /// tiles re-read the cache.
    @State private var artVersion = 0

    private let columns = [GridItem(.adaptive(minimum: 140), spacing: 16)]

    var body: some View {
        NavigationStack {
            Group {
                if model.library.entries.isEmpty {
                    emptyState
                } else {
                    ScrollView {
                        LazyVGrid(columns: columns, spacing: 16) {
                            ForEach(model.library.entries) { entry in
                                LibraryCell(entry: entry, artVersion: artVersion)
                                    .onTapGesture { Task { await model.openGame(entry) } }
                                    // One VoiceOver element per tile (the placeholder art
                                    // is decorative), activatable to open the game.
                                    .accessibilityElement(children: .combine)
                                    .accessibilityAddTraits(.isButton)
                                    .accessibilityHint(Text("Opens this game"))
                                    .contextMenu {
                                        Button(entry.favorite ? "Unfavorite" : "Favorite") {
                                            model.library.toggleFavorite(entry.sha)
                                        }
                                        // v3.7.0 (D24 row 1): fetched only on request.
                                        Button("Find box art") {
                                            Task {
                                                let found = await BoxArt.fetch(displayName: entry.name, sha: entry.sha)
                                                if found {
                                                    artVersion += 1
                                                } else {
                                                    model.errorMessage = String(localized: "No box art found for this game.")
                                                }
                                            }
                                        }
                                        Button("Remove", role: .destructive) {
                                            BoxArt.remove(sha: entry.sha)
                                            model.library.remove(entry.sha)
                                        }
                                    }
                            }
                        }
                        .padding()
                    }
                }
            }
            .navigationTitle("RustyNES")
            .toolbar {
                ToolbarItem(placement: .topBarTrailing) {
                    Button { showingImporter = true } label: {
                        Image(systemName: "plus")
                    }
                    .accessibilityLabel("Import ROM")
                }
                ToolbarItem(placement: .topBarLeading) {
                    Button { showingSettings = true } label: {
                        Image(systemName: "gearshape")
                    }
                    .accessibilityLabel("Settings")
                }
            }
        }
    }

    private var emptyState: some View {
        VStack(spacing: 16) {
            Image(systemName: "gamecontroller")
                .font(.system(size: 56))
                .foregroundStyle(.secondary)
            Text("No games yet")
                .font(.title2.bold())
            Text("Import a .nes ROM you own from Files to start playing.")
                .font(.body)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
                .padding(.horizontal, 40)
            Button("Import ROM") { showingImporter = true }
                .buttonStyle(.borderedProminent)
        }
    }
}

/// One library tile: the cached box art (v3.7.0, BoxArt.swift) or the placeholder,
/// and the name.
private struct LibraryCell: View {
    let entry: LibraryEntry
    /// Read only to re-render after a fetch (see `LibraryScreen.artVersion`).
    let artVersion: Int

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            ZStack {
                RoundedRectangle(cornerRadius: 10)
                    .fill(Color.secondary.opacity(0.18))
                    .aspectRatio(1.0, contentMode: .fit)
                if let art = BoxArt.cachedImage(forSha: entry.sha) {
                    Image(uiImage: art)
                        .resizable()
                        .aspectRatio(contentMode: .fit)
                        .clipShape(RoundedRectangle(cornerRadius: 10))
                        .accessibilityHidden(true)
                } else {
                    Image(systemName: "tv")
                        .font(.system(size: 34))
                        .foregroundStyle(.secondary)
                        .accessibilityHidden(true)
                }
                if entry.favorite {
                    VStack {
                        HStack {
                            Spacer()
                            Image(systemName: "star.fill")
                                .foregroundStyle(.yellow)
                                .padding(8)
                                .accessibilityLabel("Favorite")
                        }
                        Spacer()
                    }
                }
            }
            Text(entry.name)
                .font(.subheadline)
                .lineLimit(1)
            if entry.mapper >= 0 {
                Text("Mapper \(entry.mapper) - \(entry.region)")
                    .font(.caption2)
                    .foregroundStyle(.secondary)
            }
        }
    }
}
