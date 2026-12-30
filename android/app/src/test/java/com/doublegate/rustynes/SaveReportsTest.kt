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

    private fun lost(sha: String, thing: SavedThing, over: Boolean = false) = SaveReport.NotWritten(sha, thing, full, over)

    /** Once when it begins and once when all of it is over, for each game. */
    @Test
    fun a_row_of_failures_is_told_at_both_ends() {
        reports.wrote("a", BATTERY, null)
        assertEquals("nothing to tell of a write", emptyList<SaveReport>(), taken())
        repeat(100) { reports.wrote("a", BATTERY, full) }
        reports.wrote("b", BATTERY, full)
        repeat(100) { reports.wrote("a", STATE, full) }
        assertEquals(listOf(lost("a", BATTERY), lost("b", BATTERY), lost("a", STATE)), taken())
        reports.wrote("a", BATTERY, null)
        assertEquals("the state is still not kept", emptyList<SaveReport>(), taken())
        repeat(3) { reports.wrote("a", STATE, null) }
        assertEquals(listOf(SaveReport.WrittenAgain("a")), taken())
        reports.wrote("a", BATTERY, full)
        assertEquals("a new row", listOf(lost("a", BATTERY)), taken())
    }

    /** What fails as a game is closed is lost, and that is told, once. */
    @Test
    fun a_failure_at_the_end_is_a_loss() {
        reports.wrote("a", BATTERY, full)
        assertEquals(listOf(lost("a", BATTERY)), taken())
        reports.ending("a")
        reports.wrote("a", PROGRESS, full)
        reports.wrote("a", BATTERY, full)
        reports.wrote("a", DISK, full)
        assertEquals("told when it is settled", emptyList<SaveReport>(), taken())
        reports.ended("a")
        assertEquals(listOf(BATTERY, PROGRESS, DISK).map { lost("a", it, over = true) }, taken())
        reports.ended("a")
        assertEquals(emptyList<SaveReport>(), taken())
        // The next session of the game begins anew.
        reports.wrote("a", BATTERY, full)
        assertEquals(listOf(lost("a", BATTERY)), taken())
    }

    /** The last write went well after all. */
    @Test
    fun a_write_that_works_at_the_end_loses_nothing() {
        reports.wrote("a", BATTERY, full)
        taken()
        reports.ending("a")
        reports.wrote("a", BATTERY, null)
        reports.ended("a")
        assertEquals(listOf(SaveReport.WrittenAgain("a")), taken())
        // Opened again while its last session was ending: what fails is tried again.
        reports.ending("a")
        reports.begins("a")
        reports.wrote("a", STATE, full)
        assertEquals(listOf(lost("a", STATE)), taken())
    }

    @Test
    fun a_full_storage_is_known_by_its_reason() {
        assertTrue(isStorageFull(full))
        assertTrue(isStorageFull(IOException("the save", full)))
        assertTrue(isStorageFull(IOException("EDQUOT")))
        assertFalse(isStorageFull(IOException("Permission denied")))
        assertFalse(isStorageFull(IOException()))
    }

    /** Each of the four, and each way a game ends, goes through the reports. */
    @Test
    fun no_save_fails_in_silence() {
        val app = File("src/main/java/com/doublegate/rustynes/MainActivity.kt").readText()
        for (thing in listOf("BATTERY", "DISK")) assertTrue(thing, "SavedThing.$thing" in app)
        assertEquals("every write of the progress", app.split("RaProgressStore.save(").size, app.split("keepProgress(").size)
        for (silent in listOf("battery save failed", "FDS disk save failed", "was not kept\", it")) assertFalse(silent, silent in app)
        val publish = app.substringAfter("private fun publishRom(").substringBefore("\n}\n")
        val order = listOf("reports.ending(outgoingSha)", "keepProgress(outgoingCtrl", "outgoing?.keep(context)", "FdsSaves.finalFlush(", "reports.ended(outgoingSha)")
        assertEquals(order.map(publish::indexOf).sorted(), order.map(publish::indexOf))
        val close = app.substringAfter("fun closeRom() {")
        assertTrue(close.indexOf("reports::ending") in 0..<close.indexOf("raSaveProgress()"))
        val release = app.substringAfter("fun releaseSaves(").substringBefore("\n    }\n")
        assertTrue(release.indexOf("FdsSaves.close(") in 0..<release.indexOf("reports.ended(sha)"))
        assertTrue("Saving.begins(context, prepared.sha, prepared.name, emulator.notices)" in publish)
    }
}
