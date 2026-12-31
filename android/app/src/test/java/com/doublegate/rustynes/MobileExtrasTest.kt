package com.doublegate.rustynes

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * v3.7.0 (D24 row 3, `T-RA-HARDCORE-RESUME`): the pure decisions behind the
 * equalizer, the Game Genie picks and the hardcore auto-resume notice, on the JVM.
 * The filter, the catalog and the correction are the bridge's, tested on the host by
 * `cargo test -p rustynes-mobile` (its `extras` module).
 */
class MobileExtrasTest {
    // --- T-RA-HARDCORE-RESUME: the decision path ---------------------------------

    /** Hardcore with RA enabled never loads the on-background state, and says why. */
    @Test
    fun hardcore_skips_the_resume_and_shows_the_notice() {
        val d = AutoResume.decide(hasSlot = true, raEnabled = true, hardcore = true)
        assertEquals(AutoResume.SKIP_HARDCORE, d)
        assertEquals(R.string.notice_hardcore_resume, d.notice)
    }

    /** Casual RA, RA off, or RA off with a stale hardcore switch: the state loads. */
    @Test
    fun outside_hardcore_the_state_loads_silently() {
        for ((ra, hc) in listOf(true to false, false to false, false to true)) {
            val d = AutoResume.decide(hasSlot = true, raEnabled = ra, hardcore = hc)
            assertEquals("ra=$ra hardcore=$hc", AutoResume.LOAD, d)
            assertNull(d.notice)
        }
    }

    /** The hardcore switch alone does not cost a player without a login the state. */
    @Test
    fun without_a_saved_login_the_state_loads() {
        val cases = listOf(
            Triple(false, "t", "User"),
            Triple(true, "", "User"),
            Triple(true, "t", ""),
        )
        for ((enabled, token, user) in cases) {
            val saved = AutoResume.savedLogin(enabled, token, user)
            assertFalse("$enabled '$token' '$user'", saved)
            assertEquals(AutoResume.LOAD, AutoResume.decide(true, saved, hardcore = true))
        }
        assertTrue(AutoResume.savedLogin(true, "t", "User"))
    }

    /** Without a saved state there is nothing to refuse, so no notice either way. */
    @Test
    fun no_slot_is_a_plain_power_on_without_a_notice() {
        for (ra in listOf(true, false)) for (hc in listOf(true, false)) {
            val d = AutoResume.decide(hasSlot = false, raEnabled = ra, hardcore = hc)
            assertEquals(AutoResume.NONE, d)
            assertNull(d.notice)
        }
    }

    /** A load the bridge itself refused for hardcore gets the notice; any other failure none. */
    @Test
    fun a_bridge_refusal_for_hardcore_also_gets_the_notice() {
        assertEquals(AutoResume.SKIP_HARDCORE, AutoResume.afterRefusal(true))
        assertEquals(R.string.notice_hardcore_resume, AutoResume.afterRefusal(true).notice)
        assertEquals(AutoResume.NONE, AutoResume.afterRefusal(false))
        assertNull(AutoResume.afterRefusal(false).notice)
    }

    // --- the equalizer's stored gains -------------------------------------------

    @Test
    fun eq_gains_round_trip() {
        // -12.0 .. +10.8 dB, all inside the slider range (decode clamps to +/-12).
        val g = FloatArray(EqPrefs.BANDS) { (it - 10) * 1.2f }
        assertArrayEquals(g, EqPrefs.decode(EqPrefs.encode(g)), 0f)
    }

    /** Absent, wrong-length or unparsable preferences are the flat bank (EQ off). */
    @Test
    fun a_bad_stored_preference_is_flat() {
        for (bad in listOf(null, "", "1,2,3", (0 until 21).joinToString(","), "a" + ",0".repeat(19))) {
            val g = EqPrefs.decode(bad)
            assertEquals(EqPrefs.BANDS, g.size)
            assertTrue("$bad", EqPrefs.isFlat(g))
        }
    }

    /** Out-of-range values clamp to the slider range; non-finite ones become 0 dB. */
    @Test
    fun stored_gains_are_clamped_and_never_nan() {
        val stored = (listOf("40", "-40", "NaN", "Infinity") + List(16) { "0" }).joinToString(",")
        val g = EqPrefs.decode(stored)
        assertEquals(12f, g[0], 0f)
        assertEquals(-12f, g[1], 0f)
        assertEquals(0f, g[2], 0f)
        assertEquals(0f, g[3], 0f)
        assertTrue(g.all { it.isFinite() })
    }

    @Test
    fun band_labels() {
        assertEquals("25 Hz", EqPrefs.bandLabel(25f))
        assertEquals("630 Hz", EqPrefs.bandLabel(630f))
        assertEquals("1 kHz", EqPrefs.bandLabel(1000f))
        assertEquals("1.6 kHz", EqPrefs.bandLabel(1600f))
        assertEquals("12.5 kHz", EqPrefs.bandLabel(12500f))
    }

    // --- the per-game Game Genie picks ------------------------------------------

    @Test
    fun picks_round_trip_and_drop_junk() {
        val set = setOf("SXIOPO", "AEKPTZGA")
        assertEquals(set, CheatPicks.decode(CheatPicks.encode(set)))
        assertEquals(setOf("SXIOPO"), CheatPicks.decode("sxiopo,,X,TOOLONGCODE,12345678, SXIOPO "))
        assertTrue(CheatPicks.decode(null).isEmpty())
    }

    @Test
    fun toggling_a_pick() {
        val a = CheatPicks.toggle(emptySet(), "sxiopo", true)
        assertEquals(setOf("SXIOPO"), a)
        assertEquals(emptySet<String>(), CheatPicks.toggle(a, "SXIOPO", false))
    }

    /** v3.8.3 (`T-RA-LOGIN-FOLLOWUPS`): a refused change and an unreadable bridge store nothing. */
    @Test
    fun a_refused_or_unread_change_leaves_the_stored_codes() {
        val now = Result.success(setOf("SXIOPO"))
        val none = Result.success(emptySet<String>())
        assertEquals(setOf("SXIOPO"), CheatPicks.toStore(refused = false, hardcore = false, now))
        assertEquals("the last one was removed", emptySet<String>(), CheatPicks.toStore(false, false, none))
        assertNull("refused", CheatPicks.toStore(refused = true, hardcore = false, now))
        assertNull("hardcore names no code", CheatPicks.toStore(refused = false, hardcore = true, none))
        assertNull("not read", CheatPicks.toStore(false, false, Result.failure(IllegalStateException())))
    }

    /** v3.8.4: the message says that the state is kept for later, so nothing writes over it. */
    @Test
    fun `a state that hardcore did not resume keeps its slot`() {
        val kept = AutoResume.entries.filter { it.keepsSlot }
        assertEquals(listOf(AutoResume.SKIP_HARDCORE), kept)
        assertTrue(AutoResume.decide(hasSlot = true, raEnabled = true, hardcore = true).keepsSlot)
        assertFalse(AutoResume.decide(hasSlot = false, raEnabled = true, hardcore = true).keepsSlot)
    }

    /** v3.8.4: of two pads one can be put on P3, which only the adapter reads. */
    @Test
    fun `the adapter follows the ports and not the number of pads`() {
        for ((ports, needed) in listOf(
            emptyList<Int>() to false,
            listOf(0, 1) to false,
            listOf(0, 2) to true,
            listOf(3) to true,
            listOf(0, 1, 2) to true,
        )) {
            assertEquals("$ports", needed, fourScoreFor(ports))
        }
        assertEquals("what the bridge takes", 2..4, LAN_PLAYERS)
    }

    /** What the app does where no test can run it: each of these was a fault up to v3.8.3. */
    @Test
    fun `the loop and the settings do what they say`() {
        val app = java.io.File("src/main/java/com/doublegate/rustynes/MainActivity.kt").readText()
        assertTrue("the TV has the picture that is shown", "castManager.pushFrame(presented)" in app)
        assertTrue("a pulse is counted in frames", "if (frameRan) gamepad.onFrameTick()" in app)
        assertTrue("a match goes on", "(!emulator.paused || ctrl.npIsActive())" in app)
        val paused = app.substringAfter("audio.pause() // AND-03").substringBefore("audio.resume()")
        for (call in listOf("ctrl.raPoll()", "pollAchievements()", "sayWarnings(ctrl)")) assertTrue(call, call in paused)
        assertTrue("there is what the message asks for", "ctrl.powerCycle()" in app)
        val identify = app.substringAfter("fun raIdentifyGame()").substringBefore("fun raSaveProgress(")
        assertFalse("of the game that asked", "emulator.romSha ?:" in identify)
        assertTrue("if (asked && emulator.session === session) raGameLoaded = true" in identify)
        assertTrue("prepared.resume.keepsSlot" in app && "!keepsSlot && AutoSlot.keep(" in app)
        // Nothing is said to have worked without a game.
        for (picker in listOf("palettePicker", "moviePicker", "hdpackPicker", "scriptPicker")) {
            val chosen = app.substringAfter("val $picker = ").substringBefore("\n    }\n")
            assertTrue(picker, "openGame()" in chosen && "ctrl?." !in chosen)
            assertTrue(picker, "withContext(Dispatchers.IO)" in chosen)
        }
        val off = app.substringAfter("onRaEnabledChange = { on ->").substringBefore("raHardcore = settings.raHardcore,\n            onRa")
        assertTrue("off is off", "raLogout()" in off && "startSavedLogin(" in off)
    }
}
