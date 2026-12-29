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
    store: (ByteArray) -> Unit,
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
    val state = auto?.state ?: return false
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

    /**
     * Write the movie with [output]: one that waits, or else the one that [stop] ends.
     * Returns its size, or null when there is none. Throws what [output] throws; the
     * movie then waits for the next try.
     */
    fun write(stop: () -> ByteArray, output: (ByteArray) -> Unit): Int? {
        val movie = waiting ?: stop().takeIf { it.isNotEmpty() } ?: return null
        waiting = movie
        output(movie)
        waiting = null
        return movie.size
    }
}
