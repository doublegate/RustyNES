// SPDX-License-Identifier: GPL-3.0-or-later
package com.doublegate.rustynes

import android.content.Context

/** v3.8.3: where [CloudFiles.ours] is kept, by game: SharedPreferences `cloud-saves`. */
internal object CloudBook {
    private fun prefs(context: Context) = context.getSharedPreferences("cloud-saves", Context.MODE_PRIVATE)

    fun ours(context: Context, sha: String): List<String> =
        prefs(context).getString("ours.$sha", null)?.split(',').orEmpty()

    /** Whether it is on the drive when this returns (`commit`): see [CloudFiles.addOurs]. */
    @Synchronized
    fun add(context: Context, sha: String, hash: String): Boolean {
        val all = withHash(ours(context, sha), hash)
        return prefs(context).edit().putString("ours.$sha", all.joinToString(",")).commit()
    }
}

/** How many are remembered. One is enough while every push has an outcome; more are for those
 *  that seemed to fail and arrived. */
internal const val OURS_KEPT = 16

/** [ours] with [hash] as the newest. */
internal fun withHash(ours: List<String>, hash: String): List<String> = (ours - hash + hash).takeLast(OURS_KEPT)
