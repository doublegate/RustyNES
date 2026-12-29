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
import uniffi.rustynes_mobile.CloudResume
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
        val by = mapOf<String, (Array<Any?>) -> Any?>("diskIsDirty" to { false }) + answers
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
                AutoState(byteArrayOf(9, ram.toByte()), byteArrayOf(ram.toByte()), "p$ram")
            },
        )
        val file = tmp.newFile("game.sav")
        var state: AutoState? = null
        assertTrue(keepAutoState(ctrl, saver(file), ::fail) { state = it })
        assertArrayEquals(byteArrayOf(1), file.readBytes())
        assertArrayEquals(byteArrayOf(9, 1), state?.state)
        assertEquals("p1", state?.savePrint)
        assertEquals(listOf("autoState", "diskIsDirty"), calls)
    }

    /** A disk write between the disk's file and the state: the two are taken again. */
    @Test
    fun a_disk_written_meanwhile_is_flushed_and_the_state_taken_again() {
        for (writes in 0..4) {
            var disk = 0
            var left = writes
            val file = mutableListOf<Int>()
            val ctrl = bridge(
                "autoState" to {
                    // The game writes just before the state is taken.
                    if (left-- > 0) disk++
                    AutoState(byteArrayOf(disk.toByte()), ByteArray(0), "")
                },
                "diskIsDirty" to { file.last() != disk },
            )
            var state: AutoState? = null
            assertTrue(keepAutoState(ctrl, null, ::fail, flushDisk = { file += disk }) { state = it })
            val same = state!!.state[0].toInt() == file.last()
            assertEquals("a game that never stops writing is not waited for", writes < 3, same)
            assertEquals(minOf(writes, 2) + 1, file.size)
        }
    }

    /** A movie or a netplay session: the player's own save is written, no state is. */
    @Test
    fun a_session_keeps_the_save_and_no_state() {
        val ctrl = bridge("autoState" to { null }, "batteryRam" to { byteArrayOf(7) })
        val file = tmp.newFile("game.sav")
        assertFalse(keepAutoState(ctrl, saver(file), ::fail) { fail(IllegalStateException("a state")) })
        assertArrayEquals(byteArrayOf(7), file.readBytes())
    }

    /** A, then B, then A again: the first A's last write is late, and the second has saved. */
    @Test
    fun a_late_write_does_not_replace_a_later_sessions() {
        val turns = Turns()
        val (first, second) = turns.next() to turns.next()
        val file = mutableListOf<Long>()
        fun write(turn: Long, key: String = "a") = turns.write(key, turn) { file += turn }
        assertTrue(write(first))
        assertTrue(write(second))
        assertFalse(write(first))
        assertTrue("another game's file", write(first, "b"))
        assertEquals(listOf(first, second, first), file)

        // The battery save's own file likewise.
        val save = tmp.newFile("again.sav")
        val (old, new) = saver(save) to saver(save)
        assertTrue(new.flushIfChanged { byteArrayOf(2) })
        assertFalse(old.flushIfChanged { byteArrayOf(1) })
        assertArrayEquals(byteArrayOf(2), save.readBytes())
    }

    /** No battery, a save that may not be written, and a file that fails: a state all the same. */
    @Test
    fun without_a_save_to_write_there_is_still_a_state() {
        val answer: (Array<Any?>) -> Any? = { AutoState(byteArrayOf(9), byteArrayOf(1), "") }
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

    /** The answer to a state from the cloud, of which none goes without a word but a yes. */
    @Test
    fun a_cloud_state_is_answered_and_a_refusal_is_said() {
        class Answering(val answer: () -> ResumeOutcome) : NesControllerInterface by bridge() {
            override fun resumeCloudState(state: ByteArray, saveOnFile: Boolean, synced: String?): CloudResume {
                assertTrue(saveOnFile)
                assertEquals("common", synced)
                return CloudResume(answer(), "theirs")
            }
        }
        fun ask(answer: () -> ResumeOutcome) =
            resumeCloudState(Answering(answer), byteArrayOf(1), saveOnFile = true, synced = "common")
        val taken = ask { ResumeOutcome.RESUMED }
        assertEquals(AutoResume.LOAD to "theirs", taken.resume to taken.savePrint)
        assertNull(taken.resume.notice)
        for ((wanted, answer) in listOf<Pair<AutoResume, () -> ResumeOutcome>>(
            AutoResume.SKIP_OLDER to { ResumeOutcome.SAVE_IS_NEWER },
            AutoResume.SKIP_HARDCORE to { throw MobileException.HardcoreBlocked() },
            AutoResume.SKIP_FAILED to { throw MobileException.SaveState("a movie plays") },
        )) {
            val refused = ask(answer).resume
            assertEquals(wanted, refused)
            assertTrue("$refused is said", refused.notice != null)
        }
    }

    /** What the cloud could cost: the save from before, or one made since; not the file that
     *  a game writes because it began. */
    @Test
    fun a_new_device_has_no_save_to_lose() {
        assertFalse(hasSaveToLose(savedBefore = false, openForMillis = 5_000))
        assertTrue(hasSaveToLose(savedBefore = true, openForMillis = 0))
        assertTrue(hasSaveToLose(savedBefore = false, openForMillis = 600_000))
        val app = File("src/main/java/com/doublegate/rustynes/MainActivity.kt").readText()
        assertFalse("each caller says it", "saveOnFile = true" in app)
        // A game whose cloud copy was not taken sends none over it.
        val pause = app.substringAfter("private fun onPauseSaveState()").substringBefore("override fun onKeyDown")
        assertTrue("!emulator.cloudHeld" in pause.substringBefore("cloudSave.pushSlot("))
    }

    /** No game identified is not "nothing unlocked", and a new session of the same game finds
     *  the old one's progress in the file. */
    @Test
    fun achievement_progress_is_kept_before_the_next_session() {
        val kept = mutableListOf<ByteArray>()
        keepProgress(bridge("raSerializeProgress" to { ByteArray(0) })) { kept += it }
        assertEquals(0, kept.size)
        keepProgress(bridge("raSerializeProgress" to { byteArrayOf(5) })) { kept += it }
        assertArrayEquals(byteArrayOf(5), kept.single())
        keepProgress(bridge("raSerializeProgress" to { byteArrayOf(5) })) { throw IOException("full") }
        val app = File("src/main/java/com/doublegate/rustynes/MainActivity.kt").readText()
        val publish = app.substringAfter("private fun publishRom(").substringBefore("\n}\n")
        val keep = publish.indexOf("keepProgress(outgoingCtrl)")
        assertTrue("on this thread, before the swap", keep in 0..<publish.indexOf("emulator.controller = prepared.ctrl"))
        assertEquals(keep, publish.lastIndexOf("RaProgressStore.save") - "keepProgress(outgoingCtrl) { ".length)
    }

    /** One that waits from a file that failed is not written for a later recording. */
    @Test
    fun a_waiting_movie_does_not_take_the_place_of_a_later_one() {
        val export = MovieExport()
        runCatching { export.write(true, { byteArrayOf(1) }) { throw IOException("full") } }
        var written: ByteArray? = null
        var stopped = false
        val size = export.write(true, { stopped = true; byteArrayOf(2, 2) }) { written = it }
        assertTrue("the running one is ended", stopped)
        assertEquals(2, size)
        assertArrayEquals(byteArrayOf(2, 2), written)
        assertFalse("and the other is over", export.hasMovie(recording = false))

        runCatching { export.write(true, { byteArrayOf(1) }) { throw IOException("full") } }
        export.forget() // a new recording began, or the player threw one away
        assertFalse(export.hasMovie(recording = false))
        val app = File("src/main/java/com/doublegate/rustynes/MainActivity.kt").readText()
        assertEquals(2, app.split("movieExport.forget()").size - 1)
    }

    /** The recording is given away once; a file that fails must not cost it. */
    @Test
    fun a_movie_waits_until_it_is_written() {
        val export = MovieExport()
        var takes = 0
        val stop = { if (takes++ == 0) byteArrayOf(1, 2, 3) else ByteArray(0) }
        assertTrue(export.hasMovie(recording = true))
        val failed = runCatching { export.write(true, stop) { throw IOException("full") } }
        assertTrue(failed.exceptionOrNull() is IOException)
        assertTrue("it waits", export.hasMovie(recording = false))
        var written: ByteArray? = null
        assertEquals(3, export.write(false, stop) { written = it })
        assertArrayEquals(byteArrayOf(1, 2, 3), written)
        assertFalse(export.hasMovie(recording = false))
        assertNull("nothing was recorded", export.write(true, stop) { fail(IllegalStateException("an empty file")) })
    }
}
