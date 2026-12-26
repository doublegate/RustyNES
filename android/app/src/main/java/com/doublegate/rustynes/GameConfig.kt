package com.doublegate.rustynes

import android.content.Context
import android.util.Log
import kotlinx.coroutines.Dispatchers
import org.json.JSONObject
import java.io.File

/**
 * Per-game settings remembered by ROM SHA-256 (v1.8.5) — a small JSON map in
 * `filesDir` (`game_config.json`): the preferred video filter, so each game reopens
 * with the look you last chose for it (a game with no entry uses the global default),
 * and, from v3.8.2, whether the player gave the cartridge four screens.
 */
object GameConfig {
    private fun file(context: Context) = File(context.filesDir, "game_config.json")

    private fun readAll(context: Context): JSONObject =
        runCatching { JSONObject(file(context).readText()) }.getOrDefault(JSONObject())

    /** The remembered video-filter ordinal for [sha], or null if none is stored. */
    fun filter(context: Context, sha: String): Int? {
        val o = readAll(context).optJSONObject(sha) ?: return null
        return if (o.has("filter")) o.getInt("filter") else null
    }

    /** Remember [filter] (a [VideoFilter] ordinal) as [sha]'s preferred filter. */
    fun setFilter(context: Context, sha: String, filter: Int) {
        update(file(context), sha) { it.put("filter", filter) }
    }

    /**
     * v3.8.2 (`T-MIRRORING-SETTING-HOSTS`): whether the player gave [sha] four
     * screens. Unlike the filter this changes what the console does, so the bridge
     * decides whether the cartridge takes it, and refuses it under a movie or
     * netplay.
     */
    fun fourScreens(context: Context, sha: String): Boolean =
        readAll(context).optJSONObject(sha)?.optBoolean("fourScreens", false) ?: false

    /** Remember [on] as [sha]'s four-screen setting. False: it could not be kept. */
    fun setFourScreens(context: Context, sha: String, on: Boolean): Boolean =
        update(file(context), sha) { if (on) it.put("fourScreens", true) else it.remove("fourScreens") }

    /**
     * Where a player's changes are stored: one at a time and in the order they were
     * made. On `Dispatchers.IO` the last of two quick taps could be stored first, and
     * the file then said the opposite of the console (review on #838).
     */
    internal val storing = Dispatchers.IO.limitedParallelism(1)

    /**
     * Change [sha]'s entry in [file], one change at a time: each reads the whole file and
     * writes it back, so of two at once, on two `Dispatchers.IO` threads, one was lost
     * (review on #838). Whoever writes this file holds this object's lock
     * ([RomKeyMigration] too).
     *
     * Returns whether it is stored; a failure is logged. A file that is there and cannot
     * be read is not written: it holds the other games' settings. One that is no JSON is
     * copied beside itself first ([setAside]), and not written without that copy.
     */
    internal fun update(file: File, sha: String, change: (JSONObject) -> Unit): Boolean =
        synchronized(this) {
            runCatching {
                // The bytes, for the copy: text that is no UTF-8 would not come back as it was.
                val bytes = if (file.exists()) file.readBytes() else "{}".toByteArray()
                val text = bytes.decodeToString()
                val all = runCatching { JSONObject(text) }.getOrElse {
                    if (text.isNotBlank()) {
                        Log.w("RustyNES", "$file is damaged; the settings start anew beside a copy of it", it)
                        setAside(file, bytes)
                    }
                    JSONObject()
                }
                val entry = all.optJSONObject(sha) ?: JSONObject()
                change(entry)
                all.put(sha, entry)
                writeAtomic(file, all.toString().toByteArray())
            }.onFailure { Log.w("RustyNES", "a game's setting was not stored", it) }.isSuccess
        }
}
