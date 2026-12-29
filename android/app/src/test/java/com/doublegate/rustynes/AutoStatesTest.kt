package com.doublegate.rustynes

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import uniffi.rustynes_mobile.AutoState
import uniffi.rustynes_mobile.MobileException
import uniffi.rustynes_mobile.NesControllerInterface
import uniffi.rustynes_mobile.ResumeOutcome
import java.io.File
import java.io.IOException
import java.lang.reflect.Proxy

/**
 * v3.8.3: the order in which the Android app keeps an automatic state, uses a saved login
 * and writes a movie. What a state may replace is decided and tested in the bridge
 * (`rustynes-mobile`'s `resume` module); the bridge here is a stand-in, because its
 * library does not run on the JVM.
 */
class AutoStatesTest {
    @get:Rule
    val tmp = TemporaryFolder()

    private val calls = mutableListOf<String>()

    /** A bridge that answers the named calls and fails the test on any other. */
    private fun bridge(vararg answers: Pair<String, (Array<Any?>) -> Any?>): NesControllerInterface {
        val by = answers.toMap()
        val type = NesControllerInterface::class.java
        return Proxy.newProxyInstance(type.classLoader, arrayOf(type)) { _, method, args ->
            // Kotlin adds a suffix to a method that takes an unsigned number.
            val name = method.name.substringBefore('-')
            calls += name
            by.getValue(name)(args ?: emptyArray())
        } as NesControllerInterface
    }

    private fun fail(e: Throwable): Nothing = throw AssertionError("not expected", e)

    private fun saver(file: File) = BatterySaver(file).also { it.baseline(byteArrayOf(0)) }

    /** The game changes its RAM all the time: file and state come from one call. */
    @Test
    fun the_save_and_the_state_are_of_one_moment() {
        var ram = 0
        val ctrl = bridge(
            "autoState" to {
                ram++
                AutoState(state = byteArrayOf(9, ram.toByte()), battery = byteArrayOf(ram.toByte()))
            },
        )
        val file = tmp.newFile("game.sav")
        var state: ByteArray? = null
        assertTrue(keepAutoState(ctrl, saver(file), ::fail) { state = it })
        assertArrayEquals(byteArrayOf(1), file.readBytes())
        assertArrayEquals(byteArrayOf(9, 1), state)
        assertEquals(listOf("autoState"), calls)
    }

    /** A movie or a netplay session: the player's own save is written, no state is. */
    @Test
    fun a_session_keeps_the_save_and_no_state() {
        val ctrl = bridge("autoState" to { null }, "batteryRam" to { byteArrayOf(7) })
        val file = tmp.newFile("game.sav")
        assertFalse(keepAutoState(ctrl, saver(file), ::fail) { fail(IllegalStateException("a state")) })
        assertArrayEquals(byteArrayOf(7), file.readBytes())
    }

    /** No battery, a save that may not be written, and a file that fails: a state all the same. */
    @Test
    fun without_a_save_to_write_there_is_still_a_state() {
        val answer: (Array<Any?>) -> Any? = { AutoState(byteArrayOf(9), byteArrayOf(1)) }
        val off = saver(tmp.newFile("off.sav")).also { it.disable() }
        for (saver in listOf(null, off)) {
            var kept = 0
            assertTrue(keepAutoState(bridge("autoState" to answer), saver, ::fail) { kept++ })
            assertEquals(1, kept)
        }
        var failures = 0
        val broken = saver(File(tmp.newFile("a file"), "below it.sav"))
        assertTrue(keepAutoState(bridge("autoState" to answer), broken, { failures++ }) {})
        assertEquals(1, failures)
        assertFalse(keepAutoState(bridge("autoState" to answer), null, { failures++ }) { throw IOException() })
        assertEquals(2, failures)
    }

    @Test
    fun the_bridges_answer_becomes_what_the_player_is_told() {
        // Written out: a Proxy may not throw the bridge's own exceptions.
        class Answering(val answer: () -> ResumeOutcome) : NesControllerInterface by bridge() {
            override fun resumeAutoState(state: ByteArray, saveOnFile: Boolean) = answer()
        }
        fun resume(answer: () -> ResumeOutcome) =
            resumeAutoState(Answering(answer), byteArrayOf(1), saveOnFile = true)
        assertEquals(AutoResume.LOAD, resume { ResumeOutcome.RESUMED })
        val older = resume { ResumeOutcome.SAVE_IS_NEWER }
        assertEquals(AutoResume.SKIP_OLDER, older)
        assertEquals(R.string.notice_older_resume, older.notice)
        assertEquals(AutoResume.SKIP_HARDCORE, resume { throw MobileException.HardcoreBlocked() })
        assertEquals(AutoResume.NONE, resume { throw MobileException.SaveState("another version") })
    }

    /** Each game's controller is told whether hardcore is wanted, and then logged in. */
    @Test
    fun a_saved_login_is_used_for_every_game() {
        repeat(2) {
            var given: List<Any?> = emptyList()
            val ctrl = bridge(
                "raInit" to { a -> a[0] },
                "raLoginToken" to { a -> given = a.toList(); Unit },
            )
            calls.clear()
            startSavedLogin(ctrl, "bob", "tok", hardcore = true, ::fail)
            assertEquals(listOf("raInit", "raLoginToken"), calls)
            assertEquals(listOf("bob", "tok"), given)
        }
        // And the app does so where it opens a game, not once when it starts.
        val app = File("src/main/java/com/doublegate/rustynes/MainActivity.kt").readText()
        val open = app.substringAfter("private fun prepareRom(").substringBefore("private fun publishRom(")
        val codes = open.indexOf("ctrl.cheatAddGenie(code)")
        val login = open.indexOf("startSavedLogin(ctrl")
        assertTrue("$codes, $login", codes in 0..<login)
        assertFalse("raLoginToken(" in app)
    }

    /** The recording is given away once; a file that fails must not cost it. */
    @Test
    fun a_movie_waits_until_it_is_written() {
        val export = MovieExport()
        var takes = 0
        val stop = { if (takes++ == 0) byteArrayOf(1, 2, 3) else ByteArray(0) }
        assertTrue(export.hasMovie(recording = true))
        val failed = runCatching { export.write(stop) { throw IOException("full") } }
        assertTrue(failed.exceptionOrNull() is IOException)
        assertTrue("it waits", export.hasMovie(recording = false))
        var written: ByteArray? = null
        assertEquals(3, export.write(stop) { written = it })
        assertArrayEquals(byteArrayOf(1, 2, 3), written)
        assertFalse(export.hasMovie(recording = false))
        assertNull("nothing was recorded", export.write(stop) { fail(IllegalStateException("an empty file")) })
    }
}
