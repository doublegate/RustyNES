// PLAY-FLAVOR SOURCE SET (v2.0.1, ADR 0025). The real Play-Games-Snapshots-backed
// `CloudSaveManager` (+ the `play` `SaveConflict`, which carries the SDK resolution
// Snapshot). The `foss` twin in `src/foss/.../CloudSave.kt` is a no-op with the same
// public surface and a Snapshot-free `SaveConflict`, so the FOSS artifact links no
// `com.google.android.gms.games.*`.
package com.doublegate.rustynes

import android.content.Context
import android.util.Log
import com.google.android.gms.games.SnapshotsClient
import com.google.android.gms.games.snapshot.Snapshot
import com.google.android.gms.games.snapshot.SnapshotMetadataChange

/**
 * Play Games Services v2 cloud-save sync (v1.8.8 "Atlas", Workstream D).
 *
 * Syncs the existing per-ROM `.rns` save-states (the SHA-256-keyed
 * `states/<rom-sha256>/<slot>.rns` blobs written by [SaveStateStore]) to the cloud as
 * **PGS Snapshots**. The `.rns` format is platform-independent, so this also makes
 * desktop⇄Android save portability a first-class feature, not just a manual copy.
 *
 * PREPPED BEHIND A DEFAULT-OFF FLAG. Nothing here touches the Snapshots SDK unless
 * [BuildConfig.PGS_ENABLED] is true AND the user is signed in to PGS
 * ([PlayGamesManager.isSignedIn]) AND the in-app "Cloud saves" toggle is on. With the
 * flag off, every method is a cheap no-op and local saves are untouched.
 *
 * ## The cloud-save model (the PGS "independently-updatable units" best practice)
 * We do NOT sync one monolithic blob. Each (ROM-SHA, slot) pair is its own Snapshot —
 * the documented "divide saves into independently-updatable units" pattern — so a
 * save to one slot only uploads that slot, minimizing IO and conflict surface. The
 * Snapshot's unique name is derived deterministically from the ROM-SHA + slot
 * ([snapshotName]); it is the same on every device, so the same logical save resolves
 * to the same Snapshot.
 *
 * ## The automatic slot (v3.8.3)
 * What may be sent, taken or replaced is decided by [CloudSync]; this class only carries it
 * out. A [Push] names the copy it may replace, and any other is left in the cloud.
 *
 * ## Conflict resolution
 * `open(...)` is called with `RESOLUTION_POLICY_MOST_RECENTLY_MODIFIED`, so the common
 * case (no divergence, or one side strictly newer) resolves automatically to the most
 * recently modified copy — a sensible **last-write-wins** for a single user across
 * their own devices. On a true divergent conflict the SDK hands BOTH copies to us via
 * `DataOrConflict.getConflict()`; we surface that to the caller through [onConflict]
 * with a [SaveConflict] offering **keep-local** / **keep-cloud**, then call
 * `resolveConflict`. (v3.7.0, MOB-08: the "3-way merge UI" TODO is recorded as not
 * applicable: a save state is an opaque binary snapshot with no stored common
 * ancestor, so there is nothing to merge; keep-local / keep-cloud is the resolution.)
 *
 * Snapshot APIs are blocking Tasks; run [pushSlot]/[pullSlot] off the main thread
 * (the callers already use the SAF/background executor pattern).
 */

/** A divergent cloud-save conflict surfaced to the UI (Workstream D). The caller picks
 *  a side and the chosen bytes are committed back to resolve it. */
data class SaveConflict(
    val conflictId: String,
    val sha: String,
    val slot: String,
    /** The locally-modified copy's bytes (this device). */
    val localBytes: ByteArray,
    /** The server copy's bytes (another device / a prior sync). */
    val cloudBytes: ByteArray,
    /** The Snapshot the chosen bytes are written into + committed via `resolveConflict`. */
    internal val resolutionSnapshot: Snapshot,
)

class CloudSaveManager(
    context: Context,
    private val pgs: PlayGamesManager,
) {
    private val appContext = context.applicationContext

    /** Whether cloud sync should run: the build flag, PGS sign-in, and the user toggle
     *  must all be true. The user toggle lives in [AppSettings.cloudSavesEnabled]. */
    fun isActive(settings: AppSettings): Boolean =
        BuildConfig.PGS_ENABLED && pgs.isSignedIn && settings.cloudSavesEnabled

    /**
     * The deterministic, cross-device Snapshot name for a (ROM-SHA, slot) unit.
     *
     * PGS Snapshot names must be 1..100 chars of [a-zA-Z0-9._-]. A SHA-256 hex (64
     * chars) + the short slot + a fixed prefix stays well under 100 and is already in
     * the allowed character set, so it needs no further sanitizing. Same logical save
     * => same name on every device => the same Snapshot.
     */
    private fun snapshotName(sha: String, slot: String): String = "rns.$sha.$slot"

    /**
     * Push a local `.rns` slot to the cloud as its own Snapshot (one independently-
     * updatable unit). On a divergent conflict, [onConflict] is invoked with both
     * copies and resolution is deferred to the user's choice. No-op when inactive or
     * the local slot is empty. With a [push], its bytes are sent and not the slot's, and
     * only over the copy it names. [onDone] reports what became of it.
     */
    fun pushSlot(
        sha: String,
        slot: String,
        settings: AppSettings,
        push: Push? = null,
        onConflict: (SaveConflict) -> Unit = {},
        onDone: (Sent) -> Unit = {},
    ) {
        if (!isActive(settings)) { onDone(Sent.FAILED); return }
        val bytes = push?.bytes ?: SaveStateStore.load(appContext, sha, slot)
        if (bytes == null || bytes.isEmpty()) { onDone(Sent.FAILED); return }
        val client = pgs.snapshotsClientOrNull()
        if (client == null) { onDone(Sent.FAILED); return }
        client.open(snapshotName(sha, slot), true, SnapshotsClient.RESOLUTION_POLICY_MOST_RECENTLY_MODIFIED)
            .addOnSuccessListener { result ->
                if (result.isConflict) {
                    surfaceConflict(sha, slot, result.conflict, onConflict)
                    onDone(Sent.FAILED)
                    return@addOnSuccessListener
                }
                val snapshot = result.data ?: run { onDone(Sent.FAILED); return@addOnSuccessListener }
                if (push != null) {
                    // One that cannot be read is not known to be ours either.
                    val there = runCatching { snapshot.snapshotContents.readFully() }
                        .onFailure { Log.w("RustyNES", "Cloud copy of $sha/$slot not readable", it) }
                        .getOrNull()
                    if (there == null || !push.mayReplace(there)) {
                        runCatching { client.discardAndClose(snapshot) }
                        onDone(if (there == null) Sent.FAILED else Sent.REFUSED)
                        return@addOnSuccessListener
                    }
                }
                snapshot.snapshotContents.writeBytes(bytes)
                client.commitAndClose(
                    snapshot,
                    SnapshotMetadataChange.Builder()
                        .setDescription("RustyNES save · slot $slot")
                        .build(),
                ).addOnSuccessListener { onDone(Sent.YES) }
                    .addOnFailureListener { onDone(Sent.FAILED) }
            }
            .addOnFailureListener {
                Log.w("RustyNES", "Cloud push failed for $sha/$slot", it)
                onDone(Sent.FAILED)
            }
    }

    /**
     * Fetch a cloud Snapshot (e.g. on first open of a ROM on a new device). On a
     * divergent conflict, [onConflict] is invoked. [onDone] gets a non-empty cloud copy,
     * or null. Nothing is written here (v3.8.3): whether it may take the place of the local
     * `.rns` is only known once it is compared. No-op when inactive.
     */
    fun pullSlot(
        sha: String,
        slot: String,
        settings: AppSettings,
        onConflict: (SaveConflict) -> Unit = {},
        onDone: (ByteArray?) -> Unit = {},
    ) {
        if (!isActive(settings)) { onDone(null); return }
        val client = pgs.snapshotsClientOrNull()
        if (client == null) { onDone(null); return }
        // createIfMissing=false: pulling a non-existent cloud save is just "nothing to do".
        client.open(snapshotName(sha, slot), false, SnapshotsClient.RESOLUTION_POLICY_MOST_RECENTLY_MODIFIED)
            .addOnSuccessListener { result ->
                if (result.isConflict) {
                    surfaceConflict(sha, slot, result.conflict, onConflict)
                    onDone(null)
                    return@addOnSuccessListener
                }
                val snapshot = result.data ?: run { onDone(null); return@addOnSuccessListener }
                val bytes = runCatching { snapshot.snapshotContents.readFully() }.getOrNull()
                // Close the read-only open without committing a change.
                runCatching { client.discardAndClose(snapshot) }
                if (bytes != null && bytes.isNotEmpty()) {
                    onDone(bytes)
                } else {
                    onDone(null)
                }
            }
            .addOnFailureListener {
                // A missing snapshot surfaces as a failure here; that is benign (no cloud copy yet).
                onDone(null)
            }
    }

    /** Map an SDK SnapshotConflict to our [SaveConflict] and hand it to the UI.
     *  `getSnapshot()` is the server copy, `getConflictingSnapshot()` is this device's
     *  local copy; the server snapshot doubles as the handle we write the chosen bytes
     *  into and commit via `resolveConflict`. */
    private fun surfaceConflict(
        sha: String,
        slot: String,
        conflict: SnapshotsClient.SnapshotConflict?,
        onConflict: (SaveConflict) -> Unit,
    ) {
        if (conflict == null) return
        val serverSnapshot = conflict.snapshot
        val server = runCatching { serverSnapshot.snapshotContents.readFully() }.getOrNull() ?: ByteArray(0)
        val local = runCatching { conflict.conflictingSnapshot.snapshotContents.readFully() }.getOrNull() ?: ByteArray(0)
        onConflict(
            SaveConflict(
                conflictId = conflict.conflictId,
                sha = sha,
                slot = slot,
                localBytes = local,
                cloudBytes = server,
                resolutionSnapshot = serverSnapshot,
            ),
        )
    }

    /** v3.8.3: the [conflict] is not settled now; it comes again with the next open. */
    fun leaveConflict(conflict: SaveConflict) {
        val client = pgs.snapshotsClientOrNull() ?: return
        runCatching { client.discardAndClose(conflict.resolutionSnapshot) }
    }

    /**
     * Resolve a surfaced conflict by committing the user's chosen bytes (keep-local or
     * keep-cloud). The chosen bytes are written into the SDK-provided resolution
     * Snapshot and committed against the conflict id. Also writes the choice locally so
     * the device's `.rns` matches what was kept, except for the automatic slot (v3.8.3):
     * the running game's own state is newer than the copy in the conflict, and a copy from
     * the cloud gets there through the game ([CloudSync]).
     */
    fun resolveConflict(conflict: SaveConflict, keepLocal: Boolean, onDone: (Boolean) -> Unit = {}) {
        if (!BuildConfig.PGS_ENABLED || !pgs.isSignedIn) { onDone(false); return }
        val client = pgs.snapshotsClientOrNull()
        if (client == null) { onDone(false); return }
        val chosen = if (keepLocal) conflict.localBytes else conflict.cloudBytes
        conflict.resolutionSnapshot.snapshotContents.writeBytes(chosen)
        client.resolveConflict(conflict.conflictId, conflict.resolutionSnapshot)
            .addOnSuccessListener {
                if (conflict.slot != SaveStateStore.AUTO_SLOT) {
                    SaveStateStore.save(appContext, conflict.sha, conflict.slot, chosen)
                }
                onDone(true)
            }
            .addOnFailureListener { onDone(false) }
    }
}
