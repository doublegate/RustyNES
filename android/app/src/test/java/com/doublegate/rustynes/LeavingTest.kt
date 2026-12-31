package com.doublegate.rustynes

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

/** v3.8.4: a game that cannot be saved is ended by the player's word alone ([Leaving]). */
class LeavingTest {
    private val leaving = Leaving()
    private val done = mutableListOf<String>()

    private fun leave(why: String?, then: String) = leaving.leave({ why }) { done += then }

    @Test
    fun a_saved_game_ends_without_a_question() {
        leave(null, "closed")
        assertEquals(listOf("closed"), done)
        assertEquals(null, leaving.question)
    }

    @Test
    fun an_unsaved_one_stays_until_the_player_lets_it_go() {
        leave("full", "closed")
        assertEquals("full", leaving.question?.why)
        assertEquals("it is still there", emptyList<String>(), done)
        leaving.settle()
        assertEquals("the player plays on", null, leaving.question)
        assertEquals(emptyList<String>(), done)
        leaving.lose()
        assertEquals("nothing is asked, so nothing is lost", emptyList<String>(), done)
        // It can be closed at any later time, whether the storage has room again or not.
        repeat(3) {
            leave("full", "closed")
            leaving.lose()
            leaving.lose() // a second tap on the way out
        }
        assertEquals(List(3) { "closed" }, done)
        leave(null, "saved")
        assertEquals("saved", done.last())
    }

    /** A file from another app comes while the question is open. */
    @Test
    fun there_is_one_question_and_it_is_the_last() {
        leave("full", "closed")
        leaving.ask("still full") { done += "opened" }
        assertEquals("still full", leaving.question?.why)
        leaving.lose()
        assertEquals(listOf("opened"), done)
        assertEquals(null, leaving.question)
        // Saved after all: the other game opens, and the question about this one goes.
        leave("full", "closed")
        leave(null, "opened")
        assertEquals(null, leaving.question)
        leaving.lose()
        assertEquals(listOf("opened", "opened"), done)
    }

    /** What the player answers can lead to the next question. */
    @Test
    fun an_answer_may_ask_again() {
        leave("full", "closed")
        leaving.settle()
        leaving.ask("first") { leaving.ask("second") { done += "ended" } }
        leaving.lose()
        assertEquals("second", leaving.question?.why)
        leaving.lose()
        assertEquals(listOf("ended"), done)
    }

    /** Every way by which the player ends a game in the app asks first. */
    @Test
    fun no_game_is_ended_past_the_question() {
        val app = File("src/main/java/com/doublegate/rustynes/MainActivity.kt").readText()
        val shell = app.substringAfter("fun leaveGame(then: () -> Unit) {")
        assertEquals("only declared and asked for", 2, shell.split("endRom").size - 1)
        assertTrue("leaveGame(::endRom)" in shell)
        for (end in listOf("AppCompatDelegate.setApplicationLocales(locales)", "host.completeFlexibleUpdate()", "activity?.finish()")) {
            assertEquals(end, 1, shell.split(end).size - 1)
            assertTrue(end, "leaveGame { $end }" in shell)
        }
        // Another game: the question is thrown out of the opening and asked by it.
        val open = app.substringAfter("fun openRom(uri").substringBefore("LaunchedEffect")
        assertTrue("takeUnless { lose }?.let { throw NotSaved(it) }" in open)
        assertTrue("emulator.leaving.ask(it.why) { openRom(uri, name, read, errPrefix, lose = true) }" in open)
        assertTrue("the question goes with its game", "emulator.leaving.settle()" in open.substringAfter("publishRom("))
        // A tile or a widget gives the activity another intent, and the system goes by the task's.
        assertTrue("taskInfo?.baseIntent" in shell && "activity?.intent" !in shell)
        // It is kept with the game, and one dialog shows it.
        assertTrue("val leaving = Leaving()" in app.substringAfter("class EmulatorHandle").substringBefore("\n}\n"))
        assertEquals(1, app.split("emulator.leaving.question").size - 1)
    }

    @Test
    fun back_ends_a_game_where_the_system_finishes_the_activity() {
        assertTrue(backEndsTheGame(sdk = 30, isRoot = true, fromLauncher = true))
        assertFalse("it goes to the background", backEndsTheGame(sdk = 31, isRoot = true, fromLauncher = true))
        assertTrue("opened from a file", backEndsTheGame(sdk = 36, isRoot = true, fromLauncher = false))
        assertTrue("on top of another app", backEndsTheGame(sdk = 36, isRoot = false, fromLauncher = true))
    }
}
