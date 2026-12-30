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

/** One thing to tell of the saves of the game [sha]. */
internal sealed interface SaveReport {
    val sha: String

    /** [over]: the game is closed, and nothing tries again. */
    data class NotWritten(override val sha: String, val thing: SavedThing, val why: Throwable, val over: Boolean) : SaveReport

    /** All that could not be written before is written now. */
    data class WrittenAgain(override val sha: String) : SaveReport
}

/**
 * v3.8.3: which saves could not be written, and what of that is said. The writes are tried
 * again every second or so, for as long as the storage is full, so a row of failures is said
 * when it begins and when it ends. Until then they went into the system's log alone, and the
 * player learnt of it by the loss.
 *
 * Any thread: the saves are written on several.
 */
internal class SaveReports(private val tell: (SaveReport) -> Unit) {
    private val failing = mutableMapOf<String, LinkedHashMap<SavedThing, Throwable>>()

    /** Games that are just being closed: what fails now is not tried again. */
    private val ending = mutableSetOf<String>()

    /** [sha] is opened, also again while its last session still writes. */
    @Synchronized
    fun begins(sha: String) {
        ending -= sha
    }

    /** A write of [thing] ended, with [failure] or without. */
    @Synchronized
    fun wrote(sha: String, thing: SavedThing, failure: Throwable?) {
        if (failure != null) {
            val first = failing.getOrPut(sha, ::LinkedHashMap).put(thing, failure) == null
            if (first && sha !in ending) tell(SaveReport.NotWritten(sha, thing, failure, over = false))
            return
        }
        val still = failing[sha] ?: return
        if (still.remove(thing) != null && still.isEmpty()) {
            failing.remove(sha)
            tell(SaveReport.WrittenAgain(sha))
        }
    }

    /** The last writes of [sha] come now. Then [ended]. */
    @Synchronized
    fun ending(sha: String) {
        ending += sha
    }

    /** They are done. What is not written by now is lost. */
    @Synchronized
    fun ended(sha: String) {
        ending -= sha
        failing.remove(sha)?.forEach { (thing, why) -> tell(SaveReport.NotWritten(sha, thing, why, over = true)) }
    }
}

/** Whether a write failed for want of room, which the player can do something about. */
internal fun isStorageFull(why: Throwable): Boolean =
    generateSequence(why) { it.cause }.take(8).any { e ->
        val text = e.message.orEmpty()
        "ENOSPC" in text || "EDQUOT" in text || "No space left" in text
    }

/** The notices of one game's saves. One report at a time ([SaveReports] sees to it). */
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
        val notice = Notice(if (report is SaveReport.NotWritten) NoticeKind.FAILED else NoticeKind.DONE, text, game)
        if (goesOn) open += notice
        notices.say(notice)
    }

    fun failed(text: String) = notices.say(Notice(NoticeKind.FAILED, text, game))
}

/** The saves' way to the player: one for the app, since a game's last write comes after its end. */
internal object Saving {
    private class Told(val context: Context, val notices: SaveNotices)

    private val told = java.util.concurrent.ConcurrentHashMap<String, Told>()

    val reports = SaveReports { report -> told[report.sha]?.let { say(it, report) } }

    /** The game [sha] is opened: what its saves have to tell goes to [notices]. */
    fun begins(context: Context, sha: String, title: String?, notices: Notices) {
        // The activity's language, without the activity: up to Android 12 the language chosen in
        // the app does not reach the application's own context.
        val texts = context.applicationContext.createConfigurationContext(context.resources.configuration)
        told[sha] = Told(texts, SaveNotices(notices, NoticeGame(sha, title ?: "ROM")))
        reports.begins(sha)
    }

    /** A write of the game itself that the disk drive did not finish. It is not tried again. */
    fun diskRefused(sha: String, why: String) {
        told[sha]?.run { notices.failed(context.getString(R.string.save_disk_refused, why)) }
    }

    /** [text] tells what failed. The Datach's memory comes with its own words from the bridge, which
     *  also says a row of failures once. */
    fun failed(sha: String, text: String) {
        android.util.Log.w("RustyNES", text)
        told[sha]?.notices?.failed(text)
    }

    private fun say(to: Told, report: SaveReport) {
        val text = with(to.context) {
            when (report) {
                is SaveReport.WrittenAgain -> getString(R.string.save_written_again)
                is SaveReport.NotWritten -> {
                    val why = if (isStorageFull(report.why)) {
                        getString(R.string.save_storage_full)
                    } else {
                        report.why.message ?: report.why.javaClass.simpleName
                    }
                    val sentence = if (report.over) R.string.save_lost else R.string.save_goes_on
                    getString(sentence, getString(report.thing.notWritten), why)
                }
            }
        }
        to.notices.tell(report, text)
    }
}
