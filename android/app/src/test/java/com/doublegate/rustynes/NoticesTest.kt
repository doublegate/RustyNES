package com.doublegate.rustynes

import com.doublegate.rustynes.NoticeKind.DONE
import com.doublegate.rustynes.NoticeKind.FAILED
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File

/** What the player is told, and in which order (v3.8.3). */
class NoticesTest {
    private var time = 0L
    private val notices = Notices { time }

    private fun say(kind: NoticeKind, text: String, game: NoticeGame? = null) = notices.say(Notice(kind, text, game))

    /** Everything that is shown from here on, each put away after its time. */
    private fun shown(running: String? = null): List<String> =
        generateSequence { notices.current?.also(notices::done)?.over(running) }.toList()

    /** No failure takes the place of another, and they go before a confirmation. */
    @Test
    fun failures_wait_for_each_other() {
        say(DONE, "saved")
        say(FAILED, "first")
        say(FAILED, "second")
        say(DONE, "loaded")
        say(FAILED, "third")
        assertEquals(listOf("first", "second", "third", "loaded"), shown())
        assertNull(notices.current)
    }

    /** A confirmation is about the last thing that was done. */
    @Test
    fun a_confirmation_gives_way_to_the_next() {
        say(DONE, "saved slot 1")
        say(DONE, "saved slot 2")
        assertEquals(listOf("saved slot 2"), shown())
        // One that a failure has pushed aside comes back after it.
        say(DONE, "playing")
        say(FAILED, "from an older version")
        assertEquals(listOf("from an older version", "playing"), shown())
    }

    /** What fails again with every frame or flush is said once, and again when tried by hand. */
    @Test
    fun a_failure_that_goes_on_is_said_once() {
        say(FAILED, "not stored")
        assertEquals(listOf("not stored"), shown())
        repeat(100) {
            time += 1_000
            say(FAILED, "not stored")
            assertNull("round $it", notices.current)
        }
        time += Notices.REPEAT_MS
        say(FAILED, "not stored")
        say(FAILED, "another reason")
        assertEquals(listOf("not stored", "another reason"), shown())
        // While it is still to be read, no second one, however late.
        say(FAILED, "a")
        say(FAILED, "b")
        time += 60_000
        say(FAILED, "a")
        say(FAILED, "b")
        assertEquals(listOf("a", "b"), shown())
    }

    /** A late one names its game over the next one, and over none. */
    @Test
    fun a_late_notice_names_its_game() {
        val first = NoticeGame("1", "First")
        val second = NoticeGame("2", "Second")
        say(FAILED, "clip not saved", first)
        say(FAILED, "clip not saved", second)
        say(FAILED, "no BIOS")
        assertEquals(listOf("First: clip not saved", "clip not saved", "no BIOS"), shown(running = "2"))
        say(DONE, "left", first)
        assertEquals("First: left", notices.current?.over(null))
        assertEquals("left", notices.current?.over("1"))
    }

    /** The end of a notice that is no longer shown ends no other one. */
    @Test
    fun only_the_shown_notice_ends() {
        say(DONE, "one")
        val one = notices.current!!
        say(DONE, "two")
        notices.done(one)
        assertEquals("two", notices.current?.text)
        say(FAILED, " ")
        assertEquals(listOf("two"), shown())
        repeat(50) { say(FAILED, "failure $it") }
        assertEquals("one shown and as many as may wait", Notices.LIMIT + 1, shown().size)
    }

    /** A confirmation takes no failure's place in a full queue, and what was not taken is not "said". */
    @Test
    fun a_confirmation_takes_no_failures_place() {
        repeat(Notices.LIMIT) { say(NoticeKind.FAILED, "failure $it") }
        say(NoticeKind.DONE, "done")
        say(NoticeKind.FAILED, "the last that fits")
        say(NoticeKind.FAILED, "one too many")
        assertEquals(List(Notices.LIMIT) { "failure $it" } + "the last that fits" + "done", shown())
        say(NoticeKind.FAILED, "one too many")
        assertEquals(listOf("one too many"), shown())
    }

    /** The status line is drawn on the idle screen of a large window only. */
    @Test
    fun the_status_line_says_only_what_runs() {
        val sources = File("src").walk().filter { it.extension == "kt" && "/test/" !in it.path }.associate { it.name to it.readText() }
        val app = sources.getValue("MainActivity.kt")
        val set = Regex("\\bstatus = (.*)").findAll(app).map { it.groupValues[1] }.toSet()
        assertEquals(setOf("emulator.gate.holding {", "\"No ROM loaded\"", "npStatus,"), set)
        assertTrue(sources.none { (_, text) -> "Toast.makeText" in text })
        assertTrue("over a game too", app.indexOf("NoticeCard(") > app.indexOf("if (!hasFrame) {"))
        assertTrue("if (!inPip) {\n                NoticeCard(emulator.notices, emulator.romSha" in app)
    }
}
