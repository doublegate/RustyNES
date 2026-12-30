// SPDX-License-Identifier: GPL-3.0-or-later
package com.doublegate.rustynes

import uniffi.rustynes_mobile.NesControllerInterface

/*
 * v3.8.3: the automatic state of one game in the cloud, from the opening of the game to its
 * end. `docs/android.md` ("The automatic state in the cloud") has the states, every event in
 * every state, and the reasons; `CloudSyncTest` reads that table and holds this file to it.
 *
 * Three rules carry all of it:
 *
 * - A copy of another device never gets into the game by itself. The answer of the cloud
 *   comes when the game already runs, and which of two copies is wanted is the player's to
 *   say.
 * - Nothing in the cloud is replaced that this device has not sent, taken or been told to
 *   replace. That is checked where the copy is written ([Push.mayReplace]), so that it holds
 *   whatever was missed before.
 * - What this device sends is its own from before it leaves, so nobody has to wait for the
 *   outcome to know it again.
 */

/** Where this device stands with the cloud's copy of the game that is open. */
internal enum class CloudState {
    /** Nothing is open between the two; this device's state is sent. */
    FREE,

    /** The game was opened and the cloud has been asked for its copy. */
    ASKING,

    /** The cloud has a copy that is not this device's: none is sent over it. */
    HELD,
}

internal enum class CloudEvent {
    ASK,
    NOTHING_NEW,
    ANOTHER,
    SETTLED,
}

/** The state after [event], or null when it changes nothing, as one that comes too late. */
internal fun CloudState.after(event: CloudEvent): CloudState? = when (event) {
    CloudEvent.ASK -> CloudState.ASKING.takeIf { this == CloudState.FREE }
    CloudEvent.NOTHING_NEW -> CloudState.FREE.takeIf { this == CloudState.ASKING }
    CloudEvent.ANOTHER -> CloudState.HELD.takeIf { this != CloudState.HELD }
    CloudEvent.SETTLED -> CloudState.FREE.takeIf { this == CloudState.HELD }
}

/** This device's files of the game. */
internal interface CloudFiles {
    /**
     * The hashes of the copies that are this device's own: sent, taken, or given up by the
     * player for its own. Kept across openings. Only [addOurs] changes it.
     */
    val ours: List<String>

    /** Remember [hash]; whether it is on the drive when this returns. */
    fun addOurs(hash: String): Boolean

    /** The automatic slot. */
    fun slot(): ByteArray?

    /** Write save, disk and automatic state of this moment; whether all of them reached
     *  their files. */
    fun store(): Boolean
}

/** What to send: [bytes], and only over a copy whose hash is one of [over], or over none. */
class Push(internal val bytes: ByteArray, private val over: List<String>) {
    /** Whether the copy that is [there] may be replaced. Empty: there is none. */
    internal fun mayReplace(there: ByteArray): Boolean = there.isEmpty() || sha256Hex(there) in over
}

/** What became of a push. */
enum class Sent {
    /** The cloud has it. */
    YES,

    /** The cloud has a copy that is not this device's, or two, and still has them. */
    REFUSED,

    /** It did not arrive, as far as is known. */
    FAILED,
}

/**
 * The cloud and one opening of a game, whose console is [ctrl]. Calls come from the main
 * thread and, for [arrived] and [take], from one that may block.
 */
internal class CloudSync(private val ctrl: NesControllerInterface, private val files: CloudFiles) {
    @Volatile
    var state = CloudState.FREE
        private set

    private var sending = false
    private var again = false

    @Volatile
    private var ended = false

    /**
     * The game was closed or another opening took its place. The files are the next one's from
     * here on: nothing more is sent, asked or written down.
     */
    @Synchronized
    fun end() {
        ended = true
    }

    @Synchronized
    private fun on(event: CloudEvent): Boolean {
        if (ended) return false
        state = state.after(event) ?: return false
        return true
    }

    /** The cloud is asked for its copy; false when it has been already. */
    fun ask(): Boolean = on(CloudEvent.ASK)

    /** The hashes of the copies that this device is past ([settle]). */
    fun past(): List<String> =
        // The slot as well: v3.8.2 sent its content and remembered nothing.
        files.ours + listOfNotNull(files.slot()?.let(::sha256Hex))

    /** The cloud has two copies, or one that cannot be read; whether that is news. */
    fun conflict(): Boolean = on(CloudEvent.ANOTHER)

    /**
     * The answer: the cloud's copy, or null when there is none or it could not be had. Whether
     * the player is to be asked which copy to keep. The game is not touched.
     */
    @Synchronized
    fun arrived(copy: ByteArray?): Boolean {
        val known = copy == null || sha256Hex(copy) in past()
        if (!known) return on(CloudEvent.ANOTHER)
        if (on(CloudEvent.NOTHING_NEW) && copy != null) files.addOurs(sha256Hex(copy))
        return false
    }

    /**
     * The player has chosen the cloud's [copy]: into the game, and into this device's files.
     * Only then is it settled. What became of it, or null when there is no such question.
     */
    fun take(copy: ByteArray): AutoResume? {
        if (ended || state != CloudState.HELD) return null
        val resumed = loadCloudState(ctrl, copy)
        if (resumed != AutoResume.LOAD) return resumed
        if (!runCatching { files.store() }.getOrDefault(false)) return AutoResume.NOT_STORED
        if (!files.addOurs(sha256Hex(copy))) return AutoResume.NOT_STORED
        on(CloudEvent.SETTLED)
        return AutoResume.LOAD
    }

    /**
     * The player has chosen this device's: [copy], which the cloud has, may be replaced. False
     * if that could not be noted: then nothing is sent, and the question has to come again.
     * True as well when no question is open here any more: there is nothing to tell.
     */
    @Synchronized
    fun keepMine(copy: ByteArray): Boolean {
        if (ended || state != CloudState.HELD) return true
        if (!files.addOurs(sha256Hex(copy))) return false
        on(CloudEvent.SETTLED)
        return true
    }

    /** What is to be sent now, if anything. Then [sent] has to be called with the outcome. */
    @Synchronized
    fun startPush(): Push? {
        if (ended || state != CloudState.FREE) return null
        if (sending) {
            // One at a time: of two, the older could arrive last.
            again = true
            return null
        }
        val slot = files.slot() ?: return null
        // Before it leaves. Whether it arrives may never be known, and if it does, the next
        // opening of the game may see it before the outcome comes back.
        if (!files.addOurs(sha256Hex(slot))) return null
        sending = true
        return Push(slot, files.ours)
    }

    /** What became of the push; whether another state waits to be sent. */
    @Synchronized
    fun sent(outcome: Sent): Boolean {
        sending = false
        if (outcome == Sent.REFUSED) on(CloudEvent.ANOTHER)
        return again.also { again = false } && !ended && state == CloudState.FREE
    }
}
