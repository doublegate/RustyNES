package com.doublegate.rustynes

import android.content.Context

/** What the app writes of a game by itself, and what the player is told when it cannot. */
internal enum class SavedThing(val notWritten: Int) {
    /** The cartridge's battery RAM. */
    BATTERY(R.string.save_not_written_battery),

    /** What the game wrote to its disk. */
    DISK(R.string.save_not_written_disk),

    /** The automatic state, for the next time the game is opened. */
    STATE(R.string.save_not_written_state),

    /** What the achievements have counted. */
    PROGRESS(R.string.save_not_written_progress),
}

/** One thing to tell of the saves of a session. */
internal sealed interface SaveReport {
    /** [over]: the game is closed, and nothing tries again. */
    data class NotWritten(val thing: SavedThing, val why: Throwable, val over: Boolean) : SaveReport

    /** All that could not be written before is written now. */
    data object WrittenAgain : SaveReport
}

/**
 * v3.8.3: which saves of one session, from the opening of a game to its last write, could not
 * be written, and what of that is said. The writes are tried again for as long as the storage
 * is full, so a row of failures is said when it begins and when it ends. Until then they went
 * into the system's log alone, and the player learnt of it by the loss.
 *
 * Of a session and not of a game: the last writes of one come late, when the same game may be
 * open again. Any thread: the saves are written on several.
 */
internal class SaveReports(private val tell: (SaveReport) -> Unit) {
    private val failing = LinkedHashMap<SavedThing, Throwable>()

    /** The last writes are under way: what fails now is not tried again. */
    private var ending = false
    private var ended = false

    /** A write of [thing] ended, with [failure] or without. After [ended] it changes nothing. */
    @Synchronized
    fun wrote(thing: SavedThing, failure: Throwable?) {
        if (ended) return
        if (failure != null) {
            val first = failing.put(thing, failure) == null
            if (first && !ending) tell(SaveReport.NotWritten(thing, failure, over = false))
        } else if (failing.remove(thing) != null && failing.isEmpty()) {
            tell(SaveReport.WrittenAgain)
        }
    }

    /** The last writes come now. Then [ended]. */
    @Synchronized
    fun ending() {
        ending = true
    }

    /** They are done. What is not written by now is lost. */
    @Synchronized
    fun ended() {
        ended = true
        failing.forEach { (thing, why) -> tell(SaveReport.NotWritten(thing, why, over = true)) }
        failing.clear()
    }
}

/** Whether a write failed for want of room, which the player can do something about. */
internal fun isStorageFull(why: Throwable): Boolean =
    generateSequence(why) { it.cause }.take(8).any { e ->
        val text = e.message.orEmpty()
        "ENOSPC" in text || "EDQUOT" in text || "No space left" in text
    }

/** The notices of one session's saves. One report at a time ([SaveReports] sees to it). */
internal class SaveNotices(private val notices: Notices, private val game: NoticeGame) {
    /** Said of saves that are tried again. */
    private val open = mutableListOf<Notice>()

    /** Tell [report] in the words of [text]. Its end, good or bad, takes back what it ends. */
    fun tell(report: SaveReport, text: String) {
        val goesOn = report is SaveReport.NotWritten && !report.over
        if (!goesOn) {
            open.forEach(notices::withdraw)
            open.clear()
        }
        val notice = Notice(if (report is SaveReport.NotWritten) NoticeKind.FAILED else NoticeKind.DONE, text, game, from = this)
        if (goesOn) open += notice
        notices.say(notice)
    }

    fun failed(text: String) = notices.say(Notice(NoticeKind.FAILED, text, game, from = this))
}

/** The way from the saves of one session of [game] to the player. It goes with the session. */
internal class SaveSession(context: Context, val game: NoticeGame, notices: Notices) {
    // The activity's language, without the activity: up to Android 12 the language chosen in
    // the app does not reach the application's own context.
    private val texts = context.applicationContext.createConfigurationContext(context.resources.configuration)
    private val told = SaveNotices(notices, game)
    private val reports = SaveReports { told.tell(it, words(it)) }

    /** A write of [thing] ended. The log has every failure, the player each row of them. */
    fun wrote(thing: SavedThing, failure: Throwable?) {
        if (failure != null) android.util.Log.w("RustyNES", "not written: $thing", failure)
        reports.wrote(thing, failure)
    }

    fun ending() = reports.ending()

    fun ended() = reports.ended()

    /** A write of the game itself that the disk drive did not finish. It is not tried again. */
    fun diskRefused(why: String) = told.failed(texts.getString(R.string.save_disk_refused, why))

    /** [text] tells what failed. The Datach's memory comes with its own words from the bridge, which
     *  also says a row of failures once. */
    fun failed(text: String) {
        android.util.Log.w("RustyNES", text)
        told.failed(text)
    }

    private fun words(report: SaveReport): String = when (report) {
        is SaveReport.WrittenAgain -> texts.getString(R.string.save_written_again)
        is SaveReport.NotWritten -> {
            val why = if (isStorageFull(report.why)) {
                texts.getString(R.string.save_storage_full)
            } else {
                report.why.message ?: report.why.javaClass.simpleName
            }
            val sentence = if (report.over) R.string.save_lost else R.string.save_goes_on
            texts.getString(sentence, texts.getString(report.thing.notWritten), why)
        }
    }
}
