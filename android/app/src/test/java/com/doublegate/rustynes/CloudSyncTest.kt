// SPDX-License-Identifier: GPL-3.0-or-later
package com.doublegate.rustynes

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import uniffi.rustynes_mobile.CloudResume
import uniffi.rustynes_mobile.NesControllerInterface
import uniffi.rustynes_mobile.ResumeOutcome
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

    /**
     * A device with a cloud. A state is a save and a moment, two bytes, and the console
     * answers by the bridge's rule (`resume.rs`, which has its own tests).
     */
    private class Device(var running: ByteArray, var slot: ByteArray? = null) :
        NesControllerInterface by Unused.bridge, CloudFiles {
        override var marks = CloudMarks()
        val writes = mutableListOf<String>()
        var full = false
        var refuses = false
        var openFor = 0L

        override fun resumeCloudState(state: ByteArray, somethingToLose: Boolean, synced: String?): CloudResume {
            if (refuses) throw IllegalStateException("another version")
            val same = state[0] == running[0] || synced == "save ${running[0]}"
            val loads = !somethingToLose || same
            if (loads) running = state.copyOf()
            return CloudResume(if (loads) ResumeOutcome.RESUMED else ResumeOutcome.SAVE_IS_NEWER, "save ${state[0]}")
        }

        override fun slot() = slot?.let { KeptState(it, "save ${it[0]}") }

        /** What the app does when it leaves the screen, and what taking a copy does. */
        override fun store(): ByteArray? {
            writes += "files"
            if (full) throw IOException("full")
            return running.copyOf().also { slot = it }
        }

        fun opened(unsent: Boolean = true) = CloudSync(this, this, unsent) { openFor }
    }

    private class Cloud(var copy: ByteArray = ByteArray(0)) {
        /** What `play/CloudSave.kt` does with a push. */
        fun receive(sync: CloudSync): Sent? {
            val push = sync.startPush() ?: return null
            val outcome = if (push.mayReplace(copy)) Sent.YES.also { copy = push.bytes } else Sent.REFUSED
            sync.sent(outcome)
            return outcome
        }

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
        val ways = listOf<(CloudSync) -> Unit>(
            { it.ask() },
            { it.conflict() },
            { it.ask(); it.postponed() },
        )
        for (way in ways) {
            val sync = Device(state(1, 1), slot = state(1, 1)).opened()
            way(sync)
            assertNull("${sync.state}", sync.startPush())
        }
    }

    /** Two devices in turn: each takes what the other sent, and no question is asked. */
    @Test
    fun two_devices_take_turns_without_a_question() {
        val cloud = Cloud()
        val a = Device(state(1, 1))
        val b = Device(state(0, 0))
        for (round in 1..3) {
            for ((device, save) in listOf(a to round * 2, b to round * 2 + 1)) {
                val sync = device.opened(unsent = device.slot != null)
                sync.ask()
                val answer = sync.arrived(cloud.answer())
                assertTrue("$round: $answer", answer == null || answer == AutoResume.LOAD)
                if (answer != null) assertArrayEquals(cloud.copy, device.slot)
                assertEquals(CloudState.FREE, sync.state)
                device.running = state(save, 9)
                device.store()
                assertEquals(Sent.YES, cloud.receive(sync))
                assertNull("nothing new to send", cloud.receive(sync))
            }
        }
    }

    /** The copy this device sent last is no news, however far it has gone on from it. */
    @Test
    fun its_own_copy_does_not_come_back_over_later_progress() {
        val cloud = Cloud()
        val device = Device(state(1, 1))
        device.store()
        assertEquals(Sent.YES, cloud.receive(device.opened()))
        // Played on, with the same in-game save, and could not send.
        device.running = state(1, 7)
        device.store()
        val sync = device.opened()
        sync.ask()
        assertNull(sync.arrived(cloud.answer()))
        assertArrayEquals(state(1, 7), device.running)
        assertEquals(Sent.YES, cloud.receive(sync))

        // Nor is one that is in the slot already, sent before v3.8.3 remembered it.
        device.marks = CloudMarks()
        val again = device.opened()
        again.ask()
        assertNull(again.arrived(cloud.answer()))
        assertEquals(CloudState.FREE, again.state)
        assertNotNull(device.marks.cloud)
    }

    /** Both have gone on. Nothing is sent or replaced until the player has said. */
    @Test
    fun two_that_have_both_gone_on_wait_for_the_player() {
        val theirs = state(8, 8)
        fun asked(): Triple<Device, Cloud, CloudSync> {
            val device = Device(state(2, 2), slot = state(2, 2))
            val cloud = Cloud(theirs)
            val sync = device.opened()
            sync.ask()
            assertNull("not while it asks", cloud.receive(sync))
            val answer = sync.arrived(cloud.answer())
            assertEquals(AutoResume.SKIP_OLDER, answer)
            assertTrue(answer!!.asks)
            assertNull(cloud.receive(sync))
            assertArrayEquals(state(2, 2), device.running)
            assertEquals(0, device.writes.size)
            return Triple(device, cloud, sync)
        }
        // This device's: the cloud's may go now, but only that one.
        for (another in listOf(false, true)) {
            val (_, cloud, sync) = asked()
            sync.keepMine(theirs)
            if (another) cloud.copy = state(9, 9)
            assertEquals(if (another) Sent.REFUSED else Sent.YES, cloud.receive(sync))
            assertArrayEquals(if (another) state(9, 9) else state(2, 2), cloud.copy)
            assertEquals(if (another) CloudState.HELD else CloudState.FREE, sync.state)
        }
        // The cloud's: into the game and the files.
        val (device, cloud, sync) = asked()
        assertEquals(AutoResume.LOAD, sync.take(theirs))
        assertArrayEquals(theirs, device.slot)
        assertArrayEquals(theirs, device.running)
        assertNull("the same", cloud.receive(sync))
        assertNull("chosen once", sync.take(theirs))
        // Neither: asked again the next time, with the same answer.
        val (unanswered, _, _) = asked()
        val next = unanswered.opened()
        next.ask()
        assertEquals(AutoResume.SKIP_OLDER, next.arrived(theirs))
    }

    /** A copy that did not reach the files was not taken: nothing is sent over it, and the
     *  next opening finds things as they were. */
    @Test
    fun a_copy_that_was_not_stored_was_not_taken() {
        val device = Device(state(1, 1))
        val cloud = Cloud(state(5, 5))
        device.full = true
        val before = device.marks
        val sync = device.opened(unsent = false)
        sync.ask()
        val answer = sync.arrived(cloud.answer())
        assertEquals(AutoResume.NOT_STORED, answer)
        assertNotNull("said", answer!!.notice)
        assertFalse(answer.asks)
        assertEquals(CloudState.HELD to before, sync.state to device.marks)
        device.full = false
        device.store()
        assertNull(cloud.receive(sync))
    }

    /** One that cannot be read here is asked about, or it would be in the way for good. */
    @Test
    fun an_unusable_copy_can_be_given_up() {
        val device = Device(state(1, 1), slot = state(1, 1))
        val cloud = Cloud(state(5, 5))
        device.refuses = true
        val sync = device.opened()
        sync.ask()
        assertTrue(sync.arrived(cloud.answer())!!.asks)
        assertEquals(CloudState.HELD, sync.state)
        assertEquals(AutoResume.SKIP_FAILED, sync.take(cloud.copy))
        assertEquals("still to be settled", CloudState.HELD, sync.state)
        sync.keepMine(cloud.copy)
        assertEquals(Sent.YES, cloud.receive(sync))
        assertFalse(AutoResume.SKIP_HARDCORE.asks)
    }

    /** The answer never came (no network); another device had sent meanwhile. */
    @Test
    fun a_push_finds_a_copy_that_no_answer_told_of() {
        val device = Device(state(1, 1), slot = state(1, 1))
        val cloud = Cloud(state(5, 5))
        val sync = device.opened()
        sync.ask()
        assertNull(sync.arrived(null))
        assertEquals(Sent.REFUSED, cloud.receive(sync))
        assertArrayEquals(state(5, 5), cloud.copy)
        assertNull("nor again", cloud.receive(sync))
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
        sync.conflict()
        device.slot = state(1, 3)
        assertNull(sync.startPush())
        assertFalse("not while it is held", sync.sent(Sent.FAILED))
    }

    /** The game was closed, or opened again, and the marks are the next opening's. */
    @Test
    fun an_opening_that_has_ended_changes_no_marks_of_the_next() {
        val device = Device(state(1, 1), slot = state(1, 1))
        val first = device.opened()
        val push = first.startPush()!!
        device.slot = state(1, 2)
        assertNull("waits", first.startPush())
        first.end()
        // The push arrives, and the next opening knows its copy.
        assertFalse("the slot is the next one's now", first.sent(Sent.YES))
        assertNull(first.startPush())
        assertEquals(sha256Hex(push.bytes), device.marks.cloud)
        val second = device.opened()
        second.ask()
        assertNull(second.arrived(push.bytes))

        // The next opening has taken a later copy by the time the push is answered.
        val late = second.startPush()!!
        second.end()
        val third = device.opened(unsent = false)
        third.ask()
        assertEquals(AutoResume.LOAD, third.arrived(state(7, 7)))
        val marks = device.marks
        second.sent(Sent.YES)
        second.keepMine(late.bytes)
        assertNull(second.take(late.bytes))
        assertFalse(second.ask() || second.conflict())
        assertEquals(marks, device.marks)
        assertArrayEquals(state(7, 7), device.running)
    }

    /** A new device takes the copy; one that has been played on for a while asks. */
    @Test
    fun play_since_the_opening_is_something_to_lose() {
        for ((openFor, expected) in listOf(5_000L to AutoResume.LOAD, 600_000L to AutoResume.SKIP_OLDER)) {
            val device = Device(state(0, 0))
            device.openFor = openFor
            val sync = device.opened(unsent = false)
            sync.ask()
            assertEquals(expected, sync.arrived(state(5, 5)))
        }
    }

    /** What is late for one opening of a game does nothing to the next. */
    @Test
    fun the_app_binds_every_answer_to_its_opening() {
        val app = File("src/main/java/com/doublegate/rustynes/MainActivity.kt").readText()
        val step = app.substringAfter("private suspend fun cloudStep(").substringBefore("\n}\n")
        val gate = step.indexOf("emulator.gate.step {")
        assertTrue(gate in 0..<step.indexOf("if (emulator.session === session) answer ="))
        for (call in listOf(".cloud.arrived(", ".cloud.take(")) assertFalse("not past the gate", call in app)
        assertTrue("field?.cloud?.end()" in app.substringAfter("var session: GameSession?").substringBefore("GameGate()"))
        for (end in app.split("emulator.releaseSaves(context)").drop(1)) {
            assertTrue("in the same step", "emulator.controller = null" in end.substringBefore("\n            }"))
        }
        assertEquals("open, close, end", 3, app.split("emulator.gate.holding {").size - 1)
        val open = app.substringAfter("fun openRom(uri").substringBefore("LaunchedEffect")
        val held = open.substringAfter("emulator.gate.holding {")
        val order = listOf("emulator.keepState(context)", "prepareRom(", "publishRom(").map(held::indexOf)
        assertEquals(order.sorted(), order)
        assertTrue(order[0] > 0)
        assertFalse("the slow read comes before", "read()" in held)
        // A conflict's older copy does not go over the automatic slot.
        val play = File("src/play/java/com/doublegate/rustynes/CloudSave.kt").readText()
        val resolve = play.substringAfter("fun resolveConflict(")
        val guard = resolve.indexOf("if (conflict.slot != SaveStateStore.AUTO_SLOT) {")
        assertTrue(guard in 0..<resolve.indexOf("SaveStateStore.save("))
        val push = play.substringAfter("fun pushSlot(").substringBefore("fun pullSlot(")
        assertTrue(push.indexOf("push.mayReplace(there)") in 0..<push.indexOf("snapshotContents.writeBytes("))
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
