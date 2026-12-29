// SPDX-License-Identifier: GPL-3.0-or-later
package com.doublegate.rustynes

import android.content.Context

/**
 * v3.8.3: which save this device and the cloud last had in common, by game, as a name that
 * the bridge gives a save (`NesController.savePrint`). SharedPreferences `cloud-saves`.
 *
 * It answers what neither the two saves nor the clocks of two devices can: whether the
 * save here has changed since. If it has not, one from the cloud is the newer.
 */
object CloudMarks {
    private fun prefs(context: Context) = context.getSharedPreferences("cloud-saves", Context.MODE_PRIVATE)

    /** The save both sides last had, or null when that is not known. */
    fun synced(context: Context, sha: String): String? = prefs(context).getString("synced.$sha", null)

    /** The cloud has [print] now, and so has this device. */
    fun setSynced(context: Context, sha: String, print: String) {
        prefs(context).edit().putString("synced.$sha", print).apply()
    }

    /** The save in the automatic state that is kept here, which is what a push sends. */
    fun kept(context: Context, sha: String): String? = prefs(context).getString("kept.$sha", null)

    fun setKept(context: Context, sha: String, print: String) {
        prefs(context).edit().putString("kept.$sha", print).apply()
    }
}
