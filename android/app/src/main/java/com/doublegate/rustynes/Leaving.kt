package com.doublegate.rustynes

import android.os.Build
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue

/** What of the running game could not be saved when the player was about to end it: [why], and
 *  what was to come [then]. */
internal class UnsavedGame(val why: String, val then: () -> Unit)

/**
 * v3.8.4: the player ends the running game, to go back to the library or for something else that
 * takes its place. Everything the app keeps of it is written first. If that fails the game stays
 * and the player is asked: one that is gone cannot be saved any more, and one that stays tries
 * again. As on iOS (`AppModel.closeGame`).
 *
 * There is one question at a time, since there is one place for it: whoever comes while it is
 * open takes that place, with what was asked for last. It lives with the game and not with a
 * screen, so a turned one shows it again. Main thread.
 */
internal class Leaving {
    /** What is being asked, or null. */
    var question by mutableStateOf<UnsavedGame?>(null)
        private set

    /** Go on with [then] if nothing is [unsaved], and ask otherwise. */
    fun leave(unsaved: () -> String?, then: () -> Unit) {
        val why = unsaved()
        if (why == null) {
            question = null
            then()
        } else {
            ask(why, then)
        }
    }

    /** The same for who has found out [why] already. */
    fun ask(why: String, then: () -> Unit) {
        question = UnsavedGame(why, then)
    }

    /** The game goes on, or is gone, and the question with it. */
    fun settle() {
        question = null
    }

    /** The player lets the progress go. */
    fun lose() {
        val asked = question ?: return
        question = null
        asked.then()
    }
}

/** Opening another game was given up: the running one is not saved, and the player is asked. */
internal class NotSaved(val why: String) : Exception(why)

/**
 * Whether the system's back gesture ends the activity, and the game with it. From Android 12 on
 * it puts one that was started from the launcher into the background instead, where the game
 * stays.
 */
internal fun backEndsTheGame(sdk: Int, isRoot: Boolean, fromLauncher: Boolean): Boolean =
    sdk < Build.VERSION_CODES.S || !isRoot || !fromLauncher
