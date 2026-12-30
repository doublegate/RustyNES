package com.doublegate.rustynes

import android.os.SystemClock
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue

/** What a notice is, and how long it is shown while the screen is looked at. */
enum class NoticeKind(val shownMs: Long) {
    /** What the player has just done is done. */
    DONE(3_000),

    /** Something failed or was refused, and the player has to know it. */
    FAILED(10_000),
}

/** The game a notice is about: its save key and what the player knows it by. */
class NoticeGame(val sha: String, val title: String)

/** One thing to tell the player. [from]: who says it, where the same words of two are two things. */
class Notice(val kind: NoticeKind, val text: String, val game: NoticeGame? = null, private val from: Any? = null) {
    /** The text over the game [running], if any: it names its own when that is another one. */
    fun over(running: String?): String =
        if (game == null || game.sha == running) text else "${game.title}: $text"

    internal fun same(other: Notice) =
        kind == other.kind && text == other.text && game?.sha == other.game?.sha && from === other.from
}

/**
 * v3.8.3: what the player is told, one after the other, over a game as well as without one
 * (`NoticeCard`). Until then nearly all of it went into the status line, which only an idle
 * screen of a large window shows.
 *
 * A failure waits for its turn and never takes another one's place. A confirmation is about
 * the last thing the player did, so a later one replaces it, and failures go first. Safe on
 * any thread.
 */
class Notices(private val now: () -> Long = SystemClock::elapsedRealtime) {
    /** What is on the screen now. Compose state. */
    var current: Notice? by mutableStateOf(null)
        private set

    private val waiting = ArrayDeque<Notice>()

    /** When each failure was last reported, for as long as that matters. */
    private val reported = mutableListOf<Pair<Notice, Long>>()

    @Synchronized
    fun say(notice: Notice) {
        val shown = current
        if (notice.text.isBlank()) return
        if (notice.kind == NoticeKind.DONE) {
            waiting.removeAll { it.kind == NoticeKind.DONE }
            if (shown == null || shown.kind == NoticeKind.DONE) current = notice else waiting.addLast(notice)
            return
        }
        // A confirmation takes no failure's place, and what is not taken has not been said.
        if (waiting.count { it.kind == NoticeKind.FAILED } >= LIMIT || repeats(notice)) return
        if (shown?.kind == NoticeKind.FAILED) {
            val confirmation = waiting.indexOfFirst { it.kind == NoticeKind.DONE }
            waiting.add(if (confirmation < 0) waiting.size else confirmation, notice)
        } else {
            // The confirmation comes back after it.
            shown?.let(waiting::addLast)
            current = notice
        }
    }

    /** [notice] was shown for its time, or put away: the next one, if it is still that one's turn. */
    @Synchronized
    fun done(notice: Notice) {
        if (current === notice) current = waiting.removeFirstOrNull()
    }

    /** [notice] is no longer true: it goes, shown or not. The same said again would be news. */
    @Synchronized
    fun withdraw(notice: Notice) {
        waiting.removeAll { it === notice }
        reported.removeAll { it.first.same(notice) }
        done(notice)
    }

    /**
     * Whether [notice] was reported a moment ago. What is tried again in every frame or with
     * every flush is said once, however long it goes on; tried by hand, it is said again.
     */
    private fun repeats(notice: Notice): Boolean {
        val time = now()
        reported.removeAll { time - it.second >= REPEAT_MS }
        val again = reported.removeAll { it.first.same(notice) }
        reported.add(notice to time)
        return again || current?.same(notice) == true || waiting.any(notice::same)
    }

    internal companion object {
        const val REPEAT_MS = 3_000L

        /** More failures than anybody reads. */
        const val LIMIT = 8
    }
}
