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

    private fun lost(thing: SavedThing, over: Boolean = false) = SaveReport.NotWritten(thing, full, over)

    /** Once when it begins and once when all of it is over. */
    @Test
    fun a_row_of_failures_is_told_at_both_ends() {
        reports.wrote(BATTERY, null)
        assertEquals("nothing to tell of a write", emptyList<SaveReport>(), taken())
        repeat(100) { reports.wrote(BATTERY, full) }
        repeat(100) { reports.wrote(STATE, full) }
        assertEquals(listOf(lost(BATTERY), lost(STATE)), taken())
        reports.wrote(BATTERY, null)
        assertEquals("the state is still not kept", emptyList<SaveReport>(), taken())
        repeat(3) { reports.wrote(STATE, null) }
        assertEquals(listOf(SaveReport.WrittenAgain), taken())
        reports.wrote(BATTERY, full)
        assertEquals("a new row", listOf(lost(BATTERY)), taken())
    }

    /** What fails as a game is closed is lost, and that is told, once. */
    @Test
    fun a_failure_at_the_end_is_a_loss() {
        reports.wrote(BATTERY, full)
        assertEquals(listOf(lost(BATTERY)), taken())
        reports.ending()
        reports.wrote(PROGRESS, full)
        reports.wrote(BATTERY, full)
        reports.wrote(DISK, full)
        assertEquals("told when it is settled", emptyList<SaveReport>(), taken())
        reports.ended()
        assertEquals(listOf(BATTERY, PROGRESS, DISK).map { lost(it, over = true) }, taken())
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

    /** The same game opened again while its last session still writes, and says the same. */
    @Test
    fun a_late_write_is_told_of_its_own_session() {
        val notices = Notices { 0L }
        fun session(): SaveReports {
            val cards = SaveNotices(notices, NoticeGame("a", "A"))
            return SaveReports { cards.tell(it, if (it is SaveReport.NotWritten && it.over) "lost" else "goes on") }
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
        saves.tell(lost(BATTERY), "battery, goes on")
        saves.tell(lost(STATE), "state, goes on")
        saves.tell(lost(BATTERY, over = true), "battery, lost")
        saves.tell(lost(STATE, over = true), "state, lost")
        assertEquals(listOf("battery, lost", "state, lost"), shown())
        // Also one that waits behind another failure.
        notices.say(Notice(NoticeKind.FAILED, "another", null))
        saves.tell(lost(PROGRESS), "progress, goes on")
        saves.tell(lost(PROGRESS, over = true), "progress, lost")
        assertEquals(listOf("another", "progress, lost"), shown())
        // Not suppressed as a repetition, although it is the same moment.
        saves.tell(lost(BATTERY), "battery, goes on")
        assertEquals("battery, goes on", notices.current?.text)
        saves.tell(SaveReport.WrittenAgain, "written")
        assertEquals("written", notices.current?.text)
        saves.tell(lost(BATTERY), "battery, goes on")
        assertEquals(listOf("battery, goes on", "written"), shown())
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
        assertEquals(order.map(publish::indexOf).sorted(), order.map(publish::indexOf))
        val close = app.substringAfter("fun closeRom() {")
        assertTrue(close.indexOf("saves?.ending()") in 0..<close.indexOf("raSaveProgress()"))
        val release = app.substringAfter("fun releaseSaves(").substringBefore("\n    }\n")
        assertTrue(release.indexOf("FdsSaves.close(") in 0..<release.indexOf("saves.ended()"))
        val reports = File("src/main/java/com/doublegate/rustynes/SaveReports.kt").readText()
        assertTrue("in the language of the app", "createConfigurationContext(context.resources.configuration)" in reports)
        assertTrue("the Datach's memory", "ctrl.storeMainUnit()?.let(saves::failed)" in app)
        assertTrue("one for each opening", "val saves = SaveSession(" in app.substringAfter("private fun prepareRom("))
        assertTrue("none in the place of another", "listOfNotNull(attached.notice, sharedNotice, diskNotice)" in app)
        assertTrue("for (text in prepared.notices + " in publish)
    }
}
