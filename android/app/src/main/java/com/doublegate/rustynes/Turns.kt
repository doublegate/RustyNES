// SPDX-License-Identifier: GPL-3.0-or-later
package com.doublegate.rustynes

import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicLong

/**
 * v3.8.3: who may write a file that several sessions of one game have in common. Every
 * session that begins takes a turn, and once a later one has written the file an earlier
 * one no longer does. The last write of a session that ended runs on another thread, and
 * may come after the same game was opened again and has gone on.
 */
internal class Turns {
    private val last = AtomicLong()

    /** The turn that last wrote each file, which is also the lock for writing it: a slow
     *  write holds up no other game's. */
    private class Written(var turn: Long = 0)

    private val written = ConcurrentHashMap<String, Written>()

    /** A turn for a session that begins, later than all before it. */
    fun next(): Long = last.incrementAndGet()

    /** Run [block], which writes [key], unless a later turn has; whether it ran. */
    fun write(key: String, turn: Long, block: () -> Unit): Boolean {
        val file = written.computeIfAbsent(key) { Written() }
        synchronized(file) {
            if (file.turn > turn) return false
            block()
            file.turn = turn
            return true
        }
    }

    /** Whether a turn later than [turn] has written [key], so that what is there is not its own. */
    fun isPast(key: String, turn: Long): Boolean {
        val file = written[key] ?: return false
        return synchronized(file) { file.turn > turn }
    }
}
