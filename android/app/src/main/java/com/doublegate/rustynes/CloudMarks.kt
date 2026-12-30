// SPDX-License-Identifier: GPL-3.0-or-later
package com.doublegate.rustynes

import android.content.Context

/** v3.8.3: where [CloudFiles.ours] is kept, by game: SharedPreferences `cloud-saves`. */
internal object CloudBook {
    private fun prefs(context: Context) = context.getSharedPreferences("cloud-saves", Context.MODE_PRIVATE)

    @Synchronized
    fun ours(context: Context, sha: String): List<String> =
        prefs(context).getString("ours.$sha", null)?.split(',').orEmpty()

    /** Whether it is on the drive when this returns (`commit`): see [CloudFiles.addOurs]. */
    @Synchronized
    fun add(context: Context, sha: String, hash: String): Boolean {
        val (key, prefs) = "ours.$sha" to prefs(context)
        val before = ours(context, sha)
        // One that was there already is on the drive, only not as the newest.
        return noted(prefs.getString(key, null), withHash(before, hash).joinToString(",")) {
            prefs.edit().putString(key, it).commit()
        } || hash in before
    }
}

/** How many are remembered. One is enough while every push has an outcome; more are for those
 *  that seemed to fail and arrived. */
internal const val OURS_KEPT = 16

/**
 * Write [new] in the place of [old]. SharedPreferences remembers what could not be written until
 * the app ends, and would then say of a copy that it is known, so [old] is put back.
 */
internal fun noted(old: String?, new: String, write: (String?) -> Boolean): Boolean {
    if (write(new)) return true
    write(old)
    return false
}

/** [ours] with [hash] as the newest. */
internal fun withHash(ours: List<String>, hash: String): List<String> = (ours - hash + hash).takeLast(OURS_KEPT)
