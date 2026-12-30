// SPDX-License-Identifier: GPL-3.0-or-later
package com.doublegate.rustynes

/*
 * v3.8.3: two copies of one slot in the cloud. Play Games opens with the policy "manual", so it
 * decides nothing: two devices that both wrote while they were offline leave two copies, and
 * each is handed over. What is done with them is decided here, without the service, and
 * `docs/android.md` has the table; `CloudConflictTest` compares it with this file.
 */

/** What is done with two copies. */
internal enum class Settle {
    /** Keep the one the cloud has: nothing is lost with the other. */
    SERVER,

    /** Keep the one this device had sent. */
    MINE,

    /** The player is to say. */
    ASK,

    /** Nothing: both stay. */
    LEAVE,
}

/**
 * [server] is the copy the cloud has and [mine] the one that Play Games holds for this device;
 * null for one that cannot be read. [past] has the hashes of the copies this device is past:
 * it has sent them, taken them or given them up, and what it holds itself is one of them or
 * later. Time stamps have no say.
 */
internal fun settle(server: ByteArray?, mine: ByteArray?, past: Collection<String>): Settle = when {
    // It could be the one that is wanted.
    server == null || mine == null -> Settle.LEAVE
    server.contentEquals(mine) -> Settle.SERVER
    // Made and never written.
    mine.isEmpty() -> Settle.SERVER
    server.isEmpty() -> Settle.MINE
    // What this device sent it also has: then the other is the one to be asked about.
    sha256Hex(mine) in past -> Settle.SERVER
    sha256Hex(server) in past -> Settle.MINE
    else -> Settle.ASK
}

/** Two copies as the service hands them over. */
internal interface TwoCopies<out S> {
    val server: ByteArray?
    val mine: ByteArray?

    /** Keep one. The service answers as it does to an open, which can be with two copies again. */
    fun keep(mine: Boolean, then: (Opened<S>) -> Unit)

    /** Close both as they are. */
    fun leave()
}

/** What came of opening a slot. */
internal sealed interface Opened<out S> {
    class One<out S>(val snapshot: S) : Opened<S>

    class Two<out S>(val copies: TwoCopies<S>) : Opened<S>

    /** It did not open: no such slot, or no service. */
    data object None : Opened<Nothing>

    /** There are two, and they stay for now. */
    data object Unsettled : Opened<Nothing>
}

/** How often in a row the service may answer a settled conflict with another. */
internal const val SETTLE_TRIES = 4

/** Settle what can be settled without the player. [done] gets a [Opened.Two] to ask about. */
internal fun <S> settleAll(
    opened: Opened<S>,
    past: Collection<String>,
    tries: Int = SETTLE_TRIES,
    done: (Opened<S>) -> Unit,
) {
    val copies = (opened as? Opened.Two)?.copies ?: return done(opened)
    val settle = settle(copies.server, copies.mine, past)
    when {
        settle == Settle.ASK -> done(opened)
        settle == Settle.LEAVE || tries == 0 -> {
            copies.leave()
            done(Opened.Unsettled)
        }
        else -> copies.keep(settle == Settle.MINE) { settleAll(it, past, tries - 1, done) }
    }
}

/**
 * What the service answers after the player has [chosen] a copy. With one exception nothing more
 * is settled here: two copies again, unless they are the same or one is empty, are a new
 * question. And the choice has been carried out only if the copy that is kept in the end has
 * the bytes that were chosen; [read] gives them and closes it. Else [Opened.Unsettled].
 */
internal fun <S> settleChoice(
    opened: Opened<S>,
    chosen: ByteArray,
    read: (S) -> ByteArray?,
    done: (Opened<S>) -> Unit,
) = settleAll(opened, past = emptyList()) {
    val other = it is Opened.One && read(it.snapshot)?.contentEquals(chosen) != true
    done(if (other) Opened.Unsettled else it)
}

/** Whether a chosen copy may go into a slot that holds [now]: only if that is still what it
 *  [asked] about, held when the player got the question. */
internal fun mayReplaceSlot(now: ByteArray?, asked: ByteArray?): Boolean =
    now != null && asked != null && now.contentEquals(asked)

/** What became of the player's choice between two copies. */
enum class Chosen {
    /** The cloud has the chosen one, and so has this device, where it was to. */
    YES,

    /** The cloud still has both, or another has come: nothing was changed anywhere. */
    NOT_SETTLED,

    /** The cloud has the chosen one, and the other is gone there; this device's slot could not
     *  be written and still has its own. */
    NOT_HERE;

    /** What the player is told, if anything. */
    val notice: Int?
        get() = when (this) {
            YES -> null
            NOT_SETTLED -> R.string.notice_choice_not_settled
            NOT_HERE -> R.string.notice_choice_not_here
        }

    /**
     * What to tell when the choice was [askedAgain], as a new question about two copies, or
     * [comesAgain] with the game it is about. That speaks for itself while nothing is settled.
     * Another question that is open meanwhile is no reason to say nothing.
     */
    fun toldOf(askedAgain: Boolean, comesAgain: Boolean): Int? =
        notice.takeUnless { this == NOT_SETTLED && (askedAgain || comesAgain) }
}

/** [store] the copy the cloud was just given. That is settled, whatever happens here. */
internal fun storeChosen(failed: (Exception) -> Unit, store: () -> Unit): Chosen =
    try {
        store()
        Chosen.YES
    } catch (e: Exception) {
        failed(e)
        Chosen.NOT_HERE
    }

/** The answer to asking the cloud for a slot. */
sealed interface Pulled {
    /** There is no copy, or it could not be had. */
    data object Nothing : Pulled

    class Copy(val bytes: ByteArray) : Pulled

    /** Two copies that the player has to choose between. */
    class Conflict(val conflict: SaveConflict) : Pulled

    /** There is something that could not be read or settled. It is left as it is. */
    data object Unsettled : Pulled
}
