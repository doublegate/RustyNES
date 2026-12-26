package com.doublegate.rustynes

import uniffi.rustynes_mobile.npHostedAvailable
import android.content.Context
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.ui.unit.dp
import kotlin.math.roundToInt

/**
 * User settings (v1.8.3), Compose-observable and persisted in `SharedPreferences`.
 * Pure host/UI policy — none of it touches emulation determinism.
 */
/** App theme: follow the system, or force light/dark. */
enum class ThemeMode(val label: String) { System("System"), Light("Light"), Dark("Dark") }

/** On-screen button haptic strength (Off disables the Vibrator entirely). */
enum class HapticLevel(val label: String) { Off("Off"), Low("Low"), Medium("Medium"), High("High") }

/**
 * Which physical screen the controller is currently drawn on. Each mode remembers
 * its own controller size + opacity (item 5): Cover = folded outer screen,
 * Inner = unfolded large screen, Cast = while casting gameplay to an external
 * display (the controller then has the whole phone to itself).
 */
enum class ScreenMode(val label: String) { Cover("Cover"), Inner("Inner"), Cast("Cast") }

/**
 * In-app UI language (v1.8.8 "Atlas", Workstream B). [System] follows the device /
 * per-app system language (an empty BCP-47 tag = "use the platform default"); the
 * others force the named language regardless. The actual switch is applied via
 * androidx.appcompat's `AppCompatDelegate.setApplicationLocales`, which back-ports
 * Android 13's per-app language to API 24+; the chosen value is also persisted here
 * so the picker reflects it. `tag` is the BCP-47 language tag handed to
 * `LocaleListCompat.forLanguageTags` (empty = system).
 */
enum class LanguageMode(val tag: String) {
    System(""),
    English("en"),
    Spanish("es"),
    ;

    companion object {
        /** Resolve a persisted BCP-47 tag back to the enum (defaults to [System]). */
        fun fromTag(tag: String): LanguageMode =
            entries.firstOrNull { it.tag == tag } ?: System
    }
}

/**
 * Accessibility chrome theme (v1.8.8 "Atlas", Workstream I). Recolors ONLY the app
 * chrome (bars / menus / controls / Settings / status indicators) — the gameplay NES
 * picture is the ROM's own palette and is never touched. [Default] follows the normal
 * Material You / brand theme; the others are accessibility overrides that take
 * precedence over Material You dynamic color (a high-contrast or colorblind-safe
 * palette is a stronger user need than the wallpaper-derived one). The colorblind sets
 * use the Okabe-Ito qualitative palette (the de-facto colorblind-safe standard, shared
 * with the desktop v1.5.0 accessibility themes), with the hues chosen so the primary /
 * secondary / error roles stay distinguishable under each common CVD type.
 */
enum class AccessibilityTheme {
    Default,
    HighContrast,
    Deuteranopia,
    Protanopia,
    Tritanopia,
}

class AppSettings(context: Context) {
    private val prefs = context.getSharedPreferences("settings", Context.MODE_PRIVATE)

    private val _themeMode =
        mutableStateOf(ThemeMode.entries.getOrElse(prefs.getInt("theme", 0)) { ThemeMode.System })
    var themeMode: ThemeMode
        get() = _themeMode.value
        set(v) { _themeMode.value = v; prefs.edit().putInt("theme", v.ordinal).apply() }

    /** Material You dynamic color (v1.8.8 "Atlas", Workstream B). When on AND the
     *  device is Android 12+ (API 31), the chrome (bars, menus, controls, Settings)
     *  is themed from the wallpaper-derived palette; off, or on older devices, the
     *  RustyNES brand scheme is used. The gameplay letterbox stays black regardless.
     *  Defaults on (the platform default look on Android 12+); a no-op below API 31. */
    private val _dynamicColor = mutableStateOf(prefs.getBoolean("dynamicColor", true))
    var dynamicColor: Boolean
        get() = _dynamicColor.value
        set(v) { _dynamicColor.value = v; prefs.edit().putBoolean("dynamicColor", v).apply() }

    /** In-app UI language (v1.8.8 "Atlas", Workstream B). Persisted as its BCP-47
     *  tag; applied via AppCompatDelegate.setApplicationLocales. Defaults to System. */
    private val _language =
        mutableStateOf(LanguageMode.fromTag(prefs.getString("uiLanguage", "") ?: ""))
    var language: LanguageMode
        get() = _language.value
        set(v) { _language.value = v; prefs.edit().putString("uiLanguage", v.tag).apply() }

    /** Accessibility chrome theme (v1.8.8 "Atlas", Workstream I): high-contrast or a
     *  colorblind-safe (Okabe-Ito) palette for the UI chrome only. When set to anything
     *  other than [AccessibilityTheme.Default] it overrides Material You dynamic color
     *  (the accessibility need wins). The gameplay picture is never recolored. Defaults
     *  to Default (no override). */
    private val _accessibilityTheme = mutableStateOf(
        AccessibilityTheme.entries.getOrElse(prefs.getInt("a11yTheme", 0)) { AccessibilityTheme.Default },
    )
    var accessibilityTheme: AccessibilityTheme
        get() = _accessibilityTheme.value
        set(v) { _accessibilityTheme.value = v; prefs.edit().putInt("a11yTheme", v.ordinal).apply() }

    private val _filter =
        mutableStateOf(VideoFilter.entries.getOrElse(prefs.getInt("filter", 0)) { VideoFilter.None })
    var filter: VideoFilter
        get() = _filter.value
        set(v) { _filter.value = v; prefs.edit().putInt("filter", v.ordinal).apply() }

    private val _hapticLevel =
        mutableStateOf(HapticLevel.entries.getOrElse(prefs.getInt("hapticLvl", HapticLevel.Medium.ordinal)) { HapticLevel.Medium })
    var hapticLevel: HapticLevel
        get() = _hapticLevel.value
        set(v) { _hapticLevel.value = v; prefs.edit().putInt("hapticLvl", v.ordinal).apply() }

    private val _muted = mutableStateOf(prefs.getBoolean("muted", false))
    var muted: Boolean
        get() = _muted.value
        set(v) { _muted.value = v; prefs.edit().putBoolean("muted", v).apply() }

    /** Set once the user ticks "Do not show again" on the first-run dialogs. */
    private val _onboardingSuppressed = mutableStateOf(prefs.getBoolean("onboardDone", false))
    var onboardingSuppressed: Boolean
        get() = _onboardingSuppressed.value
        set(v) { _onboardingSuppressed.value = v; prefs.edit().putBoolean("onboardDone", v).apply() }

    /** Use the native wgpu SurfaceView renderer instead of the Compose Bitmap blit
     *  (v1.8.4, API 33+). Off by default; read once at launch (applies on restart). */
    private val _useGpuRenderer = mutableStateOf(prefs.getBoolean("gpuRenderer", false))
    var useGpuRenderer: Boolean
        get() = _useGpuRenderer.value
        set(v) { _useGpuRenderer.value = v; prefs.edit().putBoolean("gpuRenderer", v).apply() }

    /** v3.7.0 (`T-MOBILE-GAME-CORRECTIONS`, ADR 0051) — the per-game picture
     *  corrections (today *Rad Racer*'s coherent mid-line copy). On by default, as on
     *  the desktop (`[enhancements] disable_game_corrections = false`) and in libretro
     *  (`rustynes_game_corrections`); off shows the hardware's own picture. Applied to
     *  the running controller at once; a movie or netplay session keeps its own
     *  recorded choice until it ends (the bridge holds it). */
    private val _gameCorrections = mutableStateOf(prefs.getBoolean("gameCorrections", true))
    var gameCorrections: Boolean
        get() = _gameCorrections.value
        set(v) { _gameCorrections.value = v; prefs.edit().putBoolean("gameCorrections", v).apply() }

    /** v3.8.2 (`T-MOBILE-CHIP-REVISIONS`) — the late 2A03's repeated sample fetch and
     *  the MMC5A, both off by default as on the desktop (`[emulation]
     *  dmc_unexpected_reload`, `mmc5a`). Hardware options: movies record them and
     *  netplay peers must share them, so a change waits until either ends (the bridge
     *  holds it). */
    private val _late2a03 = mutableStateOf(prefs.getBoolean("late2a03", false))
    var late2a03: Boolean
        get() = _late2a03.value
        set(v) { _late2a03.value = v; prefs.edit().putBoolean("late2a03", v).apply() }
    private val _mmc5a = mutableStateOf(prefs.getBoolean("mmc5a", false))
    var mmc5a: Boolean
        get() = _mmc5a.value
        set(v) { _mmc5a.value = v; prefs.edit().putBoolean("mmc5a", v).apply() }

    /** v3.7.0 (D24 row 3) — the 20-band graphic EQ's gains in dB (the desktop's EQ,
     *  run by the bridge on the drained audio). All zeros (the default) is off and
     *  leaves the audio bit-identical. Stored by [EqPrefs]. */
    private val _eqGains = mutableStateOf(EqPrefs.decode(prefs.getString("eqGains", null)))
    var eqGains: FloatArray
        get() = _eqGains.value
        set(v) { _eqGains.value = v.copyOf(); prefs.edit().putString("eqGains", EqPrefs.encode(v)).apply() }

    // RetroAchievements (v1.8.6). The login token (NOT the password) is persisted so
    // a relaunch can token-login silently; the password is never stored. `raHardcore`
    // gates whether save-states/cheats are permitted while a game is identified.
    private val _raEnabled = mutableStateOf(prefs.getBoolean("raEnabled", false))
    var raEnabled: Boolean
        get() = _raEnabled.value
        set(v) { _raEnabled.value = v; prefs.edit().putBoolean("raEnabled", v).apply() }

    private val _raHardcore = mutableStateOf(prefs.getBoolean("raHardcore", false))
    var raHardcore: Boolean
        get() = _raHardcore.value
        set(v) { _raHardcore.value = v; prefs.edit().putBoolean("raHardcore", v).apply() }

    /** Cloud saves via Play Games Snapshots (v1.8.8 "Atlas", Workstream D). Opt-in; the
     *  toggle only has effect when BuildConfig.PGS_ENABLED is true AND the user is signed
     *  in to Play Games. Off by default — local saves are untouched. DISTINCT from RA. */
    private val _cloudSaves = mutableStateOf(prefs.getBoolean("cloudSaves", false))
    var cloudSavesEnabled: Boolean
        get() = _cloudSaves.value
        set(v) { _cloudSaves.value = v; prefs.edit().putBoolean("cloudSaves", v).apply() }

    /** Opt-in crash reporting (v1.8.8 "Atlas", Workstream L). Off by default to keep the
     *  "collects nothing by default" data-safety posture. When on, an uncaught-exception
     *  handler writes a LOCAL crash log the user can share — nothing is uploaded. */
    private val _crashReports = mutableStateOf(prefs.getBoolean("crashReports", false))
    var crashReportsEnabled: Boolean
        get() = _crashReports.value
        set(v) { _crashReports.value = v; prefs.edit().putBoolean("crashReports", v).apply() }

    /** The RA username (persisted; pairs with the saved token for silent re-login). */
    var raUsername: String
        get() = prefs.getString("raUsername", "") ?: ""
        set(v) { prefs.edit().putString("raUsername", v).apply() }

    /** The RA login token — persisted (NEVER the password) for a silent re-login.
     *  Encrypted at rest (AES-256-GCM, Android Keystore) via [SecurePrefs]. */
    var raToken: String
        get() = SecurePrefs.getSecret(prefs, "raToken")
        set(v) { SecurePrefs.putSecret(prefs, "raToken", v) }

    // Hardware controllers (v1.8.7). The per-pad remap tables are serialized as one
    // JSON object keyed by InputDevice.getDescriptor (stable across reconnects);
    // `autofireAB` is the global A/B autofire toggle.
    /** Serialized per-descriptor gamepad remap tables (JSON; empty = all default). */
    var gamepadRemaps: String
        get() = prefs.getString("gpRemaps", "") ?: ""
        set(v) { prefs.edit().putString("gpRemaps", v).apply() }

    private val _autofireAB = mutableStateOf(prefs.getBoolean("gpAutofireAB", false))
    var autofireAB: Boolean
        get() = _autofireAB.value
        set(v) { _autofireAB.value = v; prefs.edit().putBoolean("gpAutofireAB", v).apply() }

    /** Controller-aware UI (v1.8.7, #41): when a hardware pad is connected, hide the
     *  on-screen virtual controller and maximize the game view; disconnect restores
     *  it. Default on; the user can keep the touch controller visible regardless. */
    private val _autoHideControllerOnPad = mutableStateOf(prefs.getBoolean("gpAutoHide", true))
    var autoHideControllerOnPad: Boolean
        get() = _autoHideControllerOnPad.value
        set(v) { _autoHideControllerOnPad.value = v; prefs.edit().putBoolean("gpAutoHide", v).apply() }

    /** Cancel opposite directions (v2.9.7 "Tandem", plan item 8): Up + Down, or Left +
     *  Right, held together reach the console as neither (neutral SOCD, see
     *  [socdNeutral]). Default on -- the behaviour since v2.9.2, and the desktop's
     *  `[input] allow_opposing_directions = false`. Off passes every combination
     *  through, for games and TAS-style play that depend on it. */
    private val _cancelOpposites = mutableStateOf(prefs.getBoolean("cancelOpposites", true))
    var cancelOpposites: Boolean
        get() = _cancelOpposites.value
        set(v) { _cancelOpposites.value = v; prefs.edit().putBoolean("cancelOpposites", v).apply() }

    /** Direct-IP / LAN netplay (v1.8.6): the last "ip:port" the user joined, so the
     *  Join field prefills it. Host-only state (the bound port + LAN IP) is derived
     *  live and not persisted. */
    var lastJoinAddress: String
        get() = prefs.getString("npLastJoin", "") ?: ""
        set(v) { prefs.edit().putString("npLastJoin", v).apply() }

    /** Online (room-code) netplay (v1.8.7): the last 6-char room code the user
     *  joined, so the Join-online field prefills it. */
    var lastRoomCode: String
        get() = prefs.getString("npLastRoom", "") ?: ""
        set(v) { prefs.edit().putString("npLastRoom", v).apply() }

    // Online-netplay endpoints (v1.8.7). The Phase-B bridge has NO hardcoded
    // defaults, so Phase C supplies them and lets the user override each in the
    // "Netplay (online)" Settings section. They default to the placeholders in
    // [NetplayEndpoints] (which point at the maintainer's not-yet-hosted relay) so
    // a fresh install at least has a coherent — if non-functional until hosted —
    // config. Empty STUN falls back to the bridge's public Google STUN list.

    /** The signaling relay URL — pathless `wss://<DOMAIN>` (the `deploy/Caddyfile`
     *  proxies the WebSocket at the site root, no `/ws` segment). Empty means
     *  "no override": the hosted lobby in a build that carries one, otherwise
     *  unconfigured. v3.4.1: the default was the placeholder
     *  [NetplayEndpoints.SIGNALING_URL], which then sat in the Settings field
     *  as if it were a real relay; a stored placeholder now reads as empty. */
    var npSignalingUrl: String
        get() = (prefs.getString("npSignalingUrl", "") ?: "")
            .let { if (it.trim() == NetplayEndpoints.SIGNALING_URL) "" else it }
        set(v) { prefs.edit().putString("npSignalingUrl", v).apply() }

    /** Optional TURN relay `host:port` for the symmetric-NAT fallback (empty =
     *  punch-or-fail; cone-NAT only). Needs the hosted coturn to be useful. */
    var npTurnUrl: String
        get() = prefs.getString("npTurnUrl", "") ?: ""
        set(v) { prefs.edit().putString("npTurnUrl", v).apply() }

    /** TURN long-term-credential username (paired with [npTurnUrl]). */
    var npTurnUser: String
        get() = prefs.getString("npTurnUser", "") ?: ""
        set(v) { prefs.edit().putString("npTurnUser", v).apply() }

    /** TURN shared secret / password (paired with [npTurnUrl]). Encrypted at rest
     *  (AES-256-GCM, Android Keystore) via [SecurePrefs]. */
    var npTurnSecret: String
        get() = SecurePrefs.getSecret(prefs, "npTurnSecret")
        set(v) { SecurePrefs.putSecret(prefs, "npTurnSecret", v) }

    // Per-screen-mode (cover / inner / cast) controller size + opacity (item 5).
    // Each mode keeps its own values, so the controller is right on the narrow
    // cover screen, the large inner screen, and while casting.
    // Coerce persisted values into the slider ranges — out-of-range prefs (corrupt,
    // or a future range change) would otherwise make Material's Slider throw.
    private val scaleStates = ScreenMode.entries.associateWith {
        mutableFloatStateOf(prefs.getFloat("ctrlScale_${it.name}", 1.0f).coerceIn(0.25f, 1.1f))
    }
    private val opacityStates = ScreenMode.entries.associateWith {
        mutableFloatStateOf(prefs.getFloat("ctrlOpacity_${it.name}", 1.0f).coerceIn(0.4f, 1.0f))
    }

    fun controllerScale(mode: ScreenMode): Float = scaleStates.getValue(mode).floatValue
    fun setControllerScale(mode: ScreenMode, v: Float) {
        scaleStates.getValue(mode).floatValue = v
        prefs.edit().putFloat("ctrlScale_${mode.name}", v).apply()
    }

    fun controllerOpacity(mode: ScreenMode): Float = opacityStates.getValue(mode).floatValue
    fun setControllerOpacity(mode: ScreenMode, v: Float) {
        opacityStates.getValue(mode).floatValue = v
        prefs.edit().putFloat("ctrlOpacity_${mode.name}", v).apply()
    }

    // Per-filter shader params (v1.8.4) — tuned via the sliders that appear for the
    // selected filter on the GPU renderer. Defaults match the phone-tuned look.
    // Box-art scraper sources (v1.8.8 "Atlas", Workstream C). The library auto-match
    // tries these in order: ScreenScraper (if the user filled in their account) then
    // TheGamesDB (if a public API key is set) then the no-account libretro-thumbnails
    // corpus (always available). All are user-supplied: RustyNES bundles no art and
    // ships no keys, so the no-bundled-content posture holds. Credentials are the
    // USER's own personal account / key (never the developer's).

    /** ScreenScraper user login (ssid). Empty = don't use ScreenScraper. */
    var ssUser: String
        get() = prefs.getString("ssUser", "") ?: ""
        set(v) { prefs.edit().putString("ssUser", v).apply() }

    /** ScreenScraper user password (sspassword). Encrypted at rest (AES-256-GCM,
     *  Android Keystore) via [SecurePrefs]; stored locally only. */
    var ssPassword: String
        get() = SecurePrefs.getSecret(prefs, "ssPass")
        set(v) { SecurePrefs.putSecret(prefs, "ssPass", v) }

    /** TheGamesDB public API key (the user's own key). Empty = don't use TheGamesDB.
     *  Encrypted at rest (AES-256-GCM, Android Keystore) via [SecurePrefs]. */
    var tgdbApiKey: String
        get() = SecurePrefs.getSecret(prefs, "tgdbKey")
        set(v) { SecurePrefs.putSecret(prefs, "tgdbKey", v) }

    private fun floatState(key: String, default: Float) = mutableFloatStateOf(prefs.getFloat(key, default))
    private val _scanInt = floatState("scanInt", 0.5f)
    private val _scanRows = floatState("scanRows", 240f)
    private val _aperture = floatState("aperture", 0.10f)
    private val _ntscSat = floatState("ntscSat", 0.55f)
    private val _ntscSharp = floatState("ntscSharp", 0.08f)
    private val _ntscTint = floatState("ntscTint", 0f)
    private val _ntscPhase = floatState("ntscPhase", 0f)

    private fun putFloat(key: String, state: androidx.compose.runtime.MutableFloatState, v: Float) {
        state.floatValue = v
        prefs.edit().putFloat(key, v).apply()
    }

    var scanlineIntensity: Float
        get() = _scanInt.floatValue
        set(v) = putFloat("scanInt", _scanInt, v)
    var scanlineRows: Float
        get() = _scanRows.floatValue
        set(v) = putFloat("scanRows", _scanRows, v)
    var apertureMask: Float
        get() = _aperture.floatValue
        set(v) = putFloat("aperture", _aperture, v)
    var ntscSaturation: Float
        get() = _ntscSat.floatValue
        set(v) = putFloat("ntscSat", _ntscSat, v)
    var ntscSharpness: Float
        get() = _ntscSharp.floatValue
        set(v) = putFloat("ntscSharp", _ntscSharp, v)
    var ntscTint: Float
        get() = _ntscTint.floatValue
        set(v) = putFloat("ntscTint", _ntscTint, v)
    var ntscPhase: Float
        get() = _ntscPhase.floatValue
        set(v) = putFloat("ntscPhase", _ntscPhase, v)

    /** The four shader params for [filter], in the order the native renderer wants:
     *  Scanlines [intensity, _, rows], CRT [intensity, mask, rows], NTSC
     *  [saturation, sharpness, tint, phase], None all-zero. */
    fun filterParams(filter: VideoFilter): FloatArray = when (filter) {
        VideoFilter.Scanlines -> floatArrayOf(scanlineIntensity, 0f, scanlineRows, 0f)
        VideoFilter.Crt -> floatArrayOf(scanlineIntensity, apertureMask, scanlineRows, 0f)
        VideoFilter.Ntsc -> floatArrayOf(ntscSaturation, ntscSharpness, ntscTint, ntscPhase)
        // Bisqwit: the picture knobs (contrast/sat/bright/hue) ride in `aux`; neutral
        // (all 0) is byte-identical to the desktop default. videoPhase is per-frame.
        VideoFilter.Bisqwit -> floatArrayOf(0f, 0f, 0f, 0f)
        VideoFilter.None -> floatArrayOf(0f, 0f, 0f, 0f)
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SettingsSheet(
    settings: AppSettings,
    mode: ScreenMode,
    onLoadPalette: () -> Unit = {},
    onClearPalette: () -> Unit = {},
    onMovieRecord: () -> Unit = {},
    onMoviePlay: () -> Unit = {},
    onMovieSave: () -> Unit = {},
    onMovieStop: () -> Unit = {},
    onLoadHdpack: () -> Unit = {},
    onUnloadHdpack: () -> Unit = {},
    onLoadScript: () -> Unit = {},
    onUnloadScript: () -> Unit = {},
    raStatus: String = "Logged out",
    raUser: String? = null,
    onRaLogin: (String, String) -> Unit = { _, _ -> },
    onRaLogout: () -> Unit = {},
    raEnabled: Boolean = false,
    onRaEnabledChange: (Boolean) -> Unit = {},
    raHardcore: Boolean = false,
    onRaHardcoreChange: (Boolean) -> Unit = {},
    // Play Games cloud saves (v1.8.8 "Atlas", Workstream D) — DISTINCT from RA above.
    // Only surfaced when the Play Games build is active (BuildConfig.PGS_ENABLED).
    pgsSignedIn: Boolean = false,
    cloudSavesEnabled: Boolean = false,
    onCloudSavesChange: (Boolean) -> Unit = {},
    onPgsSignIn: () -> Unit = {},
    onLanguageChange: (LanguageMode) -> Unit = {},
    // v3.7.0 (D24 row 3, `T-MOBILE-GAME-CORRECTIONS`) — push the EQ / the correction
    // switch into the running controller (the setting itself is saved here).
    eqFrequencies: List<Float> = emptyList(),
    onEqChange: (FloatArray) -> Unit = {},
    onGameCorrectionsChange: (Boolean) -> Unit = {},
    gameCorrectionListed: Boolean = false,
    // v3.8.2 (`T-MOBILE-CHIP-REVISIONS`): push the two chip revisions.
    onChipRevisionsChange: () -> Unit = {},
    // v3.8.2: the loaded game's four-screen switch, or null when it takes none. The
    // change returns whether the console took it.
    fourScreens: Boolean? = null,
    onFourScreensChange: (Boolean) -> Boolean = { false },
    onOpenCheats: () -> Unit = {},
    onDismiss: () -> Unit,
) {
    val context = LocalContext.current
    val vibrator = remember { systemVibrator(context) }
    ModalBottomSheet(onDismissRequest = onDismiss) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 20.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(stringResource(R.string.settings_title))

            // Theme (Light / Dark / System).
            Text(stringResource(R.string.settings_theme))
            Row(
                modifier = Modifier.fillMaxWidth().selectableGroup(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                ThemeMode.entries.forEach { t ->
                    FilterChip(
                        selected = settings.themeMode == t,
                        onClick = { settings.themeMode = t },
                        label = { Text(t.label) },
                    )
                }
            }

            // Material You dynamic color (v1.8.8 "Atlas", Workstream B) — only on
            // Android 12+ (API 31), where wallpaper-derived palettes exist. The
            // gameplay letterbox stays black; this themes the chrome only.
            if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.S) {
                ToggleRow(
                    stringResource(R.string.settings_dynamic_color),
                    settings.dynamicColor,
                ) { settings.dynamicColor = it }
            }

            // Accessibility chrome theme (v1.8.8 "Atlas", Workstream I): high-contrast
            // or a colorblind-safe (Okabe-Ito) palette for the UI chrome. Overrides
            // Material You dynamic color when set (the accessibility need wins). The
            // gameplay NES picture is the ROM's palette and is never recolored.
            Text(stringResource(R.string.settings_accessibility))
            Row(
                modifier = Modifier.fillMaxWidth().selectableGroup(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                AccessibilityTheme.entries.forEach { a ->
                    FilterChip(
                        selected = settings.accessibilityTheme == a,
                        onClick = { settings.accessibilityTheme = a },
                        label = { Text(accessibilityLabel(a)) },
                    )
                }
            }

            // In-app UI language (v1.8.8 "Atlas", Workstream B). System / English /
            // Español. Applied via AppCompatDelegate.setApplicationLocales (host
            // callback), which recreates the Activity so the new locale's resources
            // take effect; the system Settings -> Apps -> RustyNES -> Language entry
            // mirrors it (auto-generated locales_config.xml).
            Text(stringResource(R.string.settings_language))
            Row(
                modifier = Modifier.fillMaxWidth().selectableGroup(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                LanguageMode.entries.forEach { lang ->
                    FilterChip(
                        selected = settings.language == lang,
                        onClick = {
                            settings.language = lang
                            onLanguageChange(lang)
                        },
                        label = { Text(languageLabel(lang)) },
                    )
                }
            }

            // Video filter (replaces the old FX cycle button).
            if (videoFiltersSupported) {
                Text(stringResource(R.string.settings_video_filter))
                Row(
                    modifier = Modifier.fillMaxWidth().selectableGroup(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    VideoFilter.entries.forEach { f ->
                        FilterChip(
                            selected = settings.filter == f,
                            onClick = { settings.filter = f },
                            label = { Text(f.label) },
                        )
                    }
                }

                // Tuning sliders for the GPU renderer — ONLY the ones for the
                // selected filter (None shows none). They drive the native shader's
                // params live; the AGSL/Bitmap path uses its own fixed look.
                if (settings.useGpuRenderer) {
                    when (settings.filter) {
                        VideoFilter.None -> {}
                        VideoFilter.Scanlines -> {
                            ParamSlider("Scanline intensity", settings.scanlineIntensity, 0f..1f) { settings.scanlineIntensity = it }
                            ParamSlider("Scanline count", settings.scanlineRows, 120f..480f, "%.0f") { settings.scanlineRows = it }
                        }
                        VideoFilter.Crt -> {
                            ParamSlider("Scanline intensity", settings.scanlineIntensity, 0f..1f) { settings.scanlineIntensity = it }
                            ParamSlider("Scanline count", settings.scanlineRows, 120f..480f, "%.0f") { settings.scanlineRows = it }
                            ParamSlider("Aperture mask", settings.apertureMask, 0f..0.5f) { settings.apertureMask = it }
                        }
                        VideoFilter.Ntsc -> {
                            ParamSlider("Saturation", settings.ntscSaturation, 0f..2f) { settings.ntscSaturation = it }
                            ParamSlider("Sharpness", settings.ntscSharpness, 0f..1f) { settings.ntscSharpness = it }
                            ParamSlider("Tint", settings.ntscTint, -0.5f..0.5f) { settings.ntscTint = it }
                            ParamSlider("Phase", settings.ntscPhase, 0f..1f) { settings.ntscPhase = it }
                        }
                        // Bisqwit runs at its neutral picture knobs (matching the
                        // desktop default); no sliders for now.
                        VideoFilter.Bisqwit -> {}
                    }
                }
            }

            // Custom NES palette (v1.8.5) — load a .pal file (a 192-byte RGB table)
            // applied live to the running core, or reset to the built-in palette.
            Text(stringResource(R.string.settings_custom_palette))
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                TextButton(onClick = onLoadPalette) { Text(stringResource(R.string.settings_load_pal)) }
                TextButton(onClick = onClearPalette) { Text(stringResource(R.string.settings_reset)) }
            }

            // v3.7.0 (`T-MOBILE-GAME-CORRECTIONS`, ADR 0051) — the per-game picture
            // corrections: on (the default) hides a listed game's authentic hardware
            // glitch (Rad Racer's dash right of the road); off draws the hardware's
            // picture. A movie or netplay session keeps its own recorded choice.
            ToggleRow(
                stringResource(R.string.settings_game_corrections),
                settings.gameCorrections,
            ) {
                settings.gameCorrections = it
                onGameCorrectionsChange(it)
            }
            Text(
                stringResource(
                    if (gameCorrectionListed) R.string.settings_game_corrections_hint_listed
                    else R.string.settings_game_corrections_hint,
                ),
                style = androidx.compose.material3.MaterialTheme.typography.bodySmall,
            )
            // v3.8.2 (`T-MOBILE-CHIP-REVISIONS`): the desktop's two chip revisions.
            ToggleRow(stringResource(R.string.settings_late_2a03), settings.late2a03) {
                settings.late2a03 = it
                onChipRevisionsChange()
            }
            Text(
                stringResource(R.string.settings_late_2a03_hint),
                style = androidx.compose.material3.MaterialTheme.typography.bodySmall,
            )
            ToggleRow(stringResource(R.string.settings_mmc5a), settings.mmc5a) {
                settings.mmc5a = it
                onChipRevisionsChange()
            }
            Text(
                stringResource(R.string.settings_mmc5a_hint),
                style = androidx.compose.material3.MaterialTheme.typography.bodySmall,
            )
            // v3.8.2 (`T-MIRRORING-SETTING-HOSTS`, ADR 0031): this game only.
            fourScreens?.let { initial ->
                var on by remember(initial) { mutableStateOf(initial) }
                ToggleRow(stringResource(R.string.settings_four_screens), on) {
                    if (onFourScreensChange(it)) on = it
                }
                Text(
                    stringResource(R.string.settings_four_screens_hint),
                    style = androidx.compose.material3.MaterialTheme.typography.bodySmall,
                )
            }

            // v3.7.0 (D24 row 3) — the Game Genie code database (the desktop's
            // catalog, through the bridge) and typed codes.
            Text(stringResource(R.string.settings_cheats))
            TextButton(onClick = onOpenCheats) { Text(stringResource(R.string.settings_open_cheats)) }

            // v3.7.0 (D24 row 3) — the 20-band graphic equalizer (the desktop's EQ,
            // run by the bridge on the drained audio). Flat is off and bit-identical.
            if (eqFrequencies.size == EqPrefs.BANDS) {
                var eqOpen by remember { mutableStateOf(!EqPrefs.isFlat(settings.eqGains)) }
                ToggleRow(stringResource(R.string.settings_equalizer), eqOpen) { eqOpen = it }
                if (eqOpen) {
                    var gains by remember { mutableStateOf(settings.eqGains.copyOf()) }
                    eqFrequencies.forEachIndexed { i, hz ->
                        ParamSlider(
                            EqPrefs.bandLabel(hz) + " (dB)",
                            gains[i],
                            -EqPrefs.LIMIT_DB..EqPrefs.LIMIT_DB,
                            "%+.1f",
                        ) { v ->
                            val next = gains.copyOf().also { it[i] = v }
                            gains = next
                            settings.eqGains = next
                            onEqChange(next)
                        }
                    }
                    TextButton(onClick = {
                        gains = EqPrefs.flat()
                        settings.eqGains = gains
                        onEqChange(gains)
                    }) { Text(stringResource(R.string.settings_equalizer_flat)) }
                }
            }

            // TAS movie (v1.8.5) — record/play deterministic .rnm movies. Record
            // power-cycles; Stop & save writes the .rnm; Play seeks to its start.
            Text(stringResource(R.string.settings_tas_movie))
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                TextButton(onClick = onMovieRecord) { Text(stringResource(R.string.settings_record)) }
                TextButton(onClick = onMovieSave) { Text(stringResource(R.string.settings_stop_save)) }
            }
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                TextButton(onClick = onMoviePlay) { Text(stringResource(R.string.settings_play)) }
                TextButton(onClick = onMovieStop) { Text(stringResource(R.string.settings_stop)) }
            }

            // HD-pack (v1.8.5) — load a Mesen-style .zip pack (hires.txt + PNG tiles).
            // While active the picture upscales through the Bitmap path (the GPU
            // renderer is bypassed, since its texture is fixed at 256x240).
            Text(stringResource(R.string.settings_hdpack))
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                TextButton(onClick = onLoadHdpack) { Text(stringResource(R.string.settings_load_zip)) }
                TextButton(onClick = onUnloadHdpack) { Text(stringResource(R.string.settings_unload)) }
            }

            // Lua scripting (v1.8.6) — load a sandboxed `.lua` script (per-frame
            // callback, gated writes, no io/os/net); its print output shows on-screen.
            Text(stringResource(R.string.settings_lua_script))
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                TextButton(onClick = onLoadScript) { Text(stringResource(R.string.settings_load_lua)) }
                TextButton(onClick = onUnloadScript) { Text(stringResource(R.string.settings_unload)) }
            }

            // RetroAchievements (v1.8.6) — opt-in login + hardcore toggle. The token
            // (never the password) is persisted for a silent re-login. While logged in
            // the user + score are shown with a Log out button; otherwise the login
            // fields. Hardcore disables save-states/rewind while a game is identified.
            Text(stringResource(R.string.settings_retroachievements))
            ToggleRow(stringResource(R.string.settings_enable_ra), raEnabled, onRaEnabledChange)
            if (raEnabled) {
                if (raUser != null) {
                    Text(stringResource(R.string.settings_signed_in_as, raUser))
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        TextButton(onClick = onRaLogout) { Text(stringResource(R.string.settings_log_out)) }
                    }
                } else {
                    var raName by remember { mutableStateOf("") }
                    var raPass by remember { mutableStateOf("") }
                    OutlinedTextField(
                        value = raName,
                        onValueChange = { raName = it },
                        label = { Text(stringResource(R.string.settings_username)) },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    OutlinedTextField(
                        value = raPass,
                        onValueChange = { raPass = it },
                        label = { Text(stringResource(R.string.settings_password)) },
                        singleLine = true,
                        visualTransformation = PasswordVisualTransformation(),
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                        modifier = Modifier.fillMaxWidth(),
                    )
                    Button(
                        onClick = { onRaLogin(raName.trim(), raPass) },
                        enabled = raName.isNotBlank() && raPass.isNotEmpty(),
                    ) { Text(stringResource(R.string.settings_log_in)) }
                }
                ToggleRow(stringResource(R.string.settings_hardcore_mode), raHardcore, onRaHardcoreChange)
                Text(raStatus)
            }

            // Play Games — cloud saves (v1.8.8 "Atlas", Workstream D). DELIBERATELY
            // SEPARATE from RetroAchievements above: PGS is the native Google Play
            // games-UX layer (cloud-synced save-states + platform achievements), RA is
            // the per-game retro-achievement community service. Only shown when the Play
            // Games build is active; sign-in is PGS v2 auto-sign-in with a manual nudge.
            if (BuildConfig.PGS_ENABLED) {
                Text(stringResource(R.string.settings_play_games))
                if (pgsSignedIn) {
                    ToggleRow(
                        stringResource(R.string.settings_cloud_saves),
                        cloudSavesEnabled,
                        onCloudSavesChange,
                    )
                    Text(
                        stringResource(R.string.settings_cloud_saves_hint),
                        style = androidx.compose.material3.MaterialTheme.typography.bodySmall,
                    )
                } else {
                    Text(
                        stringResource(R.string.settings_play_games_signin_hint),
                        style = androidx.compose.material3.MaterialTheme.typography.bodySmall,
                    )
                    Button(onClick = onPgsSignIn) {
                        Text(stringResource(R.string.settings_play_games_signin))
                    }
                }
            }

            // Opt-in crash reporting (v1.8.8 "Atlas", Workstream L). Off by default to
            // keep the "collects nothing by default" posture; when on, an uncaught-
            // exception handler writes a LOCAL crash log the user can share — nothing is
            // uploaded by the app. Always available (no Play project needed).
            Text(stringResource(R.string.settings_diagnostics))
            ToggleRow(
                stringResource(R.string.settings_crash_reports),
                settings.crashReportsEnabled,
            ) { settings.crashReportsEnabled = it }
            Text(
                stringResource(R.string.settings_crash_reports_hint),
                style = androidx.compose.material3.MaterialTheme.typography.bodySmall,
            )

            // Netplay (online) endpoints (v1.8.7). The bridge has NO hardcoded
            // defaults, so these supply them. The signaling URL defaults to the
            // clearly-placeholder relay; until the maintainer hosts the `deploy/`
            // stack and sets a real URL here, only LAN netplay works. TURN is
            // optional (cone-NAT hole-punch works without it); fill all three to
            // enable the symmetric-NAT relay fallback.
            Text(stringResource(R.string.settings_netplay_online))
            Text(
                // v3.4.1: a build carrying the hosted lobby needs no relay set.
                stringResource(
                    if (npHostedAvailable()) R.string.settings_netplay_online_hint_hosted
                    else R.string.settings_netplay_online_hint,
                ),
                style = androidx.compose.material3.MaterialTheme.typography.bodySmall,
            )
            var npSig by remember { mutableStateOf(settings.npSignalingUrl) }
            OutlinedTextField(
                value = npSig,
                onValueChange = { npSig = it; settings.npSignalingUrl = it },
                label = { Text(stringResource(R.string.settings_signaling_url)) },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            var npTUrl by remember { mutableStateOf(settings.npTurnUrl) }
            OutlinedTextField(
                value = npTUrl,
                onValueChange = { npTUrl = it; settings.npTurnUrl = it },
                label = { Text(stringResource(R.string.settings_turn_url)) },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            var npTUser by remember { mutableStateOf(settings.npTurnUser) }
            OutlinedTextField(
                value = npTUser,
                onValueChange = { npTUser = it; settings.npTurnUser = it },
                label = { Text(stringResource(R.string.settings_turn_user)) },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )
            var npTSecret by remember { mutableStateOf(settings.npTurnSecret) }
            OutlinedTextField(
                value = npTSecret,
                onValueChange = { npTSecret = it; settings.npTurnSecret = it },
                label = { Text(stringResource(R.string.settings_turn_secret)) },
                singleLine = true,
                visualTransformation = PasswordVisualTransformation(),
                keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                modifier = Modifier.fillMaxWidth(),
            )

            // Box-art sources (v1.8.8 "Atlas", Workstream C). Optional power-user
            // credentials for the library's "Find box art" auto-match. The libretro
            // corpus always works with no account; filling in a ScreenScraper account
            // or a TheGamesDB API key adds those richer DBs (tried first). All values
            // are the user's own and stored locally only — RustyNES ships none.
            Text(stringResource(R.string.settings_box_art_sources))
            Text(
                stringResource(R.string.settings_box_art_hint),
                style = androidx.compose.material3.MaterialTheme.typography.bodySmall,
            )
            // ScreenScraper credential fields are hidden until RustyNES has a
            // registered devid/softname (ScraperSources.SS_ENABLED). The client +
            // persisted fields exist; they're surfaced once the dev account lands.
            if (ScraperSources.SS_ENABLED) {
                var ssUser by remember { mutableStateOf(settings.ssUser) }
                OutlinedTextField(
                    value = ssUser,
                    onValueChange = { ssUser = it; settings.ssUser = it },
                    label = { Text(stringResource(R.string.settings_ss_user)) },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth(),
                )
                var ssPass by remember { mutableStateOf(settings.ssPassword) }
                OutlinedTextField(
                    value = ssPass,
                    onValueChange = { ssPass = it; settings.ssPassword = it },
                    label = { Text(stringResource(R.string.settings_ss_password)) },
                    singleLine = true,
                    visualTransformation = PasswordVisualTransformation(),
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                    modifier = Modifier.fillMaxWidth(),
                )
            }
            var tgdbKey by remember { mutableStateOf(settings.tgdbApiKey) }
            OutlinedTextField(
                value = tgdbKey,
                onValueChange = { tgdbKey = it; settings.tgdbApiKey = it },
                label = { Text(stringResource(R.string.settings_tgdb_key)) },
                singleLine = true,
                modifier = Modifier.fillMaxWidth(),
            )

            ToggleRow(stringResource(R.string.settings_mute_audio), settings.muted) { settings.muted = it }

            // Native wgpu SurfaceView renderer (v1.8.4, API 33+). Applies on restart.
            if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.TIRAMISU) {
                ToggleRow(stringResource(R.string.settings_gpu_renderer), settings.useGpuRenderer) {
                    settings.useGpuRenderer = it
                }
            }

            // Haptic intensity (Off / Low / Medium / High).
            Text(stringResource(R.string.settings_haptics))
            Row(
                modifier = Modifier.fillMaxWidth().selectableGroup(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                HapticLevel.entries.forEach { level ->
                    FilterChip(
                        selected = settings.hapticLevel == level,
                        onClick = { settings.hapticLevel = level },
                        label = { Text(level.label) },
                    )
                }
            }

            // Controller-aware UI (v1.8.7, #41): hide the on-screen pad + maximize the
            // game view while a hardware controller is connected (restored on unplug).
            ToggleRow(
                stringResource(R.string.settings_hide_pad_with_controller),
                settings.autoHideControllerOnPad,
            ) { settings.autoHideControllerOnPad = it }

            // v2.9.7: opposite-direction cancel (neutral SOCD), default on.
            ToggleRow(
                stringResource(R.string.settings_cancel_opposites),
                settings.cancelOpposites,
            ) { settings.cancelOpposites = it }

            // Per-screen-mode controller size + opacity (item 5). The active mode
            // is shown so it's clear which screen these apply to.
            Text(stringResource(R.string.settings_controller_screen, mode.label))
            ControllerSizeSlider(settings.controllerScale(mode), mode, vibrator, settings.hapticLevel) {
                settings.setControllerScale(mode, it)
            }
            LabeledSlider(
                "Controller opacity (${mode.label})",
                settings.controllerOpacity(mode),
                0.4f..1.0f,
                { settings.setControllerOpacity(mode, it) },
            )
        }
    }
}

/**
 * The picker label for a [LanguageMode]: System uses the localized "System default"
 * string (so it reads in the active UI language); English and Español name
 * themselves natively (the language-selector convention — each language is listed in
 * its own language regardless of the current locale). v1.8.8 "Atlas" (Workstream B).
 */
@Composable
private fun languageLabel(lang: LanguageMode): String = when (lang) {
    LanguageMode.System -> stringResource(R.string.language_system)
    LanguageMode.English -> "English"
    LanguageMode.Spanish -> "Español"
}

/** The picker label for an [AccessibilityTheme] (v1.8.8 "Atlas", Workstream I). */
@Composable
private fun accessibilityLabel(theme: AccessibilityTheme): String = stringResource(
    when (theme) {
        AccessibilityTheme.Default -> R.string.a11y_default
        AccessibilityTheme.HighContrast -> R.string.a11y_high_contrast
        AccessibilityTheme.Deuteranopia -> R.string.a11y_deuteranopia
        AccessibilityTheme.Protanopia -> R.string.a11y_protanopia
        AccessibilityTheme.Tritanopia -> R.string.a11y_tritanopia
    },
)

/**
 * A label + Switch row. v1.8.8 "Atlas" (Workstream I): the whole row is the toggle
 * (a >=48 dp d-pad/switch-access target) and its semantics are merged so TalkBack
 * reads the row as one node — "<label>, switch, on/off" — with the Switch's own
 * `toggleableState` carried up, instead of two separate unlabeled stops. The inner
 * Switch is `null`-handled (the row owns the click) so it isn't a second focus stop.
 */
@Composable
private fun ToggleRow(label: String, value: Boolean, onChange: (Boolean) -> Unit) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 48.dp)
            .toggleable(
                value = value,
                onValueChange = onChange,
                role = Role.Switch,
            ),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(label)
        Switch(checked = value, onCheckedChange = null)
    }
}

@Composable
private fun LabeledSlider(
    label: String,
    value: Float,
    range: ClosedFloatingPointRange<Float>,
    onChange: (Float) -> Unit,
) {
    Column {
        Text("$label  ${"%.0f".format(value * 100)}%")
        Slider(value = value, onValueChange = onChange, valueRange = range)
    }
}

/** A raw-value slider for a shader param (shows the value with [format], not a %). */
@Composable
private fun ParamSlider(
    label: String,
    value: Float,
    range: ClosedFloatingPointRange<Float>,
    format: String = "%.2f",
    onChange: (Float) -> Unit,
) {
    Column {
        Text("$label  ${format.format(value)}")
        Slider(value = value, onValueChange = onChange, valueRange = range)
    }
}

/** The 25-110% snap points for the controller-size slider. */
private val SIZE_TICKS = listOf(0.25f, 0.5f, 0.75f, 1.0f, 1.1f)

/**
 * Controller-size slider: a continuous 25-110% drag (the controller overruns the
 * screen edges past 100%) with a haptic tick each time the value crosses a snap
 * point, plus a quick-tap row that snaps to 25/50/75/100/110%.
 */
@Composable
private fun ControllerSizeSlider(
    value: Float,
    mode: ScreenMode,
    vibrator: android.os.Vibrator?,
    haptic: HapticLevel,
    onChange: (Float) -> Unit,
) {
    Column {
        Text("Controller size (${mode.label})  ${(value * 100).roundToInt()}%")
        Slider(
            value = value,
            onValueChange = { nv ->
                if (SIZE_TICKS.any { (value < it) != (nv < it) }) tick(vibrator, haptic)
                onChange(nv)
            },
            valueRange = 0.25f..1.1f,
        )
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            SIZE_TICKS.forEach { t ->
                TextButton(onClick = { tick(vibrator, haptic); onChange(t) }) {
                    Text("${(t * 100).roundToInt()}%")
                }
            }
        }
    }
}
