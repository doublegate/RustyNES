// SPDX-License-Identifier: GPL-3.0-or-later
package com.doublegate.rustynes

import android.content.Context

/** v3.8.3: where [CloudMarks] are kept, by game: SharedPreferences `cloud-saves`. */
internal object CloudBook {
    private fun prefs(context: Context) = context.getSharedPreferences("cloud-saves", Context.MODE_PRIVATE)

    fun marks(context: Context, sha: String): CloudMarks = prefs(context).run {
        CloudMarks(getString("cloud.$sha", null), getString("own.$sha", null), getString("save.$sha", null))
    }

    fun setMarks(context: Context, sha: String, marks: CloudMarks) {
        prefs(context).edit()
            .putString("cloud.$sha", marks.cloud)
            .putString("own.$sha", marks.own)
            .putString("save.$sha", marks.save)
            .apply()
    }

    /** The save in the automatic state that is kept here ([KeptState.savePrint]). */
    fun kept(context: Context, sha: String): String? = prefs(context).getString("kept.$sha", null)

    fun setKept(context: Context, sha: String, print: String) {
        prefs(context).edit().putString("kept.$sha", print).apply()
    }
}
