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
    wrote: (SavedThing, Throwable?) -> Unit,
    flushDisk: () -> Unit = {},
    store: (AutoState) -> Unit,
): Boolean {
    // The disk has a file of its own and the game may write to it at any time, also between
    // the two. Then the pair is taken again, for a state with another disk than the file's
    // is not resumed. A game that writes for ever gets the third.
    repeat(2) {
        flushDisk()
        val kept = keepOnce(ctrl, saver, wrote, store)
        if (!runCatching { ctrl.diskIsDirty() }.getOrDefault(false)) return kept
    }
    flushDisk()
    return keepOnce(ctrl, saver, wrote, store)
}

private fun keepOnce(
    ctrl: NesControllerInterface,
    saver: BatterySaver?,
    wrote: (SavedThing, Throwable?) -> Unit,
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
    if (saver != null) {
        val saved = runCatching { saver.flushIfChanged { ask()?.battery ?: ctrl.batteryRam() } }
        wrote(SavedThing.BATTERY, saved.exceptionOrNull())
    }
    if (!asked) runCatching { ask() }.onFailure { wrote(SavedThing.STATE, it) }
    val state = auto ?: return false
    val kept = runCatching { store(state) }
    wrote(SavedThing.STATE, kept.exceptionOrNull())
    return kept.isSuccess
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

/**
 * Go on from a [state] that came from another device, which the player has chosen over the
 * one that runs.
 */
internal fun loadCloudState(ctrl: NesControllerInterface, state: ByteArray): AutoResume =
    runCatching { ctrl.loadState(state) }.fold(
        { AutoResume.LOAD },
        { if (it is MobileException.HardcoreBlocked) AutoResume.SKIP_HARDCORE else AutoResume.SKIP_FAILED },
    )

/**
 * Hand what the achievements of [ctrl]'s game have counted to [store]. Nothing when no game
 * is identified: what is stored stays.
 */
internal fun keepProgress(
    ctrl: NesControllerInterface,
    wrote: (SavedThing, Throwable?) -> Unit,
    store: (ByteArray) -> Unit,
) {
    val kept = runCatching {
        val progress = ctrl.raSerializeProgress()
        // Nothing to write is not a write that worked: what failed before is still not kept.
        if (progress.isEmpty()) return
        store(progress)
    }
    wrote(SavedThing.PROGRESS, kept.exceptionOrNull())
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
