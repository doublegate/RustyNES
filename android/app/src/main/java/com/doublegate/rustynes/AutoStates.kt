// SPDX-License-Identifier: GPL-3.0-or-later
package com.doublegate.rustynes

import uniffi.rustynes_mobile.AutoState
import uniffi.rustynes_mobile.MobileException
import uniffi.rustynes_mobile.NesControllerInterface
import uniffi.rustynes_mobile.ResumeOutcome

/*
 * v3.8.3: the automatic state ("resume where I left off") and the in-game save are two
 * copies of the same progress. What may replace what is the bridge's decision
 * (`rustynes-mobile`'s `resume` module); this file only asks in the right order.
 */

/**
 * Write [saver]'s file and hand the automatic state to [store], both from ONE moment of
 * the game. Returns whether there was one to keep: not while a movie or a netplay
 * session has the console, nor after it until the player's own save is back, and then
 * the state that is kept already stays.
 *
 * Taken in two calls, the state of a game that changes its battery RAM all the time
 * would hold another save than the file, and would not be loaded again.
 */
internal fun keepAutoState(
    ctrl: NesControllerInterface,
    saver: BatterySaver?,
    onFailure: (Throwable) -> Unit,
    flushDisk: () -> Unit = {},
    store: (AutoState) -> Unit,
): Boolean {
    // The disk has a file of its own and the game may write to it at any time, also between
    // the two. Then the pair is taken again, for a state with another disk than the file's
    // is not resumed. A game that writes for ever gets the third.
    repeat(2) {
        flushDisk()
        val kept = keepOnce(ctrl, saver, onFailure, store)
        if (!runCatching { ctrl.diskIsDirty() }.getOrDefault(false)) return kept
    }
    flushDisk()
    return keepOnce(ctrl, saver, onFailure, store)
}

private fun keepOnce(
    ctrl: NesControllerInterface,
    saver: BatterySaver?,
    onFailure: (Throwable) -> Unit,
    store: (AutoState) -> Unit,
): Boolean {
    var asked = false
    var auto: AutoState? = null
    fun ask(): AutoState? {
        asked = true
        auto = ctrl.autoState()
        return auto
    }
    // Under the saver's lock, as every read of the RAM is (see BatterySaver).
    runCatching { saver?.flushIfChanged { ask()?.battery ?: ctrl.batteryRam() } }.onFailure(onFailure)
    if (!asked) runCatching { ask() }.onFailure(onFailure)
    val state = auto ?: return false
    return runCatching { store(state) }.onFailure(onFailure).isSuccess
}

/** Go on from [state] in a game that has just been opened with its save, if it may. */
internal fun resumeAutoState(
    ctrl: NesControllerInterface,
    state: ByteArray,
    saveOnFile: Boolean,
): AutoResume = runCatching { ctrl.resumeAutoState(state, saveOnFile) }.fold(
    { if (it == ResumeOutcome.RESUMED) AutoResume.LOAD else AutoResume.SKIP_OLDER },
    { AutoResume.afterRefusal(it is MobileException.HardcoreBlocked) },
)

/** What [resumeCloudState] made of a state, and the name of the save in it, if it was read. */
internal class CloudAnswer(val resume: AutoResume, val savePrint: String?)

/**
 * Go on from a [state] that came from another device while the game was open.
 * [somethingToLose]: this device has progress that it could cost. [synced]: the save that both sides last had
 * in common, if known (`resume.rs` has the rule).
 */
internal fun resumeCloudState(
    ctrl: NesControllerInterface,
    state: ByteArray,
    somethingToLose: Boolean,
    synced: String?,
): CloudAnswer = runCatching { ctrl.resumeCloudState(state, somethingToLose, synced) }.fold(
    {
        val loaded = it.outcome == ResumeOutcome.RESUMED
        CloudAnswer(if (loaded) AutoResume.LOAD else AutoResume.SKIP_OLDER, it.savePrint)
    },
    {
        val hardcore = it is MobileException.HardcoreBlocked
        CloudAnswer(if (hardcore) AutoResume.SKIP_HARDCORE else AutoResume.SKIP_FAILED, null)
    },
)

/**
 * Whether this device has a save that a cloud state could cost. One that was there when the
 * game was opened is; and so is one the player has had time to make since, for the answer
 * from the cloud can take long. Not one that is there because the game began: most write
 * their save memory in the first second.
 */
internal fun hasSaveToLose(unsent: Boolean, openForMillis: Long): Boolean =
    unsent || openForMillis > 60_000

/**
 * Hand what the achievements of [ctrl]'s game have counted to [store]. Nothing when no game
 * is identified: what is stored stays.
 */
internal fun keepProgress(
    ctrl: NesControllerInterface,
    onFailure: (Throwable) -> Unit = {
        android.util.Log.w("RustyNES", "the achievements' progress was not kept", it)
    },
    store: (ByteArray) -> Unit,
) {
    runCatching { ctrl.raSerializeProgress().takeIf { it.isNotEmpty() }?.let(store) }.onFailure(onFailure)
}

/**
 * v3.8.3: log a controller in with the saved [token]. Every controller has a
 * RetroAchievements session of its own and every game a controller of its own, so this
 * is done for each game that is opened, before its first frame. Until v3.8.3 it was done
 * once, when the app started, when there is no controller yet: a saved login was never
 * used, and a second game had none.
 */
internal fun startSavedLogin(
    ctrl: NesControllerInterface,
    username: String,
    token: String,
    hardcore: Boolean,
    onFailure: (Throwable) -> Unit,
) {
    runCatching {
        ctrl.raInit(hardcore)
        ctrl.raLoginToken(username, token)
    }.onFailure(onFailure)
}

/**
 * v3.8.3: a recording on its way to a file. The bridge gives a recording away once, and
 * the file can fail after that (a full drive, a provider that went away), so the bytes
 * are kept here until they are written.
 */
internal class MovieExport {
    private var waiting: ByteArray? = null

    /** Whether [write] would have something to write. */
    fun hasMovie(recording: Boolean): Boolean = recording || waiting != null

    /** A new recording has begun, or the player threw one away: the one that waits is over. */
    fun forget() {
        waiting = null
    }

    /**
     * Write the movie with [output]: the one that [stop] ends while a [recording] runs, or
     * else one that waits from a time that failed. Returns its size, or null when there is
     * none. Throws what [output] throws; the movie then waits for the next try.
     */
    fun write(recording: Boolean, stop: () -> ByteArray, output: (ByteArray) -> Unit): Int? {
        val ended = if (recording) stop().takeIf { it.isNotEmpty() } else null
        val movie = ended ?: waiting ?: return null
        waiting = movie
        output(movie)
        waiting = null
        return movie.size
    }
}
