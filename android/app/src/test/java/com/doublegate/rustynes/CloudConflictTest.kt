// SPDX-License-Identifier: GPL-3.0-or-later
package com.doublegate.rustynes

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

/** Two copies of one slot in the cloud (v3.8.3): `docs/android.md` has the table. */
class CloudConflictTest {
    private val own = byteArrayOf(1)
    private val past = listOf(sha256Hex(own), sha256Hex(byteArrayOf(2)))

    /** The service: what each open or resolve gives, in turn. */
    private inner class Two(val name: String, override val server: ByteArray?, override val mine: ByteArray?) :
        TwoCopies<String> {
        var next: Opened<String> = Opened.One("$name settled")
        val calls = mutableListOf<String>()

        override fun keep(mine: Boolean, then: (Opened<String>) -> Unit) {
            calls += if (mine) "mine" else "server"
            then(next)
        }

        override fun leave() {
            calls += "leave"
        }
    }

    private fun settled(first: Two): Opened<String> {
        var end: Opened<String>? = null
        settleAll(Opened.Two(first), past) {
            assertEquals("once", null, end)
            end = it
        }
        return end!!
    }

    /** The documented table, cell by cell. */
    @Test
    fun two_copies_are_settled_as_the_document_says() {
        val lines = File("../../docs/android.md").readLines()
        val head = lines.indexOfFirst { it.startsWith("| the cloud's copy |") }
        fun cells(line: String) = line.trim('|', ' ').split("|").map { it.trim() }
        // Another value for each side, so that no pair is the same by accident.
        val kinds = mapOf(
            "cannot be read" to listOf(null, null),
            "empty" to listOf(byteArrayOf(), byteArrayOf()),
            "past" to listOf(own, byteArrayOf(2)),
            "unknown" to listOf(byteArrayOf(8), byteArrayOf(9)),
        )
        val columns = cells(lines[head]).drop(1)
        assertEquals(kinds.keys.toList(), columns)
        val rows = lines.drop(head + 2).takeWhile { it.startsWith("|") }.map(::cells)
        assertEquals(columns, rows.map { it[0] })
        for (row in rows) {
            for ((mine, cell) in columns.zip(row.drop(1))) {
                val got = settle(kinds.getValue(row[0])[0], kinds.getValue(mine)[1], past)
                assertEquals("${row[0]} and $mine", Settle.valueOf(cell.trim('`')), got)
            }
        }
        val same = settle(byteArrayOf(8), byteArrayOf(8), past)
        assertEquals("the same bytes are one copy", Settle.SERVER, same)
    }

    @Test
    fun only_two_unknown_copies_are_asked_about() {
        val unknown = Two("a", byteArrayOf(8), byteArrayOf(9))
        assertSame(unknown, (settled(unknown) as Opened.Two).copies)
        assertEquals("still open", emptyList<String>(), unknown.calls)
        val offline = Two("b", byteArrayOf(8), own)
        assertEquals("b settled", (settled(offline) as Opened.One).snapshot)
        assertEquals(listOf("server"), offline.calls)
        val unread = Two("c", null, own)
        assertSame(Opened.Unsettled, settled(unread))
        assertEquals("neither is replaced", listOf("leave"), unread.calls)
        var none: Opened<String>? = null
        settleAll(Opened.None, past) { none = it }
        assertSame(Opened.None, none)
    }

    /** The service may answer with two copies again: settled again, asked about when one of
     *  them is new, and given up after a while, with both left in place. */
    @Test
    fun a_conflict_that_comes_again_is_bounded() {
        val second = Two("second", byteArrayOf(8), byteArrayOf(9))
        val first = Two("first", byteArrayOf(8), own).also { it.next = Opened.Two(second) }
        assertSame(second, (settled(first) as Opened.Two).copies)

        val endless = Two("endless", byteArrayOf(8), own)
        endless.next = Opened.Two(endless)
        assertSame(Opened.Unsettled, settled(endless))
        assertEquals(List(SETTLE_TRIES) { "server" } + "leave", endless.calls)
        val fails = Two("fails", byteArrayOf(8), own).also { it.next = Opened.Unsettled }
        assertSame(Opened.Unsettled, settled(fails))
    }

    /** The player has chosen. Another copy that nobody has seen is a new question, also beside
     *  the one that was given up; and the choice counts only if its bytes are what is kept. */
    @Test
    fun a_choice_is_about_the_two_copies_that_were_shown() {
        val (chosen, givenUp, third) = listOf(byteArrayOf(8), byteArrayOf(9), byteArrayOf(7))
        fun answer(opened: Opened<String>, kept: ByteArray?): Opened<String> {
            var end: Opened<String>? = null
            settleChoice(opened, chosen, { kept }) { end = it }
            return end!!
        }
        val pairs = listOf(third to givenUp, givenUp to third, chosen to third, chosen to givenUp)
        for ((server, mine) in pairs) {
            val again = Two("again", server, mine)
            assertSame(again, (answer(Opened.Two(again), null) as Opened.Two).copies)
            assertEquals("nothing is settled", emptyList<String>(), again.calls)
        }
        val same = Two("same", chosen, chosen.copyOf())
        assertTrue(answer(Opened.Two(same), chosen) is Opened.One)
        for (kept in listOf(third, null)) {
            assertSame(Opened.Unsettled, answer(Opened.One("kept"), kept))
            assertSame(Opened.Unsettled, answer(Opened.Two(Two("empty", third, byteArrayOf())), kept))
        }
        assertTrue(answer(Opened.One("kept"), chosen) is Opened.One)
        assertSame(Opened.None, answer(Opened.None, null))
    }

    /** The cloud is settled before the slot is written, and stays so: neither copy "is left as it is". */
    @Test
    fun a_slot_that_cannot_be_written_is_no_open_choice() {
        val said = mutableListOf<Exception>()
        assertEquals(Chosen.YES, storeChosen(said::add) {})
        assertTrue(said.isEmpty())
        val full = java.io.IOException("full")
        assertEquals(Chosen.NOT_HERE, storeChosen(said::add) { throw full })
        assertEquals(listOf<Exception>(full), said)
        // What is no exception is no matter of a storage, and is not hidden.
        assertTrue(runCatching { storeChosen(said::add) { throw StackOverflowError() } }.exceptionOrNull() is StackOverflowError)
        assertEquals(3, Chosen.entries.map { it.notice }.toSet().size)
        assertEquals(null, Chosen.YES.notice)
        // Not settled speaks for itself where the question comes again; not stored never does.
        for ((again, later) in listOf(false to false, true to false, false to true)) {
            val open = !again && !later
            assertEquals(Chosen.NOT_SETTLED.notice.takeIf { open }, Chosen.NOT_SETTLED.toldOf(again, later))
            assertEquals(Chosen.NOT_HERE.notice, Chosen.NOT_HERE.toldOf(again, later))
            assertEquals(null, Chosen.YES.toldOf(again, later))
        }
    }

    /** A numbered slot can be saved while the question stands. */
    @Test
    fun a_slot_that_was_saved_since_the_question_is_not_replaced() {
        val asked = byteArrayOf(8)
        assertTrue(mayReplaceSlot(byteArrayOf(8), asked))
        assertFalse(mayReplaceSlot(byteArrayOf(9), asked))
        assertFalse("removed", mayReplaceSlot(null, asked))
        assertFalse("the automatic one", mayReplaceSlot(asked, null))
        val play = File("src/play/java/com/doublegate/rustynes/CloudSave.kt").readText()
        val resolve = play.substringAfter("fun resolveConflict(")
        assertEquals("one place writes", 2, play.split("SaveStateStore.save(").size)
        assertTrue(resolve.indexOf("if (manual && mayWrite()) {") in 0..<resolve.indexOf("SaveStateStore.save("))
        assertTrue("before anything is settled", resolve.indexOf("!mayWrite()") in 0..<resolve.indexOf(".keep("))
        assertTrue("fun mayWrite() = !keepLocal && mayReplaceSlot(" in resolve)
    }

    /** The two phones of the document: both played offline, the other one was first to send. */
    @Test
    fun of_two_phones_that_played_offline_neither_copy_is_lost() {
        val theirs = byteArrayOf(8)
        val two = Two("offline", theirs, own)
        settled(two)
        // The cloud keeps the other's; this device has its own in the slot, and is asked.
        assertEquals(listOf("server"), two.calls)
        assertFalse(sha256Hex(theirs) in past)
    }

    /** What the play build does with it, which no test can run here. */
    @Test
    fun play_games_decides_nothing_itself() {
        val play = File("src/play/java/com/doublegate/rustynes/CloudSave.kt").readText()
        val opens = Regex("""client\.open\(""").findAll(play).count()
        assertEquals("one way to open", 1, opens)
        assertTrue("SnapshotsClient.RESOLUTION_POLICY_MANUAL)" in play)
        assertEquals("no other policy", 1, Regex("SnapshotsClient.RESOLUTION_POLICY_").findAll(play).count())
        assertTrue("settleChoice(opened, chosen" in play.substringAfter("fun resolveConflict("))
        // The automatic push changes nothing where there are two.
        val push = play.substringAfter("fun pushSlot(").substringBefore("fun pullSlot(")
        val two = push.substringAfter("if (push != null && opened is Opened.Two) {").substringBefore("} else {")
        assertTrue("opened.copies.leave()" in two && "onDone(Sent.REFUSED)" in two)
    }
}
