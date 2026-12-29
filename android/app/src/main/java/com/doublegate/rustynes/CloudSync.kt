// SPDX-License-Identifier: GPL-3.0-or-later
package com.doublegate.rustynes

import uniffi.rustynes_mobile.NesControllerInterface

/*
 * v3.8.3: the automatic state of one game in the cloud, from the opening of the game to its
 * end. `docs/android.md` ("The automatic state in the cloud") has the states, every event in
 * every state, and the reasons; `CloudSyncTest` reads that table and holds this file to it.
 *
 * Two rules carry all of it:
 *
 * - Nothing in the cloud is replaced that this device has not sent, taken or been told to
 *   replace. That is checked where the copy is written ([Push.over]), so that it holds
 *   whatever was missed before: an answer that never came, or another device meanwhile.
 * - A copy counts as taken when it is in this device's files, and not when it is running.
 */

/** Where this device stands with the cloud's copy of the game that is open. */
internal enum class CloudState {
    /** Nothing is open between the two; this device's state is sent. */
    FREE,

    /** The game was opened and the cloud has been asked for its copy. */
    ASKING,

    /** A copy is being put into the game and into this device's files. */
    TAKING,

    /** The cloud has a copy that this device has not taken: none is sent over it. */
    HELD,
}

internal enum class CloudEvent {
    ASK,
    NOTHING,
    KNOWN,
    NEW,
    TAKEN,
    NOT_TAKEN,
    CONFLICT,
    KEEP_MINE,
    TAKE_THEIRS,
    REFUSED,
}

/** The state after [event], or null when it changes nothing, as one that comes too late. */
internal fun CloudState.after(event: CloudEvent): CloudState? = when (this) {
    CloudState.FREE -> when (event) {
        CloudEvent.ASK -> CloudState.ASKING
        CloudEvent.CONFLICT, CloudEvent.REFUSED -> CloudState.HELD
        else -> null
    }
    CloudState.ASKING -> when (event) {
        CloudEvent.NOTHING, CloudEvent.KNOWN -> CloudState.FREE
        CloudEvent.NEW -> CloudState.TAKING
        CloudEvent.NOT_TAKEN, CloudEvent.CONFLICT -> CloudState.HELD
        else -> null
    }
    CloudState.TAKING -> when (event) {
        CloudEvent.TAKEN -> CloudState.FREE
        CloudEvent.NOT_TAKEN, CloudEvent.CONFLICT -> CloudState.HELD
        else -> null
    }
    CloudState.HELD -> when (event) {
        CloudEvent.KEEP_MINE -> CloudState.FREE
        CloudEvent.TAKE_THEIRS -> CloudState.TAKING
        else -> null
    }
}

/**
 * What is known of a game's two copies, kept across openings. It answers what neither the
 * copies nor the clocks of two devices can: which side has changed since.
 */
internal data class CloudMarks(
    /** The hash of the cloud's copy that this device last sent, took, or may replace. */
    val cloud: String? = null,
    /** The hash of the automatic state here when both sides were last the same. */
    val own: String? = null,
    /** The save that both had then (`NesController.savePrint`). */
    val save: String? = null,
)

/** A state in the automatic slot, and the name of the save in it. */
internal class KeptState(val bytes: ByteArray, val savePrint: String?)

/** This device's files of the game. */
internal interface CloudFiles {
    var marks: CloudMarks

    /** The automatic slot. */
    fun slot(): KeptState?

    /** Write save, disk and automatic state of this moment; the state, or null when any of
     *  them did not reach its file. */
    fun store(): ByteArray?
}

/** What to send: [bytes], and only over the copy with the hash `over`, or over none. */
class Push(internal val bytes: ByteArray, private val over: String?) {
    /** Whether the copy that is [there] may be replaced. Empty: there is none. */
    internal fun mayReplace(there: ByteArray): Boolean =
        there.isEmpty() || there.contentEquals(bytes) || sha256Hex(there) == over
}

/** What became of a push. */
enum class Sent {
    /** The cloud has it. */
    YES,

    /** The cloud has a copy that is not this device's, and still has it. */
    REFUSED,

    /** It did not arrive. */
    FAILED,
}

/**
 * The cloud and one opening of a game, whose console is [ctrl]. [unsent]: when it was opened,
 * this device had progress of its own that a copy from the cloud could cost. [openFor]: how
 * long the game has been open, in milliseconds.
 *
 * Calls come from the main thread and, for [arrived] and [take], from one that may block.
 */
internal class CloudSync(
    private val ctrl: NesControllerInterface,
    private val files: CloudFiles,
    private val unsent: Boolean,
    private val openFor: () -> Long,
) {
    @Volatile
    var state = CloudState.FREE
        private set

    private var sending: KeptState? = null
    private var again = false

    /** The marks when [sending] left. */
    private var before = CloudMarks()

    @Volatile
    private var ended = false

    /**
     * The game was closed or another opening took its place. The files and the marks are the
     * next one's from here on: nothing more is sent, and what the player chose too late is not
     * written down. Only the outcome of a push that was under way still is ([sent]).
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

    /** The cloud is asked for its copy. */
    fun ask() = on(CloudEvent.ASK)

    /** Both the cloud's store and this device say that there are two copies; whether the
     *  player is to be asked. */
    fun conflict(): Boolean = on(CloudEvent.CONFLICT)

    /** The answer came at a time when the game may not be touched. */
    fun postponed() = on(CloudEvent.NOT_TAKEN)

    /**
     * The answer: the cloud's copy, or null when there is none or it could not be had. It is
     * taken if it costs nothing here. Returns what became of it, or null when it was nothing
     * new.
     */
    fun arrived(copy: ByteArray?): AutoResume? {
        if (copy == null) {
            on(CloudEvent.NOTHING)
            return null
        }
        val hash = sha256Hex(copy)
        if (files.marks.cloud == hash) {
            // What this device has gone on from since, or is on its way to replace.
            on(CloudEvent.KNOWN)
            return null
        }
        val own = files.slot()
        if (own != null && own.bytes.contentEquals(copy)) {
            files.marks = CloudMarks(hash, hash, own.savePrint)
            on(CloudEvent.KNOWN)
            return null
        }
        return put(copy, CloudEvent.NEW, hasSaveToLose(unsent, openFor()))
    }

    /** The player has chosen the cloud's copy. */
    fun take(copy: ByteArray): AutoResume? = put(copy, CloudEvent.TAKE_THEIRS, somethingToLose = false)

    /** The player has chosen this device's: [copy], which the cloud has, may be replaced. */
    @Synchronized
    fun keepMine(copy: ByteArray) {
        if (ended) return
        files.marks = files.marks.copy(cloud = sha256Hex(copy))
        on(CloudEvent.KEEP_MINE)
    }

    private fun put(copy: ByteArray, event: CloudEvent, somethingToLose: Boolean): AutoResume? {
        if (!on(event)) return null
        var end = CloudEvent.NOT_TAKEN
        try {
            val answer = resumeCloudState(ctrl, copy, somethingToLose, files.marks.save)
            if (answer.resume != AutoResume.LOAD) return answer.resume
            // Into the files before anything else: a process that ends here must find the
            // save and the state of one side, and the marks of before.
            val stored = runCatching { files.store() }.getOrNull() ?: return AutoResume.NOT_STORED
            files.marks = CloudMarks(sha256Hex(copy), sha256Hex(stored), answer.savePrint)
            end = CloudEvent.TAKEN
            return AutoResume.LOAD
        } finally {
            on(end)
        }
    }

    /** What is to be sent now, if anything. Then [sent] has to be called with the outcome. */
    @Synchronized
    fun startPush(): Push? {
        if (ended || state != CloudState.FREE) return null
        if (sending != null) {
            // Two at once would each be a stranger's copy to the other.
            again = true
            return null
        }
        val slot = files.slot() ?: return null
        val marks = files.marks
        val over = marks.cloud
        if (sha256Hex(slot.bytes) == over) return null
        sending = slot
        before = marks
        return Push(slot.bytes, over)
    }

    /**
     * What became of the push; whether another state waits to be sent. That the cloud has it
     * is true whoever is open by now, and the next opening must know it, or it would take this
     * device's own copy for another's. But not where the marks have moved on since: then the
     * other side of them is a later copy.
     */
    @Synchronized
    fun sent(outcome: Sent): Boolean {
        val slot = sending ?: return false
        sending = null
        when (outcome) {
            Sent.YES -> if (files.marks == before) {
                files.marks = sha256Hex(slot.bytes).let { CloudMarks(it, it, slot.savePrint) }
            }
            Sent.REFUSED -> on(CloudEvent.REFUSED)
            Sent.FAILED -> Unit
        }
        return again.also { again = false } && !ended && state == CloudState.FREE
    }
}
