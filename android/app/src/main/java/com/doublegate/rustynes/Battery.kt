package com.doublegate.rustynes

import android.content.Context
import java.io.File
import java.nio.file.Files
import java.nio.file.LinkOption
import java.util.concurrent.atomic.AtomicBoolean

/**
 * Cartridge battery saves on Android (v2.7.4, frontend audit AND-09 / MOB-05).
 *
 * Until v2.7.4 the app kept no in-game save: the bridge exposed no battery RAM,
 * so a game saved in-game, force-stopped and reopened came back without it,
 * except inside the auto save-state. The bridge now exports and imports it
 * (`NesController.hasBattery` / `batteryRam` / `loadBatteryRam`), and this file
 * keeps it at `filesDir/battery/<rom-sha256>.sav`, keyed by the same hash as the
 * save-state directory. The rules are the desktop's (docs/frontend.md, "Battery
 * saves"), so the two hosts behave alike:
 *
 * - only a cartridge whose header sets the battery bit is persisted;
 * - a `.sav` of the wrong size is never loaded and, that session, never
 *   overwritten: it is more likely another game's or another emulator's file
 *   than a damaged one of ours, and overwriting it would destroy it;
 * - "clean" means equal to the last bytes written; there is no dirty flag;
 * - writes go through [writeAtomic].
 */
object BatteryStore {
    /** The `.sav` for the ROM with SHA-256 [sha]. */
    fun file(ctx: Context, sha: String): File = File(ctx.filesDir, "battery/$sha.sav")
}

/**
 * Read an FDS disk's saved copy, which is a whole disk image of up to [max] bytes
 * (v3.8.2). A file that is there and cannot be read is [SavedBattery.Unusable] and
 * not [SavedBattery.None]: with no save the game's first disk write makes one, and
 * over an unread one it would destroy it.
 */
fun readSavedDisk(file: File, max: Long): SavedBattery {
    if (!file.exists()) return SavedBattery.None
    val left = "It was left untouched and this session will not be saved."
    if (file.length() > max) {
        return SavedBattery.Unusable("The disk save is ${file.length()} bytes, too large for a disk. $left")
    }
    return runCatching { file.readBytes() }.fold(
        { SavedBattery.Found(it) },
        { SavedBattery.Unusable("The disk save could not be read (${it.message}). $left") },
    )
}

/**
 * What came of a disk's saved copy: words for the player, whether the file may be written,
 * and, for the log, [why] the bridge would not boot it.
 */
data class RestoredDisk(val notice: String?, val mayWrite: Boolean, val why: Throwable? = null)

/**
 * Read an FDS disk's saved copy and [boot] it (v3.8.2). When [boot] throws, the file
 * is damaged and the original disk stays in the drive. The game's next write goes to
 * the same file, so it is copied first ([setAside]); when no copy can be made the file
 * must not be written.
 */
fun restoreSavedDisk(file: File, max: Long, boot: (ByteArray) -> Unit): RestoredDisk {
    val saved = when (val found = readSavedDisk(file, max)) {
        SavedBattery.None -> return RestoredDisk(null, mayWrite = true)
        is SavedBattery.Unusable -> return RestoredDisk(found.reason, mayWrite = false)
        is SavedBattery.Found -> found.bytes
    }
    val why = runCatching { boot(saved) }.exceptionOrNull() ?: return RestoredDisk(null, mayWrite = true)
    val start = "The disk save is damaged; the game starts from the original disk"
    return runCatching { setAside(file, saved) }.fold(
        { RestoredDisk("$start (a copy is kept beside it).", mayWrite = true, why) },
        {
            RestoredDisk(
                "$start. No copy could be kept (${it.message}), so it was left untouched " +
                    "and this session will not be saved.",
                mayWrite = false,
                why,
            )
        },
    )
}

/** The copies [setAside] keeps of one save. */
private const val SET_ASIDE_COPIES = 9

/**
 * Keep [bytes], the content of a file that did not parse, beside [file] before the
 * file is written over. `<file>.corrupt.bak`, the desktop's name for it, then
 * `.corrupt.2.bak` and on: a later damaged save must not cost an earlier copy. The
 * same bytes are kept once. Throws when the copy could not be written or every name
 * is taken.
 */
internal fun setAside(file: File, bytes: ByteArray) {
    val names = (1..SET_ASIDE_COPIES).map {
        file.resolveSibling(file.name + if (it == 1) ".corrupt.bak" else ".corrupt.$it.bak")
    }
    // A file of its own: a link to the save would go with it.
    val kept = { copy: File ->
        Files.isRegularFile(copy.toPath(), LinkOption.NOFOLLOW_LINKS) &&
            copy.length() == bytes.size.toLong() &&
            runCatching { copy.readBytes() }.getOrNull()?.contentEquals(bytes) == true
    }
    if (names.any(kept)) return
    // A link is a name taken, wherever it leads. `notExists`, which is false when it
    // cannot be told: something may be there, and the copy would replace it.
    val free = names.firstOrNull { Files.notExists(it.toPath(), LinkOption.NOFOLLOW_LINKS) }
        ?: throw java.io.IOException("every name for a copy is taken")
    writeAtomic(free, bytes)
}

/** What [BatterySaver.read] or [readSavedDisk] found on disk. */
sealed interface SavedBattery {
    /** No save yet; the game starts from its power-on RAM. */
    data object None : SavedBattery

    /** A save of the cartridge's size, to load before the first frame. */
    class Found(val bytes: ByteArray) : SavedBattery

    /** A file that must not be loaded or overwritten; [reason] is for the user. */
    class Unusable(val reason: String) : SavedBattery
}

/**
 * One cartridge's battery RAM bound to its `.sav` [file]. Pure JVM, so the rules
 * are pinned by `BatterySaverTest` without a device.
 *
 * Thread-safety: the periodic flush runs on `Dispatchers.IO` while the lifecycle
 * flushes run on the main thread, so [flushIfChanged] holds a per-file lock; [tryBegin]
 * keeps the loop from queueing a second periodic flush behind a slow one.
 *
 * [flushIfChanged] takes the RAM as a function it calls INSIDE the lock, not as
 * bytes read beforehand. With bytes, a periodic flush that read the RAM, then
 * waited on the lock while a final flush (close, ROM switch, background) wrote
 * newer RAM, would write its older copy over the final one. Read under the lock,
 * the late flush sees RAM at least as new as the final flush did, and finds it
 * unchanged.
 */
class BatterySaver(
    private val file: File,
    /** v3.8.3: at each flush, under the lock: the Datach's memory has a file of its own.
     *  Returns why it could not be stored, if it could not (v3.8.4). */
    private val storeShared: () -> String? = { null },
) {
    private var last: ByteArray? = null

    /**
     * One lock per `.sav` path, shared by every saver of that file. Reopening the
     * running game gives the outgoing and incoming sessions a saver each for the
     * same file, and their writes would otherwise meet in `AtomicFile`'s single
     * staging file for the path (one could rename the other's half-written image
     * into place). Not reproduced on the JVM -- each 8 KiB image is one write
     * call there -- so this is structural, not pinned by a test.
     */
    private val lock: Any = locks.computeIfAbsent(file.absoluteFile.path) { Any() }

    @Volatile
    private var disabled = false

    /** v3.8.4: whether the last [flush] found the shared memory not stored. */
    @Volatile
    var sharedFailed = false
        private set

    /**
     * v3.8.4: whether the last [flush] left everything of the save in its files. Not where
     * nothing was written because the session does not save ([disable]): that is no failure,
     * and is not a save on file either.
     */
    @Volatile
    var isOnFile = false
        private set

    private val busy = AtomicBoolean(false)

    /** A saver is made when its game is opened. */
    private val turn = turns.next()

    /**
     * Read the save, checking its size against the cartridge's ([expected]
     * bytes) BEFORE reading it, so a huge or wrong file is never loaded into
     * memory. An unusable file disables this saver for the session.
     *
     * v3.4.0: [accepts] decides which sizes are the cartridge's. The default
     * is exactly [expected]; the app passes the bridge's
     * `acceptsBatteryRamLen`, which also takes an earlier layout the board
     * still reads: the Datach's v3.3.0 main-unit-only save, 256 bytes beside
     * the current 384 (`T-DATACH-EXT-EEPROM-BATTERY`), and both RAM chips of
     * an MMC1 board, 16 KiB up to v3.8.2 where one is saved now.
     */
    fun read(
        expected: Int,
        accepts: (Long) -> Boolean = { it == expected.toLong() },
    ): SavedBattery {
        if (!file.exists()) return SavedBattery.None
        val length = file.length()
        if (!accepts(length)) {
            disabled = true
            return SavedBattery.Unusable(
                "The battery save is $length bytes; this game's is $expected. " +
                    "It was left untouched and this session will not be saved.",
            )
        }
        val bytes = runCatching { file.readBytes() }.getOrElse { e ->
            disabled = true
            return SavedBattery.Unusable("The battery save could not be read (${e.message}).")
        }
        if (bytes.size.toLong() != length) {
            disabled = true
            return SavedBattery.Unusable("The battery save changed size while it was read.")
        }
        return SavedBattery.Found(bytes)
    }

    /** Stop persisting this session (a save the bridge refused must not be overwritten). */
    fun disable() {
        disabled = true
    }

    /** Record what the cartridge now holds (after a load, or at power-on) as clean. */
    fun baseline(current: ByteArray) = synchronized(lock) {
        last = current.copyOf()
    }

    /** v3.8.3: [open] the shared memory that is kept beside this file, for a session that saves. */
    fun openShared(open: (String) -> String?): String? =
        synchronized(lock) { if (disabled) null else open(file.path) }

    /**
     * Read the RAM with [read] and write it if it differs from the last write.
     * Returns whether it wrote. [read] runs under this saver's lock (see the class
     * docs for why). A failed write throws and leaves the baseline alone, so the
     * next flush retries; the file keeps its previous contents ([writeAtomic]).
     */
    fun flushIfChanged(read: () -> ByteArray): Boolean {
        synchronized(lock) {
            if (disabled) return false
            sharedFailed = storeShared() != null
            val current = read()
            if (current.isEmpty()) return false
            if (last?.contentEquals(current) == true) return false
            // Not over what a later session of the same game has saved.
            if (!turns.write(file.absoluteFile.path, turn) { writeAtomic(file, current) }) return false
            last = current.copyOf()
            return true
        }
    }

    /**
     * [flushIfChanged], and [wrote] with its failure, or with null when the file has what was
     * read. Under the same lock, so that the last report is of the last write; and without one
     * where a later session of the game has the file, for what was read is not in it.
     */
    fun flush(wrote: (Throwable?) -> Unit, read: () -> ByteArray) = synchronized(lock) {
        var current: ByteArray? = null
        val failure = runCatching { flushIfChanged { read().also { current = it } } }.exceptionOrNull()
        val stored = current?.let { last?.contentEquals(it) } == true && !turns.isPast(file.absoluteFile.path, turn)
        isOnFile = failure == null && stored && !sharedFailed
        if (failure != null || stored) wrote(failure)
    }

    /** Claim the periodic-flush slot; false while one is already running. */
    fun tryBegin(): Boolean = busy.compareAndSet(false, true)

    /** Release the periodic-flush slot. */
    fun end() = busy.set(false)

    private companion object {
        /** See [lock]. One entry per ROM ever opened this process: a few bytes each. */
        val locks = java.util.concurrent.ConcurrentHashMap<String, Any>()
        val turns = Turns()
    }
}
