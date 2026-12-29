// SPDX-License-Identifier: GPL-3.0-or-later
package com.doublegate.rustynes

import java.util.concurrent.locks.ReentrantLock
import kotlin.concurrent.withLock

/**
 * v3.8.3: keeps a game still while another takes its place. The files of the game that ends
 * are written, then those of the one that begins are read, and the two can be the same: a
 * frame between them made progress that the new session did not have and the old one was no
 * longer let write, or wrote over the new one's.
 *
 * What changes a running game from another thread (a frame, a state from the cloud) does it
 * as a [step]; what replaces the game does so while [holding].
 */
internal class GameGate {
    internal val lock = ReentrantLock()

    /** How many hold it. Guarded by [lock]. */
    internal var holders = 0

    /** Run [block], or return null while the gate is held. [block] must not suspend. */
    inline fun <T : Any> step(block: () -> T): T? = lock.withLock { if (holders > 0) null else block() }

    /** Run [block] after the step that is under way, and let no other begin until it is done. */
    inline fun <T> holding(block: () -> T): T {
        lock.withLock { holders++ }
        try {
            return block()
        } finally {
            lock.withLock { holders-- }
        }
    }
}
