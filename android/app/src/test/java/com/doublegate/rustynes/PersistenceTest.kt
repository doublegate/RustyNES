package com.doublegate.rustynes

import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import org.junit.Assert.assertNull
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.IOException

/**
 * v2.7.4 (frontend audit AND-05 / AND-09): the persistence rules, on the JVM.
 * The app had no unit tests before this release; these pin the two things a
 * device test cannot reach reliably -- an interrupted write, and a save file of
 * the wrong size.
 */
class PersistenceTest {
    @get:Rule
    val tmp = TemporaryFolder()

    /** A write interrupted part-way leaves the previous contents, not a mix. */
    @Test
    fun an_interrupted_write_keeps_the_previous_contents() {
        val f = tmp.root.resolve("states/abc/1.rns")
        writeAtomic(f, byteArrayOf(1, 2, 3, 4))
        try {
            writeAtomic(f) { out ->
                out.write(byteArrayOf(9, 9))
                throw IOException("killed mid-write")
            }
        } catch (_: IOException) {
            // expected
        }
        assertArrayEquals(byteArrayOf(1, 2, 3, 4), f.readBytes())
        // No side file is left behind to be mistaken for a save.
        assertEquals(listOf("1.rns"), f.parentFile!!.list()!!.sorted())
    }

    /** A completed write replaces the contents and creates missing directories. */
    @Test
    fun a_completed_write_replaces_the_contents() {
        val f = tmp.root.resolve("new/dir/recents.tsv")
        writeAtomic(f, "a".toByteArray())
        writeAtomic(f, "bb".toByteArray())
        assertEquals("bb", f.readText())
    }

    private fun saver() = BatterySaver(tmp.root.resolve("battery/rom.sav"))

    /** What is reported of the battery save is in the order of the writes, and true of the file. */
    @Test
    fun the_last_report_is_of_the_last_write() {
        val file = java.io.File(tmp.root, "order.sav")
        val old = BatterySaver(file).also { it.baseline(byteArrayOf(0)) }
        val reports = java.util.Collections.synchronizedList(mutableListOf<String>())
        lateinit var other: Thread
        old.flush({
            other = kotlin.concurrent.thread { old.flush({ reports += "second" }) { byteArrayOf(2) } }
            other.join(200)
            reports += "first"
        }) { byteArrayOf(1) }
        other.join()
        assertEquals(listOf("first", "second"), reports)
        old.flush({ reports += "unchanged $it" }) { byteArrayOf(2) }
        assertEquals("unchanged null", reports.last())
        // A later session of the game has the file: the older one's save is not in it.
        assertTrue(BatterySaver(file).flushIfChanged { byteArrayOf(3) })
        // Neither a new one nor the one it wrote last, which was there until then.
        for (its in listOf(4, 2)) old.flush({ throw AssertionError("$its is not in the file") }) { byteArrayOf(its.toByte()) }
        assertArrayEquals(byteArrayOf(3), file.readBytes())
    }

    /** The Datach's memory has a file of its own, so it is stored whether the `.sav` changed or not. */
    @Test
    fun the_shared_memory_is_stored_at_every_flush() {
        val file = tmp.root.resolve("battery/rom.sav")
        var stored = 0
        val s = BatterySaver(file) { stored++; null }
        s.baseline(byteArrayOf(1))
        assertFalse(s.flushIfChanged { byteArrayOf(1) })
        assertFalse(file.exists())
        assertTrue(s.flushIfChanged { byteArrayOf(2) })
        assertEquals(2, stored)
        assertEquals(file.path, s.openShared { it })
        s.disable()
        assertEquals("nothing for a session that does not save", null, s.openShared { it })
        assertFalse(s.flushIfChanged { byteArrayOf(3) })
        assertEquals(2, stored)
        assertArrayEquals(byteArrayOf(2), file.readBytes())
    }

    /** No file: nothing to load, and the first change is written. */
    /** v3.8.4: a cloud copy counts as taken only when the save is in its file, and a Datach game
     *  is not opened over memory that did not get there. */
    @Test
    fun `whether everything of a save is on file is told`() {
        val file = tmp.root.resolve("battery/told.sav")
        var trouble: String? = null
        val s = BatterySaver(file) { trouble }.also { it.baseline(byteArrayOf(0)) }
        fun flush(byte: Byte): Throwable? {
            var failure: Throwable? = null
            s.flush({ failure = it }) { byteArrayOf(byte) }
            return failure
        }
        assertFalse("nothing has been asked yet", s.isOnFile)
        flush(1)
        assertTrue(s.isOnFile && !s.sharedFailed)
        flush(1)
        assertTrue("nothing to write is on file as well", s.isOnFile)
        // The game's own part is written, the shared memory is not.
        trouble = "full"
        assertNull(flush(2))
        assertTrue(!s.isOnFile && s.sharedFailed)
        trouble = null
        flush(2)
        assertTrue(s.isOnFile && !s.sharedFailed)
        // A session that does not save: no failure, and not on file.
        s.disable()
        assertNull(flush(3))
        assertFalse(s.isOnFile)
        assertArrayEquals(byteArrayOf(2), file.readBytes())
        // The file cannot be written.
        val folder = tmp.root.resolve("battery/folder.sav").also { it.resolve("full").mkdirs() }
        val refused = BatterySaver(folder).also { it.baseline(byteArrayOf(0)) }
        refused.flush({ }) { byteArrayOf(1) }
        assertFalse(refused.isOnFile)
    }

    @Test
    fun a_new_battery_save_is_written_on_the_first_change() {
        val s = saver()
        assertTrue(s.read(8) is SavedBattery.None)
        s.baseline(ByteArray(8))
        assertFalse("power-on RAM is not a save", s.flushIfChanged { ByteArray(8) })
        assertTrue(s.flushIfChanged { byteArrayOf(0xA5.toByte(), 0, 0, 0, 0, 0, 0, 0) })
        val back = saver().read(8)
        assertTrue(back is SavedBattery.Found)
        assertEquals(0xA5.toByte(), (back as SavedBattery.Found).bytes[0])
    }

    /** An unchanged save is not rewritten. */
    @Test
    fun an_unchanged_battery_save_is_not_rewritten() {
        val s = saver()
        val bytes = byteArrayOf(1, 2, 3, 4, 5, 6, 7, 8)
        assertTrue(s.flushIfChanged { bytes })
        assertFalse(s.flushIfChanged { bytes.copyOf() })
    }

    /** A save of the wrong size is refused and never overwritten that session. */
    @Test
    fun a_battery_save_of_the_wrong_size_is_left_untouched() {
        val f = tmp.root.resolve("battery/rom.sav")
        f.parentFile!!.mkdirs()
        f.writeBytes(ByteArray(32) { 7 })
        val s = BatterySaver(f)
        assertTrue(s.read(8) is SavedBattery.Unusable)
        assertFalse(s.flushIfChanged { ByteArray(8) { 1 } })
        assertArrayEquals(ByteArray(32) { 7 }, f.readBytes())
    }

    /**
     * The size is checked from metadata BEFORE the file is read: a save that is
     * huge or never ends must not be pulled into memory first. `/dev/zero`
     * reports length 0 and never ends, so reading it first runs the heap out.
     * (Linux / macOS only; the test is skipped where `/dev/zero` is absent.)
     */
    @Test
    fun a_wrong_size_battery_save_is_refused_without_reading_it() {
        val zero = java.io.File("/dev/zero")
        assumeTrue(zero.exists())
        val link = tmp.root.resolve("battery/rom.sav")
        link.parentFile!!.mkdirs()
        java.nio.file.Files.createSymbolicLink(link.toPath(), zero.toPath())
        val saved = BatterySaver(link).read(8)
        assertTrue(saved is SavedBattery.Unusable)
        // Refused by the metadata check. Reading first also ends in `Unusable` --
        // `read` catches the OutOfMemoryError the read provokes -- so the reason
        // is what tells the two apart, and the spike is what the check prevents.
        assertTrue(
            (saved as SavedBattery.Unusable).reason,
            saved.reason.startsWith("The battery save is 0 bytes"),
        )
    }

    /**
     * A flush scheduled before the final one but run after it must not write
     * older RAM over it. The periodic flush is launched with the RAM still
     * changing; the final flush (close / ROM switch / background) writes the
     * newest RAM; the late periodic flush then reads the RAM when it runs, finds
     * it unchanged, and writes nothing. (It pins the saver's contract. That each
     * call site passes a reader rather than bytes it read earlier is checked by
     * reading MainActivity, not by this test.)
     */
    @Test
    fun a_late_periodic_flush_does_not_overwrite_the_final_one() {
        val s = saver()
        var ram = byteArrayOf(1, 0, 0, 0, 0, 0, 0, 0)
        val periodic: () -> ByteArray = { ram.copyOf() } // launched now, runs later
        ram = byteArrayOf(2, 0, 0, 0, 0, 0, 0, 0)
        assertTrue("the final flush writes", s.flushIfChanged { ram.copyOf() })
        assertFalse("the late flush finds nothing new", s.flushIfChanged(periodic))
        assertEquals(2.toByte(), (saver().read(8) as SavedBattery.Found).bytes[0])
    }

    /**
     * v3.4.0: the size check is the caller's predicate when it passes one (the
     * app passes the bridge's `acceptsBatteryRamLen`), so an earlier, shorter
     * layout the board still reads is found, and any other size is still
     * refused before the read.
     */
    @Test
    fun a_battery_save_of_an_accepted_earlier_size_is_read() {
        val f = tmp.root.resolve("battery/rom.sav")
        f.parentFile!!.mkdirs()
        f.writeBytes(ByteArray(4) { 3 })
        val accepts: (Long) -> Boolean = { it == 8L || it == 4L }
        val found = BatterySaver(f).read(8, accepts)
        assertTrue(found is SavedBattery.Found)
        assertArrayEquals(ByteArray(4) { 3 }, (found as SavedBattery.Found).bytes)
        f.writeBytes(ByteArray(6) { 3 })
        assertTrue(BatterySaver(f).read(8, accepts) is SavedBattery.Unusable)
        f.writeBytes(ByteArray(4) { 3 })
        assertTrue("the default is the exact size", BatterySaver(f).read(8) is SavedBattery.Unusable)
    }

    /** A saver the bridge refused (disabled) never writes. */
    @Test
    fun a_disabled_battery_saver_never_writes() {
        val s = saver()
        s.disable()
        assertFalse(s.flushIfChanged { ByteArray(8) { 1 } })
        assertFalse(tmp.root.resolve("battery/rom.sav").exists())
    }

    /**
     * v3.8.2: "no disk save" and "a disk save I could not read" are told apart. The
     * second must never be written over. A folder cannot be read as a file, whoever
     * runs the test.
     */
    @Test
    fun a_disk_save_that_cannot_be_read_is_not_a_missing_one() {
        val f = tmp.root.resolve("fds-saves/abc.fds.sav")
        assertTrue(readSavedDisk(f, 16) is SavedBattery.None)
        writeAtomic(f, byteArrayOf(1, 2, 3))
        assertArrayEquals(byteArrayOf(1, 2, 3), (readSavedDisk(f, 16) as SavedBattery.Found).bytes)
        assertTrue(readSavedDisk(f, 2) is SavedBattery.Unusable)
        assertTrue(f.delete() && f.mkdirs())
        assertTrue(readSavedDisk(f, 1L shl 24) is SavedBattery.Unusable)
    }

    @Test
    fun two_settings_stored_at_once_are_both_kept() {
        val f = tmp.root.resolve("game_config.json")
        val games = (0 until 8).map { "game$it" }
        val threads = games.map { sha ->
            Thread { repeat(25) { n -> GameConfig.update(f, sha) { it.put("filter", n) } } }
        }
        threads.forEach { it.start() }
        threads.forEach { it.join() }
        val all = org.json.JSONObject(f.readText())
        games.forEach { assertEquals(it, 24, all.optJSONObject(it)?.optInt("filter")) }
    }

    @Test
    fun a_setting_that_cannot_be_stored_says_so() {
        val f = tmp.root.resolve("game_config.json")
        assertTrue(GameConfig.update(f, "a") { it.put("fourScreens", true) })
        assertTrue(f.delete() && f.mkdirs())
        assertFalse(GameConfig.update(f, "a") { it.remove("fourScreens") })
    }

    @Test
    fun settings_are_stored_in_the_order_they_were_made() {
        val f = tmp.root.resolve("game_config.json")
        runBlocking {
            repeat(200) { n ->
                launch(start = CoroutineStart.UNDISPATCHED) {
                    withContext(GameConfig.storing) { GameConfig.update(f, "a") { it.put("filter", n) } }
                }
            }
        }
        assertEquals(199, org.json.JSONObject(f.readText()).getJSONObject("a").getInt("filter"))
    }

    @Test
    fun a_damaged_settings_file_is_copied_before_it_is_replaced() {
        val f = tmp.root.resolve("game_config.json")
        val copy = f.resolveSibling("game_config.json.corrupt.bak")
        f.writeText("{\"b\":{\"filter\":3}")
        assertTrue(GameConfig.update(f, "a") { it.put("filter", 1) })
        assertEquals("{\"b\":{\"filter\":3}", copy.readText())
        assertTrue(org.json.JSONObject(f.readText()).has("a"))

        // An empty file holds nothing to copy.
        f.writeText("")
        assertTrue(GameConfig.update(f, "a") { it.put("filter", 1) })
        assertFalse(f.resolveSibling("game_config.json.corrupt.2.bak").exists())

        // The copy is the file's bytes, also where they are no text.
        val torn = byteArrayOf(0x7B, 0xFF.toByte(), 0xC3.toByte(), 0x28)
        f.writeBytes(torn)
        assertTrue(GameConfig.update(f, "a") { it.put("filter", 1) })
        assertArrayEquals(torn, f.resolveSibling("game_config.json.corrupt.2.bak").readBytes())
        assertTrue(f.resolveSibling("game_config.json.corrupt.2.bak").delete())

        // Nowhere to put a copy: the file stays, and the setting is not stored.
        assertTrue(copy.delete() && copy.mkdirs())
        (2..9).forEach { assertTrue(f.resolveSibling("game_config.json.corrupt.$it.bak").mkdirs()) }
        f.writeText("no JSON")
        assertFalse(GameConfig.update(f, "a") { it.put("filter", 1) })
        assertEquals("no JSON", f.readText())
    }

    @Test
    fun a_damaged_disk_save_is_copied_before_it_may_be_replaced() {
        val f = tmp.root.resolve("fds-saves/abc.fds.sav")
        fun restore() = restoreSavedDisk(f, 1L shl 24) { require(it.size > 7) { "not a disk" } }
        assertEquals(RestoredDisk(null, mayWrite = true), restore())

        // The same bytes are kept once, however often the game is opened.
        writeAtomic(f, byteArrayOf(1))
        repeat(2) {
            val r = restore()
            assertTrue(r.mayWrite)
            assertTrue(r.notice!!.contains("a copy is kept"))
            assertEquals("not a disk", r.why?.message)
        }
        val first = f.resolveSibling("abc.fds.sav.corrupt.bak")
        val second = f.resolveSibling("abc.fds.sav.corrupt.2.bak")
        assertArrayEquals(byteArrayOf(1), first.readBytes())
        assertArrayEquals(byteArrayOf(1), f.readBytes())
        assertFalse(second.exists())

        // Another damaged save does not cost the first copy.
        writeAtomic(f, byteArrayOf(2))
        assertTrue(restore().mayWrite)
        assertArrayEquals(byteArrayOf(1), first.readBytes())
        assertArrayEquals(byteArrayOf(2), second.readBytes())

        // Kept under a later name already: the first being free makes no second copy.
        assertTrue(first.delete())
        assertTrue(restore().mayWrite)
        assertFalse(first.exists())
        // A link to the save under a copy's name would go with it.
        java.nio.file.Files.createSymbolicLink(first.toPath(), f.toPath())
        assertTrue(second.delete())
        assertTrue(restore().mayWrite)
        assertArrayEquals(byteArrayOf(2), second.readBytes())
        // A link to nothing is taken too, and not replaced.
        assertTrue(first.delete() && second.delete())
        java.nio.file.Files.createSymbolicLink(first.toPath(), tmp.root.resolve("gone").toPath())
        assertTrue(restore().mayWrite)
        assertTrue(java.nio.file.Files.isSymbolicLink(first.toPath()))
        assertArrayEquals(byteArrayOf(2), second.readBytes())
        assertTrue(first.delete() && first.mkdirs())

        // Nowhere to put a copy: the file must not be written.
        (3..9).forEach { assertTrue(f.resolveSibling("abc.fds.sav.corrupt.$it.bak").mkdirs()) }
        writeAtomic(f, byteArrayOf(3))
        val refused = restore()
        assertFalse(refused.mayWrite)
        assertTrue(refused.notice!!.contains("will not be saved"))
        assertArrayEquals(byteArrayOf(3), f.readBytes())

        // A good save boots and says nothing.
        writeAtomic(f, ByteArray(8))
        assertEquals(RestoredDisk(null, mayWrite = true), restore())
    }
}
