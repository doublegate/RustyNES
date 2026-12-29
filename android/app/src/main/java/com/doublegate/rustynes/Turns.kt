// SPDX-License-Identifier: GPL-3.0-or-later
package com.doublegate.rustynes

/**
 * v3.8.3: who may write a file that several sessions of one game have in common. Every
 * session that begins takes a turn, and once a later one has written the file an earlier
 * one no longer does. The last write of a session that ended runs on another thread, and
 * may come after the same game was opened again and has gone on.
 */
internal class Turns {
    private var last = 0L
    private val written = HashMap<String, Long>()

    /** A turn for a session that begins, later than all before it. */
    @Synchronized
    fun next(): Long = ++last

    /** Run [block], which writes [key], unless a later turn has; whether it ran. */
    @Synchronized
    fun write(key: String, turn: Long, block: () -> Unit): Boolean {
        if ((written[key] ?: 0) > turn) return false
        block()
        written[key] = turn
        return true
    }
}
