// SPDX-License-Identifier: GPL-3.0-or-later
package com.doublegate.rustynes

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.rustynes_mobile.NesControllerInterface
import java.io.File
import java.io.IOException
import java.lang.reflect.Proxy
import java.util.concurrent.CountDownLatch
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread

/** The automatic state in the cloud (v3.8.3): `docs/android.md` has the table and the rules. */
class CloudSyncTest {
    private object Unused {
        val bridge = Proxy.newProxyInstance(
            NesControllerInterface::class.java.classLoader,
            arrayOf(NesControllerInterface::class.java),
        ) { _, method, _ -> throw AssertionError("not expected: ${method.name}") } as NesControllerInterface
    }

    /** A device: a console that runs a state, and its files. */
    private class Device(var running: ByteArray, var slot: ByteArray? = null) :
        NesControllerInterface by Unused.bridge, CloudFiles {
        override var ours = emptyList<String>()
        var full = false
        var forgets = false
        var refuses = false

        override fun loadState(data: ByteArray) {
            if (refuses) throw IllegalStateException("another version")
            running = data.copyOf()
        }

        override fun addOurs(hash: String): Boolean {
            if (forgets) return false
            ours = withHash(ours, hash)
            return true
        }

        override fun slot() = slot

        /** What the app does when it leaves the screen, and what taking a copy does. */
        override fun store(): Boolean {
            if (full) throw IOException("full")
            slot = running.copyOf()
            return true
        }

        fun opened() = CloudSync(this, this)
        fun asking() = opened().also { it.ask() }
        fun plays(to: ByteArray) {
            running = to
            store()
        }
    }

    private class Cloud(var copy: ByteArray = ByteArray(0)) {
        /** What `play/CloudSave.kt` does with a push. */
        fun receive(push: Push): Sent =
            if (push.mayReplace(copy)) Sent.YES.also { copy = push.bytes } else Sent.REFUSED

        fun receive(sync: CloudSync): Sent? = sync.startPush()?.let { push -> receive(push).also { sync.sent(it) } }

        fun answer() = copy.takeIf { it.isNotEmpty() }
    }

    private fun state(save: Int, moment: Int) = byteArrayOf(save.toByte(), moment.toByte())

    /** The documented table, cell by cell. */
    @Test
    fun every_event_does_what_the_document_says() {
        val lines = File("../../docs/android.md").readLines()
        val head = lines.indexOfFirst { it.startsWith("| event | `FREE`") }
        fun cells(line: String) = line.trim('|', ' ').split("|").map { it.trim() }
        val columns = cells(lines[head]).drop(1).map { CloudState.valueOf(it.trim('`')) }
        assertEquals(CloudState.entries, columns)
        val rows = lines.drop(head + 2).takeWhile { it.startsWith("|") }.map(::cells)
        assertEquals(CloudEvent.entries, rows.map { CloudEvent.valueOf(it[0].substring(1).substringBefore('`')) })
        for (row in rows) {
            val event = CloudEvent.valueOf(row[0].substring(1).substringBefore('`'))
            for ((state, cell) in columns.zip(row.drop(1))) {
                val next = if (cell == "-") null else CloudState.valueOf(cell.trim('`'))
                assertEquals("$event in $state", next, state.after(event))
            }
        }
        // And only in FREE is anything sent.
        for (way in listOf<(CloudSync) -> Unit>({ it.ask() }, { it.conflict() }, { it.end() })) {
            val sync = Device(state(1, 1), slot = state(1, 1)).opened()
            way(sync)
            assertNull("${sync.state}", sync.startPush())
        }
    }

    /** The console is not touched by an answer, whatever this device has: a save or none, the
     *  same save, no state at all. (The bridge here fails the test on any other call.) */
    @Test
    fun a_copy_of_another_device_is_always_a_question() {
        val theirs = state(5, 5)
        for (slot in listOf(null, state(1, 1), state(5, 1))) {
            val device = Device(state(1, 7), slot)
            val cloud = Cloud(theirs)
            val sync = device.asking()
            assertNull("not while it asks", cloud.receive(sync))
            assertTrue(sync.arrived(cloud.answer()))
            assertArrayEquals(state(1, 7), device.running)
            assertEquals(CloudState.HELD to emptyList<String>(), sync.state to device.ours)
            assertNull("nor is anything sent", cloud.receive(sync))
            // Not answered: asked again the next time.
            assertTrue(device.asking().arrived(theirs))
        }
    }

    /** Two devices in turn, each of which takes what the other sent. */
    @Test
    fun two_devices_take_turns() {
        val cloud = Cloud()
        val a = Device(state(1, 1))
        val b = Device(state(0, 0))
        for (round in 1..3) {
            for ((device, save) in listOf(a to round * 2, b to round * 2 + 1)) {
                val sync = device.asking()
                if (sync.arrived(cloud.answer())) {
                    assertEquals(AutoResume.LOAD, sync.take(cloud.copy))
                    assertArrayEquals(cloud.copy, device.slot)
                }
                assertEquals(CloudState.FREE, sync.state)
                device.plays(state(save, 9))
                assertEquals(Sent.YES, cloud.receive(sync))
            }
        }
    }

    /** This device's own copy is no question and does not come back over later progress,
     *  whenever it is met: the outcome of its push came, has not come yet, or was a failure
     *  that was none. */
    @Test
    fun its_own_copy_is_known_again() {
        for (outcome in listOf(Sent.YES, null, Sent.FAILED)) {
            val device = Device(state(1, 1), slot = state(1, 1))
            val first = device.opened()
            val push = first.startPush()!!
            assertTrue("known before it leaves", sha256Hex(push.bytes) in device.ours)
            val cloud = Cloud(push.bytes)
            outcome?.let(first::sent)
            device.plays(state(1, 2))
            first.end()
            val next = device.asking()
            assertFalse("$outcome", next.arrived(cloud.answer()))
            assertEquals(CloudState.FREE, next.state)
            assertArrayEquals(state(1, 2), device.running)
            if (outcome == null) assertFalse(first.sent(Sent.YES))
            assertEquals(Sent.YES, cloud.receive(next))
        }
        // Nor is one that is in the slot, sent before v3.8.3 remembered it.
        val device = Device(state(1, 1), slot = state(1, 1))
        assertFalse(device.asking().arrived(state(1, 1)))
        device.plays(state(1, 2))
        assertFalse(device.asking().arrived(state(1, 1)))
    }

    /** A mark that is not on the drive is not one, though SharedPreferences goes on remembering it. */
    @Test
    fun a_mark_that_was_not_written_is_forgotten() {
        for (old in listOf(null, "a,b")) {
            var inMemory = old
            assertFalse(noted(old, "a,b,c") { inMemory = it; false })
            assertEquals(old, inMemory)
            assertTrue(noted(old, "a,b,c") { inMemory = it; true })
            assertEquals("a,b,c", inMemory)
        }
    }

    /** The player keeps this device's: that copy of the cloud may go now, but only that one. */
    @Test
    fun a_choice_is_about_the_copy_that_was_asked_about() {
        for (another in listOf(false, true)) {
            val device = Device(state(2, 2), slot = state(2, 2))
            val cloud = Cloud(state(8, 8))
            val sync = device.asking()
            assertTrue(sync.arrived(cloud.answer()))
            // Not noted: that is said, and the question stands.
            device.forgets = true
            assertFalse(sync.keepMine(state(8, 8)))
            assertEquals(CloudState.HELD, sync.state)
            device.forgets = false
            assertTrue(sync.keepMine(state(8, 8)))
            if (another) cloud.copy = state(9, 9)
            assertEquals(if (another) Sent.REFUSED else Sent.YES, cloud.receive(sync))
            assertArrayEquals(if (another) state(9, 9) else state(2, 2), cloud.copy)
            assertEquals(if (another) CloudState.HELD else CloudState.FREE, sync.state)
            assertNull("the question is settled, or is another", sync.take(state(8, 8)).takeIf { !another })
        }
    }

    /** A copy that did not get into the game or into the files was not taken: nothing is sent
     *  over it, and it can still be given up. */
    @Test
    fun a_copy_that_was_not_stored_was_not_taken() {
        for (expected in listOf(AutoResume.NOT_STORED, AutoResume.SKIP_FAILED)) {
            val device = Device(state(1, 1), slot = state(1, 1))
            val cloud = Cloud(state(5, 5))
            device.full = expected == AutoResume.NOT_STORED
            device.refuses = !device.full
            val sync = device.asking()
            assertTrue(sync.arrived(cloud.answer()))
            assertEquals(expected, sync.take(cloud.copy))
            assertNotNull("said", expected.notice)
            assertEquals(CloudState.HELD to emptyList<String>(), sync.state to device.ours)
            device.full = false
            device.store()
            assertNull(cloud.receive(sync))
            // Asked again, unless the game went on from it and it reached the files after all.
            val stored = expected == AutoResume.NOT_STORED
            assertEquals(!stored, device.asking().arrived(cloud.answer()))
            sync.keepMine(cloud.copy)
            assertEquals(Sent.YES, cloud.receive(sync))
        }
    }

    /** What cannot be remembered is not done: a push would come back as a stranger's copy. */
    @Test
    fun nothing_is_sent_or_settled_that_cannot_be_remembered() {
        val device = Device(state(1, 1), slot = state(1, 1))
        device.forgets = true
        assertNull(device.opened().startPush())
        val sync = device.asking()
        assertTrue(sync.arrived(state(5, 5)))
        sync.keepMine(state(5, 5))
        assertEquals(CloudState.HELD, sync.state)
        assertEquals(AutoResume.NOT_STORED, sync.take(state(5, 5)))
        assertEquals(CloudState.HELD, sync.state)
        device.forgets = false
        sync.keepMine(state(5, 5))
        assertEquals(CloudState.FREE, sync.state)
    }

    /** The answer never came (no network); another device had sent meanwhile. */
    @Test
    fun a_push_finds_a_copy_that_no_answer_told_of() {
        val device = Device(state(1, 1), slot = state(1, 1))
        val cloud = Cloud(state(5, 5))
        val sync = device.asking()
        assertFalse(sync.arrived(null))
        assertEquals(Sent.REFUSED, cloud.receive(sync))
        assertArrayEquals(state(5, 5), cloud.copy)
        assertNull("nor again", cloud.receive(sync))
        assertTrue(device.asking().arrived(cloud.answer()))
    }

    /** One push at a time; the state kept during it goes after it. */
    @Test
    fun a_second_push_waits_for_the_first() {
        val device = Device(state(1, 1), slot = state(1, 1))
        val sync = device.opened()
        val first = sync.startPush()!!
        device.slot = state(1, 2)
        assertNull(sync.startPush())
        assertTrue("another waits", sync.sent(Sent.YES))
        val second = sync.startPush()!!
        assertTrue(second.mayReplace(first.bytes))
        assertFalse(sync.sent(Sent.FAILED))
        assertNotNull("tried again later", sync.startPush())
        assertNull(sync.startPush())
        sync.conflict()
        assertFalse("not while it is held", sync.sent(Sent.FAILED))
    }

    /** The game was closed, or opened again: the files are the next opening's. */
    @Test
    fun an_opening_that_has_ended_does_nothing_more() {
        val device = Device(state(1, 1), slot = state(1, 1))
        val old = device.opened()
        old.startPush()
        assertNull(old.startPush())
        old.end()
        assertFalse("what waited is the next one's to send", old.sent(Sent.YES))
        assertNull(old.startPush())
        val held = device.asking()
        assertTrue(held.arrived(state(7, 7)))
        held.end()
        val ours = device.ours
        held.keepMine(state(7, 7))
        assertNull(held.take(state(7, 7)))
        assertFalse(old.ask() || old.conflict() || device.opened().also { it.end() }.arrived(state(8, 8)))
        assertEquals(ours, device.ours)
        assertArrayEquals(state(1, 1), device.running)
    }

    @Test
    fun the_newest_hashes_are_kept() {
        val all = (0..OURS_KEPT).map { "$it" }
        val kept = all.fold(emptyList(), ::withHash)
        assertEquals(all.drop(1), kept)
        assertEquals("used again, and so the newest", "1", withHash(kept, "1").last())
        assertEquals(OURS_KEPT, withHash(kept, "1").size)
    }

    /** What is late for one opening of a game does nothing to the next. */
    @Test
    fun the_app_binds_every_answer_to_its_opening() {
        val app = File("src/main/java/com/doublegate/rustynes/MainActivity.kt").readText()
        val step = app.substringAfter("private suspend fun takeCloudCopy(").substringBefore("\n}\n")
        val gate = step.indexOf("emulator.gate.step {")
        assertTrue(gate in 0..<step.indexOf("if (emulator.session === session) answer ="))
        assertEquals("not past the gate", 2, app.split(".cloud.take(").size)
        val end = app.substringAfter("var session: GameSession?").substringBefore("GameGate()")
        assertTrue("field?.cloud?.end()" in end)
        for (closed in app.split("emulator.releaseSaves(context)").drop(1)) {
            assertTrue("in the same step", "emulator.controller = null" in closed.substringBefore("\n            }"))
        }
        assertEquals("open, ask before the end, close, end", 4, app.split("emulator.gate.holding {").size - 1)
        val open = app.substringAfter("fun openRom(uri").substringBefore("LaunchedEffect")
        val held = open.substringAfter("emulator.gate.holding {")
        val order = listOf("emulator.session?.keepAll(context)", "throw NotSaved(it)", "prepareRom(", "check(lose || !older)", "publishRom(").map(held::indexOf)
        assertEquals(order.sorted(), order)
        assertTrue(order[0] > 0)
        val prepares = app.substringAfter("private fun prepareRom(")
        assertTrue("before the disk's save is looked at", prepares.indexOf("mayOpen(sha, ") in 0..<prepares.indexOf("FdsSaves."))
        assertFalse("the slow read comes before", "read()" in held)
        assertTrue("one at a time", "opening.withLock {" in open.substringBefore("read() to name()"))
        // Stopped, the state is kept again also when the player paused it since.
        val stop = app.substringAfter("override fun onStop()").substringBefore("override fun onStart()")
        assertTrue("onPauseSaveState()" in stop && "return" !in stop)
        val play = File("src/play/java/com/doublegate/rustynes/CloudSave.kt").readText()
        val push = play.substringAfter("fun pushSlot(").substringBefore("fun pullSlot(")
        assertTrue(push.indexOf("push.mayReplace(there)") in 0..<push.indexOf("snapshotContents.writeBytes("))
        // On the drive before the push leaves.
        val book = File("src/main/java/com/doublegate/rustynes/CloudMarks.kt").readText()
        assertTrue(".commit()" in book && ".apply()" !in book)
    }

    /** No frame between the last write of a game and the opening of the next. */
    @Test
    fun a_held_game_stands_still() {
        val gate = GameGate()
        val frames = AtomicInteger()
        val stop = AtomicBoolean()
        val running = CountDownLatch(1)
        val loop = thread {
            while (!stop.get()) {
                gate.step {
                    Thread.sleep(1) // a frame is under way when it is asked to stand still
                    frames.incrementAndGet()
                }
                running.countDown()
            }
        }
        running.await()
        repeat(5) {
            gate.holding {
                val then = frames.get()
                assertNull(gate.step { 1 })
                gate.holding { Thread.sleep(5) }
                assertNull("the outer one still holds", gate.step { 1 })
                assertEquals(then, frames.get())
            }
            Thread.sleep(3)
        }
        runCatching { gate.holding { throw IOException("not a ROM") } }
        assertEquals("goes on after a failure", 1, gate.step { 1 })
        stop.set(true)
        loop.join()
    }
}
