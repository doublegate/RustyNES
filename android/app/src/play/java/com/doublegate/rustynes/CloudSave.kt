// PLAY-FLAVOR SOURCE SET (v2.0.1, ADR 0025). The real Play-Games-Snapshots-backed
// `CloudSaveManager` (+ the `play` `SaveConflict`, which carries the SDK resolution
// Snapshot). The `foss` twin in `src/foss/.../CloudSave.kt` is a no-op with the same
// public surface and a Snapshot-free `SaveConflict`, so the FOSS artifact links no
// `com.google.android.gms.games.*`.
package com.doublegate.rustynes

import android.util.Log
import com.google.android.gms.games.SnapshotsClient
import com.google.android.gms.games.snapshot.Snapshot
import com.google.android.gms.games.snapshot.SnapshotMetadataChange

/**
 * Play Games Services v2 cloud-save sync (v1.8.8 "Atlas", Workstream D).
 *
 * Syncs the automatic state of each game (the SHA-256-keyed `states/<rom-sha256>/auto.rns`
 * blob written by [SaveStateStore]) to the cloud as a **PGS Snapshot**. The numbered slots
 * stay on the device.
 *
 * PREPPED BEHIND A DEFAULT-OFF FLAG. Nothing here touches the Snapshots SDK unless
 * [BuildConfig.PGS_ENABLED] is true AND the user is signed in to PGS
 * ([PlayGamesManager.isSignedIn]) AND the in-app "Cloud saves" toggle is on. With the
 * flag off, every method is a cheap no-op and local saves are untouched.
 *
 * The Snapshot's unique name is derived from the ROM-SHA ([snapshotName]); it is the same on
 * every device, so the same game's state resolves to the same Snapshot.
 *
 * ## The automatic slot (v3.8.3)
 * What may be sent, taken or replaced is decided by [CloudSync]; this class only carries it
 * out. A [Push] names the copy it may replace, and any other is left in the cloud.
 *
 * ## Conflict resolution
 * `open(...)` is called with `RESOLUTION_POLICY_MANUAL` (v3.8.3), so Play Games decides
 * nothing: two devices that both wrote while they were offline leave two copies, and it hands
 * over both. With "most recently modified", as before, it threw one away by its time stamp
 * before the app saw either. [settle] says what is done with the two; where that is
 * [Settle.ASK], the caller gets a [SaveConflict] and calls [resolveConflict] with the
 * player's answer, or [leaveConflict]. (v3.7.0, MOB-08: there is nothing to merge in two
 * save states with no common ancestor, so one of the two is the resolution.)
 *
 * Snapshot APIs are blocking Tasks; run [pushSlot]/[pullSlot] off the main thread
 * (the callers already use the SAF/background executor pattern).
 */

/** A divergent cloud-save conflict surfaced to the UI (Workstream D). The caller picks
 *  a side and the chosen bytes are committed back to resolve it. */
class SaveConflict internal constructor(
    /** The locally-modified copy's bytes (this device). */
    val localBytes: ByteArray,
    /** The server copy's bytes (another device / a prior sync). */
    val cloudBytes: ByteArray,
    /** The two as Play Games handed them over, still open. */
    internal val copies: TwoCopies<Snapshot>,
)

class CloudSaveManager(private val pgs: PlayGamesManager) {
    /** Whether cloud sync should run: the build flag, PGS sign-in, and the user toggle
     *  must all be true. The user toggle lives in [AppSettings.cloudSavesEnabled]. */
    fun isActive(settings: AppSettings): Boolean =
        BuildConfig.PGS_ENABLED && pgs.isSignedIn && settings.cloudSavesEnabled

    /**
     * The deterministic, cross-device Snapshot name for a game's automatic state.
     *
     * PGS Snapshot names must be 1..100 chars of [a-zA-Z0-9._-]. A SHA-256 hex (64
     * chars) + the slot + a fixed prefix stays well under 100 and is already in
     * the allowed character set, so it needs no further sanitizing.
     */
    private fun snapshotName(sha: String): String = "rns.$sha.${SaveStateStore.AUTO_SLOT}"

    /** Open the state of a game, as it is: what Play Games says, and never a choice of its own. */
    private fun open(client: SnapshotsClient, sha: String, create: Boolean, then: (Opened<Snapshot>) -> Unit) {
        client.open(snapshotName(sha), create, SnapshotsClient.RESOLUTION_POLICY_MANUAL)
            .addOnSuccessListener { then(opened(client, it)) }
            .addOnFailureListener {
                // Without [create], one that is not there comes back as this.
                if (create) Log.w("RustyNES", "Cloud open failed for $sha", it)
                then(Opened.None)
            }
    }

    private fun opened(client: SnapshotsClient, result: SnapshotsClient.DataOrConflict<Snapshot>): Opened<Snapshot> {
        val conflict = if (result.isConflict) result.conflict else null
        if (conflict == null) return result.data?.let { Opened.One(it) } ?: Opened.None
        return Opened.Two(PlayCopies(client, conflict))
    }

    /** `getSnapshot()` is the copy of the server, `getConflictingSnapshot()` this device's. */
    private inner class PlayCopies(
        private val client: SnapshotsClient,
        private val conflict: SnapshotsClient.SnapshotConflict,
    ) : TwoCopies<Snapshot> {
        override val server by lazy { read(conflict.snapshot) }
        override val mine by lazy { read(conflict.conflictingSnapshot) }

        override fun keep(mine: Boolean, then: (Opened<Snapshot>) -> Unit) {
            val kept = if (mine) conflict.conflictingSnapshot else conflict.snapshot
            client.resolveConflict(conflict.conflictId, kept)
                .addOnSuccessListener { then(opened(client, it)) }
                .addOnFailureListener {
                    Log.w("RustyNES", "a cloud conflict was not settled", it)
                    leave()
                    then(Opened.Unsettled)
                }
        }

        override fun leave() {
            close(client, conflict.snapshot)
            close(client, conflict.conflictingSnapshot)
        }
    }

    private fun read(snapshot: Snapshot): ByteArray? = runCatching { snapshot.snapshotContents.readFully() }
        .onFailure { Log.w("RustyNES", "a cloud copy is not readable", it) }
        .getOrNull()

    private fun close(client: SnapshotsClient, snapshot: Snapshot) {
        runCatching { client.discardAndClose(snapshot) }
    }

    private fun ask(two: Opened.Two<Snapshot>) = SaveConflict(
        // Neither is null: such a pair is left alone ([settle]).
        localBytes = two.copies.mine ?: ByteArray(0),
        cloudBytes = two.copies.server ?: ByteArray(0),
        copies = two.copies,
    )

    /**
     * Send the automatic state, while the app leaves the screen: the bytes of [push], and only
     * over a copy it names. Two copies are left as they are: the next opening of the game
     * settles them. [onDone] reports what became of it.
     */
    fun pushSlot(sha: String, settings: AppSettings, push: Push, onDone: (Sent) -> Unit) {
        val client = if (isActive(settings)) pgs.snapshotsClientOrNull() else null
        if (client == null || push.bytes.isEmpty()) { onDone(Sent.FAILED); return }
        open(client, sha, create = true) { opened ->
            when (opened) {
                is Opened.Two -> {
                    opened.copies.leave()
                    onDone(Sent.REFUSED)
                }
                Opened.None, Opened.Unsettled -> onDone(Sent.FAILED)
                is Opened.One -> {
                    val snapshot = opened.snapshot
                    // One that cannot be read is not known to be ours either.
                    val there = read(snapshot)
                    if (there == null || !push.mayReplace(there)) {
                        close(client, snapshot)
                        onDone(Sent.REFUSED)
                        return@open
                    }
                    if (!snapshot.snapshotContents.writeBytes(push.bytes)) {
                        // Committed now, the old content would count as this one.
                        close(client, snapshot)
                        onDone(Sent.FAILED)
                        return@open
                    }
                    client.commitAndClose(
                        snapshot,
                        SnapshotMetadataChange.Builder()
                            .setDescription("RustyNES save · slot ${SaveStateStore.AUTO_SLOT}")
                            .build(),
                    ).addOnSuccessListener { onDone(Sent.YES) }
                        .addOnFailureListener { onDone(Sent.FAILED) }
                }
            }
        }
    }

    /**
     * Fetch a cloud Snapshot (on opening a ROM). Nothing is written here (v3.8.3): whether it
     * takes the place of the local `.rns` is the player's to say. [past]: see [settle].
     */
    fun pullSlot(
        sha: String,
        settings: AppSettings,
        past: Collection<String>,
        onDone: (Pulled) -> Unit,
    ) {
        if (!isActive(settings)) { onDone(Pulled.Nothing); return }
        val client = pgs.snapshotsClientOrNull()
        if (client == null) { onDone(Pulled.Nothing); return }
        // create = false: a cloud save that is not there is just "nothing to do".
        open(client, sha, create = false) { opened ->
            settleAll(opened, past) {
                when (it) {
                    Opened.None -> onDone(Pulled.Nothing)
                    Opened.Unsettled -> onDone(Pulled.Unsettled)
                    is Opened.Two -> onDone(Pulled.Conflict(ask(it)))
                    is Opened.One -> {
                        val bytes = read(it.snapshot)
                        // Close the read-only open without committing a change.
                        close(client, it.snapshot)
                        onDone(
                            when {
                                bytes == null -> Pulled.Unsettled
                                bytes.isEmpty() -> Pulled.Nothing
                                else -> Pulled.Copy(bytes)
                            },
                        )
                    }
                }
            }
        }
    }

    /** v3.8.3: the [conflict] is not settled now: both copies stay, and it comes again with the
     *  next open. */
    fun leaveConflict(conflict: SaveConflict) = conflict.copies.leave()

    /**
     * Resolve a surfaced conflict by keeping the copy the user chose. If Play Games answers
     * with two copies once more, that is a new question and goes to [onConflict]; it is done
     * only when the copy that is kept in the end is the chosen one ([settleChoice]).
     *
     * Nothing is written on this device here: a copy gets there through the game ([CloudSync]).
     */
    fun resolveConflict(
        conflict: SaveConflict,
        keepLocal: Boolean,
        onConflict: (SaveConflict) -> Unit = {},
        onDone: (Chosen) -> Unit = {},
    ) {
        val client = pgs.snapshotsClientOrNull()
        if (!BuildConfig.PGS_ENABLED || !pgs.isSignedIn || client == null) {
            leaveConflict(conflict)
            onDone(Chosen.NOT_SETTLED)
            return
        }
        val chosen = if (keepLocal) conflict.localBytes else conflict.cloudBytes
        conflict.copies.keep(keepLocal) { opened ->
            settleChoice(opened, chosen, { kept -> read(kept).also { close(client, kept) } }) {
                when (it) {
                    is Opened.One -> onDone(Chosen.YES)
                    is Opened.Two -> {
                        onConflict(ask(it))
                        onDone(Chosen.NOT_SETTLED)
                    }
                    Opened.None, Opened.Unsettled -> onDone(Chosen.NOT_SETTLED)
                }
            }
        }
    }
}
