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
    /** It is tried again. */
    data class NotWritten(val thing: SavedThing, val why: Throwable) : SaveReport

    /** The game is closed and nothing tries again: what was not written, and what else was [said]. */
    data class Lost(val failed: Map<SavedThing, Throwable>, val said: List<String>) : SaveReport

    /** A failure that comes with its own words. [goesOn]: it is tried again. */
    data class Said(val text: String, val goesOn: Boolean = false) : SaveReport

    /** All that could not be written before is written now. */
    data object WrittenAgain : SaveReport
}

/**
 * v3.8.3: which saves of one session, from the opening of a game to its last write, could not
 * be written, and what of that is said. The writes are tried again for as long as the storage
 * is full, so a row of failures is said when it begins and when it ends. Until then they went
 * into the system's log alone, and the player learnt of it by the loss.
 *
 * While the session ends nothing is said, for a later one of its last writes may still go the
 * other way. Then one report tells how it ended.
 *
 * Of a session and not of a game: the last writes of one come late, when the same game may be
 * open again. Any thread: the saves are written on several.
 */
internal class SaveReports(private val tell: (SaveReport) -> Unit) {
    private val failing = LinkedHashMap<SavedThing, Throwable>()

    /** Why the Datach's memory, which has a file of its own, is not written, while it is not. */
    private var shared: String? = null

    /** The player was told of a failure, and not yet that it is over. */
    private var open = false

    /** The last writes are under way: what fails now is not tried again. */
    private var ending = false
    private var ended = false

    /** Somebody else tells of what fails now ([quietly]). */
    private var quiet = false

    /** What was [said] while the session ended. */
    private val held = mutableListOf<String>()

    /** A write of [thing] ended, with [failure] or without. After [ended] it changes nothing. */
    @Synchronized
    fun wrote(thing: SavedThing, failure: Throwable?) {
        if (ended) return
        if (failure == null) {
            failing.remove(thing)
            if (!ending) tellIfWritten()
        } else if (failing.put(thing, failure) == null && !ending) {
            open = true
            // The state is no part of [trouble], so nobody else would tell of it.
            if (!quiet || thing == SavedThing.STATE) tell(SaveReport.NotWritten(thing, failure))
        }
    }

    /** The Datach's memory was to be written: [failure] in its own words, or null. As [wrote]. */
    @Synchronized
    fun sharedWrote(failure: String?) {
        if (ended) return
        val before = shared
        shared = failure
        if (failure == null) {
            if (before != null && !ending) tellIfWritten()
        } else if (before == null && !ending) {
            open = true
            if (!quiet) tell(SaveReport.Said(failure, goesOn = true))
        }
    }

    /** A failure in its own [words], which no later write makes good. */
    @Synchronized
    fun said(words: String) {
        if (ended) return
        if (ending) held += words else tell(SaveReport.Said(words))
    }

    /**
     * Do [writes], whose failures the caller tells of ([trouble], v3.8.4). They count as told,
     * so that the player hears when they are made good.
     */
    fun quietly(writes: () -> Unit) {
        synchronized(this) { quiet = true }
        try {
            writes()
        } finally {
            synchronized(this) { quiet = false }
        }
    }

    /**
     * What would be lost if the session ended as things stand, or null: the save, the disk, the
     * memory of the Datach's games and the achievements' progress. The automatic state is the
     * place in the game and no progress in it.
     */
    @Synchronized
    fun trouble(): SaveReport.Lost? {
        val progress = failing.filterKeys { it != SavedThing.STATE }
        if (progress.isEmpty() && shared == null) return null
        return SaveReport.Lost(progress, listOfNotNull(shared))
    }

    /** The last writes come now. Then [ended]. */
    @Synchronized
    fun ending() {
        ending = true
    }

    /** They are done. What is not written by now is lost. */
    @Synchronized
    fun ended() {
        if (ended) return
        ended = true
        val said = listOfNotNull(shared) + held
        if (failing.isEmpty() && said.isEmpty()) tellIfWritten() else tell(SaveReport.Lost(failing.toMap(), said))
    }

    private fun tellIfWritten() {
        if (!open || failing.isNotEmpty() || shared != null) return
        open = false
        tell(SaveReport.WrittenAgain)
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
    /** Said of the saves, and true until the next report turns it. */
    private val open = mutableListOf<Notice>()

    /** Tell [report] in the words of [text]. It takes back what is no longer true. */
    fun tell(report: SaveReport, text: String) {
        val kind = if (report is SaveReport.WrittenAgain) NoticeKind.DONE else NoticeKind.FAILED
        val notice = Notice(kind, text, game, from = this)
        val goesOn = report is SaveReport.NotWritten || report is SaveReport.Said && report.goesOn
        if (goesOn || report !is SaveReport.Said) {
            // Another save that fails leaves the first one's failure as it is.
            val stale = open.filter { !goesOn || it.kind == NoticeKind.DONE }
            stale.forEach(notices::withdraw)
            open -= stale.toSet()
            if (report !is SaveReport.Lost) open += notice
        }
        notices.say(notice)
    }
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

    /** Do [writes] and return what of the game is not in its files after them, and why, or null
     *  (v3.8.4). The player is asked about it, and not told beside that. */
    fun unsaved(writes: () -> Unit): String? {
        reports.quietly(writes)
        return reports.trouble()?.let { "${game.title}: ${loss(it)}." }
    }

    fun ending() = reports.ending()

    fun ended() = reports.ended()

    /** A write of the game itself that the disk drive did not finish. It is not tried again. */
    fun diskRefused(why: String) = reports.said(texts.getString(R.string.save_disk_refused, why))

    /** The Datach's memory was to be written: why not, in the bridge's words, or null. */
    fun sharedWrote(failure: String?) {
        if (failure != null) android.util.Log.w("RustyNES", failure)
        reports.sharedWrote(failure)
    }

    private fun words(report: SaveReport): String = when (report) {
        is SaveReport.WrittenAgain -> texts.getString(R.string.save_written_again)
        is SaveReport.Said -> report.text
        is SaveReport.NotWritten ->
            texts.getString(R.string.save_goes_on, texts.getString(report.thing.notWritten), reason(report.why))
        is SaveReport.Lost -> texts.getString(R.string.save_lost, loss(report))
    }

    private fun loss(report: SaveReport.Lost): String =
        lossOf(report.failed.map { (thing, why) -> texts.getString(thing.notWritten) to reason(why) }, report.said)

    private fun reason(why: Throwable): String =
        if (isStorageFull(why)) texts.getString(R.string.save_storage_full) else why.message ?: why.javaClass.simpleName
}

/** What a session lost, as one text without its last stop: what [failed] with its reasons, and what was [said]. */
internal fun lossOf(failed: List<Pair<String, String>>, said: List<String>): String {
    val reasons = failed.map { it.second }.distinct().joinToString("; ")
    val saves = if (failed.isEmpty()) emptyList() else listOf(failed.joinToString(". ") { it.first } + ": $reasons")
    return (saves + said).joinToString(". ") { it.trimEnd('.') }
}
