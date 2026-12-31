package com.doublegate.rustynes

import com.doublegate.rustynes.SavedThing.BATTERY
import com.doublegate.rustynes.SavedThing.DISK
import com.doublegate.rustynes.SavedThing.PROGRESS
import com.doublegate.rustynes.SavedThing.STATE
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.io.IOException

/** A save that could not be written is told, and neither in silence nor every second (v3.8.3). */
class SaveReportsTest {
    private val told = mutableListOf<SaveReport>()
    private val reports = SaveReports(told::add)
    private val full = IOException("write failed: ENOSPC (No space left on device)")

    private fun taken(): List<SaveReport> = told.toList().also { told.clear() }

    private fun failed(thing: SavedThing) = SaveReport.NotWritten(thing, full)

    private fun lost(vararg things: SavedThing) = SaveReport.Lost(things.associateWith { full }, emptyList())

    /** Once when it begins and once when all of it is over. */
    @Test
    fun a_row_of_failures_is_told_at_both_ends() {
        reports.wrote(BATTERY, null)
        assertEquals("nothing to tell of a write", emptyList<SaveReport>(), taken())
        repeat(100) { reports.wrote(BATTERY, full) }
        repeat(100) { reports.wrote(STATE, full) }
        assertEquals(listOf(failed(BATTERY), failed(STATE)), taken())
        reports.wrote(BATTERY, null)
        assertEquals("the state is still not kept", emptyList<SaveReport>(), taken())
        repeat(3) { reports.wrote(STATE, null) }
        assertEquals(listOf(SaveReport.WrittenAgain), taken())
        reports.wrote(BATTERY, full)
        assertEquals("a new row", listOf(failed(BATTERY)), taken())
    }

    /** What fails as a game is closed is lost, and that is told, once. */
    @Test
    fun a_failure_at_the_end_is_a_loss() {
        reports.wrote(BATTERY, full)
        assertEquals(listOf(failed(BATTERY)), taken())
        reports.ending()
        reports.wrote(PROGRESS, full)
        reports.wrote(BATTERY, full)
        reports.wrote(DISK, full)
        assertEquals("told when it is settled", emptyList<SaveReport>(), taken())
        reports.ended()
        assertEquals(listOf(lost(BATTERY, PROGRESS, DISK)), taken())
        // A write that was still on its way.
        reports.wrote(BATTERY, full)
        reports.wrote(BATTERY, null)
        reports.ended()
        assertEquals(emptyList<SaveReport>(), taken())
    }

    /** The last write went well after all. */
    @Test
    fun a_write_that_works_at_the_end_loses_nothing() {
        reports.wrote(BATTERY, full)
        taken()
        reports.ending()
        reports.wrote(BATTERY, null)
        reports.ended()
        assertEquals(listOf(SaveReport.WrittenAgain), taken())
    }

    /** While a session ends nothing is told, neither a recovery nor a loss: all of it is, at its end. */
    @Test
    fun the_end_of_a_session_is_told_once() {
        reports.wrote(BATTERY, full)
        taken()
        reports.ending()
        reports.wrote(BATTERY, null)
        assertEquals("the state is still to come", emptyList<SaveReport>(), taken())
        reports.wrote(STATE, full)
        reports.wrote(PROGRESS, full)
        reports.ended()
        assertEquals(listOf(lost(STATE, PROGRESS)), taken())
    }

    /** What comes with its own words waits for the end as well, and is part of the one report. */
    @Test
    fun what_is_said_while_a_session_ends_belongs_to_its_end() {
        reports.said("the disk")
        assertEquals(listOf(SaveReport.Said("the disk")), taken())
        reports.wrote(BATTERY, full)
        taken()
        reports.ending()
        reports.said("the disk again")
        reports.wrote(BATTERY, null)
        assertEquals(emptyList<SaveReport>(), taken())
        reports.ended()
        reports.said("late")
        assertEquals(listOf(SaveReport.Lost(emptyMap(), listOf("the disk again"))), taken())
        // A failure the player never heard of, and that was made good, is nothing to tell.
        val quiet = SaveReports(told::add)
        quiet.ending()
        quiet.wrote(DISK, full)
        quiet.wrote(DISK, null)
        quiet.ended()
        assertEquals(emptyList<SaveReport>(), taken())
        // Ended without a notice before, as when the window goes.
        val sudden = SaveReports(told::add)
        sudden.ended()
        sudden.said("late")
        assertEquals(emptyList<SaveReport>(), taken())
    }

    /** The Datach's file is one of the saves: tried again, and part of what is written or lost. */
    @Test
    fun the_datachs_memory_counts_as_a_save() {
        reports.sharedWrote(null)
        reports.wrote(BATTERY, full)
        repeat(2) { reports.sharedWrote("the unit") }
        assertEquals(listOf(failed(BATTERY), SaveReport.Said("the unit", goesOn = true)), taken())
        reports.wrote(BATTERY, null)
        assertEquals("the unit is still not written", emptyList<SaveReport>(), taken())
        reports.sharedWrote(null)
        assertEquals(listOf(SaveReport.WrittenAgain), taken())
        reports.sharedWrote("the unit")
        taken()
        reports.ending()
        reports.sharedWrote("the unit")
        reports.ended()
        assertEquals(listOf(SaveReport.Lost(emptyMap(), listOf("the unit"))), taken())
        // One that fails at first while the session ends, and is made good.
        val other = SaveReports(told::add)
        other.ending()
        other.sharedWrote("the unit")
        other.sharedWrote(null)
        other.ended()
        assertEquals(emptyList<SaveReport>(), taken())
    }

    @Test
    fun a_loss_is_one_text() {
        assertEquals("Save. Disk: full", lossOf(listOf("Save" to "full", "Disk" to "full"), emptyList()))
        assertEquals("Save. Disk: full; refused. Other", lossOf(listOf("Save" to "full", "Disk" to "refused"), listOf("Other.")))
        assertEquals("Other", lossOf(emptyList(), listOf("Other.")))
    }

    /** The same game opened again while its last session still writes, and says the same. */
    @Test
    fun a_late_write_is_told_of_its_own_session() {
        val notices = Notices { 0L }
        fun session(): SaveReports {
            val cards = SaveNotices(notices, NoticeGame("a", "A"))
            return SaveReports { cards.tell(it, if (it is SaveReport.Lost) "lost" else "goes on") }
        }
        val old = session()
        old.wrote(BATTERY, full)
        old.ending()
        val new = session()
        new.wrote(BATTERY, full)
        old.wrote(BATTERY, full)
        old.ended()
        val shown = generateSequence { notices.current?.also(notices::done)?.text }.toList()
        assertEquals("the end of the old takes nothing back of the new", listOf("goes on", "lost"), shown)
    }

    @Test
    fun a_full_storage_is_known_by_its_reason() {
        assertTrue(isStorageFull(full))
        assertTrue(isStorageFull(IOException("the save", full)))
        assertTrue(isStorageFull(IOException("EDQUOT")))
        assertFalse(isStorageFull(IOException("Permission denied")))
        assertFalse(isStorageFull(IOException()))
    }

    /** "The game goes on" is taken back when it does not, and when the save is written. */
    @Test
    fun what_is_no_longer_true_goes() {
        val notices = Notices { 0L }
        val saves = SaveNotices(notices, NoticeGame("a", "A"))
        fun shown() = generateSequence { notices.current?.also(notices::done)?.text }.toList()
        saves.tell(failed(BATTERY), "battery, goes on")
        saves.tell(failed(STATE), "state, goes on")
        assertEquals("one failure does not take back another", listOf("battery, goes on", "state, goes on"), shown())
        saves.tell(lost(BATTERY, STATE), "both lost")
        assertEquals(listOf("both lost"), shown())
        saves.tell(SaveReport.Said("the unit", goesOn = true), "the unit, goes on")
        saves.tell(SaveReport.Said("the disk"), "the disk")
        saves.tell(SaveReport.WrittenAgain, "written")
        assertEquals("what is not tried again stays", listOf("the disk", "written"), shown())
        // Also one that waits behind another failure.
        notices.say(Notice(NoticeKind.FAILED, "another", null))
        saves.tell(failed(PROGRESS), "progress, goes on")
        saves.tell(lost(PROGRESS), "progress, lost")
        assertEquals(listOf("another", "progress, lost"), shown())
        // Not suppressed as a repetition, although it is the same moment.
        saves.tell(failed(BATTERY), "battery, goes on")
        assertEquals("battery, goes on", notices.current?.text)
        saves.tell(SaveReport.WrittenAgain, "written")
        assertEquals("written", notices.current?.text)
        saves.tell(failed(BATTERY), "battery, goes on")
        assertEquals("nor is the save written that has failed again", listOf("battery, goes on"), shown())
    }

    /** A disk without the BIOS is a question: the picker opens, and only its answer is told. */
    @Test
    fun a_missing_bios_is_no_failure_before_the_player_has_answered() {
        val app = File("src/main/java/com/doublegate/rustynes/MainActivity.kt").readText()
        val failed = app.substringAfter("libraryVersion++\n                }.onFailure {").substringBefore("\n                }\n            }\n")
        val ask = failed.indexOf("pendingFdsRetry = {")
        assertTrue(failed, ask in 0..<failed.indexOf("say(NoticeKind.FAILED,"))
        assertTrue(failed, "} else {" in failed.substring(ask))
        val answer = app.substringAfter("val fdsBiosPicker = ").substringBefore("LaunchedEffect(pendingFdsRetry)")
        assertEquals("not a BIOS, and none chosen", 2, answer.split("say(NoticeKind.FAILED,").size - 1)
    }

    /** A slot's file work ends when another game may run: its result names the game it was for. */
    @Test
    fun a_slots_result_keeps_its_game() {
        val sheet = File("src/main/java/com/doublegate/rustynes/States.kt").readText()
        val works = sheet.split("scope.launch {")
        assertEquals("save, load and delete", 4, works.size)
        for (work in works.dropLast(1)) assertTrue("before it begins", "val game = emulator.noticeGame" in work.substringAfterLast("onClick = {"))
        val told = Regex("""onStatus\(NoticeKind\.[^\n]*""").findAll(sheet).map { it.value }.toList()
        assertEquals(5, told.size)
        for (one in told) assertTrue(one, Regex("""^onStatus\(NoticeKind\.\w+, "[^"]*", game\)""").containsMatchIn(one))
        val app = File("src/main/java/com/doublegate/rustynes/MainActivity.kt").readText()
        assertTrue("onStatus = { kind, text, game -> say(kind, text, game) }," in app.substringAfter("StatesSheet("))
    }

    /** The last frame of a closed game took the library's place (v3.8.3). */
    @Test
    fun a_closed_games_last_frame_is_not_shown() {
        val app = File("src/main/java/com/doublegate/rustynes/MainActivity.kt").readText()
        val check = app.indexOf("if (ran == null || emulator.controller !== ctrl) {")
        assertTrue(check in 0..<app.indexOf("if (producedFrame) {", check))
    }

    /** Each of the four, and each way a game ends, goes through the reports. */
    @Test
    fun no_save_fails_in_silence() {
        val app = File("src/main/java/com/doublegate/rustynes/MainActivity.kt").readText()
        for (thing in listOf("BATTERY", "DISK")) assertTrue(thing, "SavedThing.$thing" in app)
        assertEquals("every write of the progress", app.split("RaProgressStore.save(").size, app.split("keepProgress(").size)
        for (silent in listOf("battery save failed", "FDS disk save failed", "was not kept\", it")) assertFalse(silent, silent in app)
        val publish = app.substringAfter("private fun publishRom(").substringBefore("\n}\n")
        val order = listOf("outgoingSaves?.ending()", "keepProgress(outgoingCtrl", "outgoing?.keep(context)", "FdsSaves.finalFlush(", "outgoingSaves.ended()")
        val at = order.map(publish::indexOf)
        assertEquals("each is there", emptyList<String>(), order.filterIndexed { i, _ -> at[i] < 0 })
        assertEquals(at.sorted(), at)
        val close = app.substringAfter("fun endRom() {")
        assertTrue(close.indexOf("saves?.ending()") in 0..<close.indexOf("raSaveProgress()"))
        val release = app.substringAfter("fun releaseSaves(").substringBefore("\n    }\n")
        assertTrue(release.indexOf("FdsSaves.close(") in 0..<release.indexOf("saves.ended()"))
        val reports = File("src/main/java/com/doublegate/rustynes/SaveReports.kt").readText()
        assertTrue("in the language of the app", "createConfigurationContext(context.resources.configuration)" in reports)
        assertTrue("the Datach's memory", "ctrl.storeMainUnit().also(saves::sharedWrote)" in app)
        assertTrue("one for each opening", "val saves = SaveSession(" in app.substringAfter("private fun prepareRom("))
        assertTrue("none in the place of another", "listOfNotNull(attached.notice, sharedNotice, diskNotice)" in app)
        assertTrue("for (text in prepared.notices + " in publish)
    }

    /** v3.8.4: before a game ends the player is asked about what fails, and not told beside it. */
    @Test
    fun what_would_be_lost_is_asked_about_and_told_by_nobody_else() {
        assertEquals("nothing", null, reports.trouble())
        reports.quietly {
            reports.wrote(BATTERY, full)
            reports.wrote(PROGRESS, full)
            reports.sharedWrote("the adapter's memory was not stored")
        }
        assertEquals("the question tells it", emptyList<SaveReport>(), taken())
        val both = SaveReport.Lost(mapOf(BATTERY to full, PROGRESS to full), listOf("the adapter's memory was not stored"))
        assertEquals(both, reports.trouble())
        // The game goes on, and the storage has room again.
        reports.wrote(BATTERY, null)
        reports.wrote(PROGRESS, null)
        assertEquals(emptyList<SaveReport>(), taken())
        reports.sharedWrote(null)
        assertEquals("it was asked about", listOf(SaveReport.WrittenAgain), taken())
        assertEquals(null, reports.trouble())
        // And what fails after the question is told as ever, also when the writes threw.
        runCatching { reports.quietly { error("a panic of the bridge") } }
        reports.wrote(DISK, full)
        assertEquals(listOf(failed(DISK)), taken())
        assertEquals("known before it was asked", SaveReport.Lost(mapOf(DISK to full), emptyList()), reports.trouble())
    }

    /** The place in the game is no progress: nobody is asked, and it is told as ever. */
    @Test
    fun the_automatic_state_is_told_and_not_asked_about() {
        reports.quietly { reports.wrote(STATE, full) }
        assertEquals(listOf(failed(STATE)), taken())
        assertEquals(null, reports.trouble())
    }
}
