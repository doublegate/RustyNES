package com.doublegate.rustynes

import android.content.Context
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
        val all = readAll(context)
        val o = all.optJSONObject(sha) ?: JSONObject()
        o.put("filter", filter)
        all.put(sha, o)
        runCatching { writeAtomic(file(context), all.toString().toByteArray()) }
    }

    /**
     * v3.8.2 (`T-MIRRORING-SETTING-HOSTS`): whether the player gave [sha] four
     * screens. Unlike the filter this changes what the console does, so the bridge
     * decides whether the cartridge takes it, and refuses it under a movie or
     * netplay.
     */
    fun fourScreens(context: Context, sha: String): Boolean =
        readAll(context).optJSONObject(sha)?.optBoolean("fourScreens", false) ?: false

    /** Remember [on] as [sha]'s four-screen setting. */
    fun setFourScreens(context: Context, sha: String, on: Boolean) {
        val all = readAll(context)
        val o = all.optJSONObject(sha) ?: JSONObject()
        if (on) o.put("fourScreens", true) else o.remove("fourScreens")
        all.put(sha, o)
        runCatching { writeAtomic(file(context), all.toString().toByteArray()) }
    }
}
