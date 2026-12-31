package com.doublegate.rustynes

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioTrack
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.OpenableColumns
import android.view.KeyEvent
import android.view.MotionEvent
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.OutlinedButton
import androidx.appcompat.app.AppCompatActivity
import androidx.appcompat.app.AppCompatDelegate
import androidx.core.os.LocaleListCompat
import androidx.activity.compose.BackHandler
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.core.splashscreen.SplashScreen.Companion.installSplashScreen
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.material3.adaptive.currentWindowAdaptiveInfoV2
import androidx.window.core.layout.WindowSizeClass
import androidx.compose.material3.Button
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.dynamicDarkColorScheme
import androidx.compose.material3.dynamicLightColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.foundation.focusGroup
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.focus.FocusDirection
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.FilterQuality
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.res.stringResource
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import kotlinx.collections.immutable.ImmutableList
import kotlinx.collections.immutable.persistentListOf
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.isActive
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import uniffi.rustynes_mobile.HostWarning
import uniffi.rustynes_mobile.InternalException
import uniffi.rustynes_mobile.MobileException
import uniffi.rustynes_mobile.NesController
import uniffi.rustynes_mobile.RaLoginStatus
import uniffi.rustynes_mobile.RaToast
import uniffi.rustynes_mobile.equalizerBandFrequencies

/**
 * RustyNES Android — first-boot Compose shell (v1.8.0 "Android", beta.1).
 *
 * This shell drives the byte-identical core entirely through the UniFFI-generated
 * [NesController] control surface: it loads a ROM from the Storage Access
 * Framework picker, runs the emulation on a background coroutine, blits each RGBA
 * frame to a [Bitmap], and routes on-screen + hardware-gamepad input into the
 * single late-latched controller mask. The wgpu/shader render path and the AAudio
 * sink land in beta.2/beta.3 via the `rustynes-android` JNI seam; nothing here
 * touches the determinism contract — input converges on one mask per port,
 * exactly as the desktop and wasm hosts do.
 */
class MainActivity : AppCompatActivity() {

    /** Holds the live controller so hardware key events (dispatched to the
     *  Activity, not Compose) can reach the same instance the UI drives. */
    private val emulator = EmulatorHandle()

    /** Hardware game-controller manager (v1.8.7): device->port assignment, hot-plug,
     *  per-pad remapping, analog/HAT decode, and turbo/autofire. Created in onCreate
     *  (needs the application Context) and registered/unregistered in onResume/onPause. */
    private lateinit var gamepad: GamepadManager

    /** Play Games Services v2 (Workstreams D+E): sign-in + achievements + leaderboards.
     *  Created in onCreate; all calls no-op behind the default-off PGS_ENABLED flag.
     *  DISTINCT from RetroAchievements (rustynes-ra, v1.8.6). */
    lateinit var playGames: PlayGamesManager
        private set

    /** Play Games cloud-save Snapshots (Workstream D); rides on [playGames] sign-in. */
    lateinit var cloudSave: CloudSaveManager
        private set

    /** Play Integrity anti-tamper client (Workstream L); no-op behind the
     *  default-off PLAY_INTEGRITY_ENABLED flag + a real cloud project number. */
    private lateinit var integrity: IntegrityManager

    /** In-app update (flexible) + in-app review (Workstream L); no-op on sideload. */
    private lateinit var playUpdates: PlayUpdatesManager

    /** v1.8.8 "Atlas" (Workstream L): the in-app FLEXIBLE-update result launcher,
     *  registered in onCreate (must happen before the Activity is STARTED). */
    private lateinit var updateLauncher: androidx.activity.result.ActivityResultLauncher<androidx.activity.result.IntentSenderRequest>

    /** Set true once a flexible update finished downloading — the shell shows a
     *  "Restart to install" prompt (Compose state so it recomposes). */
    val updateReadyState = androidx.compose.runtime.mutableStateOf(false)

    /** Thermal-throttle listener (perf/battery); cancels fast-forward when hot. */
    private var thermalListener: android.os.PowerManager.OnThermalStatusChangedListener? = null

    /** v1.8.8 "Atlas" (Workstream K): held true to keep the system splash on screen
     *  until the Compose shell has produced its first frame (set from the shell). */
    @Volatile
    private var contentReady: Boolean = false

    /** v1.8.8 "Atlas" (Workstream H): whether we are currently in Picture-in-Picture.
     *  Compose reads it to hide the controls/HUD in the small PiP window; the loop
     *  keeps running so gameplay continues. A Compose [mutableStateOf] so a change
     *  recomposes the shell. */
    val inPipState = androidx.compose.runtime.mutableStateOf(false)

    /** v1.8.8 "Atlas" (Workstream H): the pending deep-link action from a Quick
     *  Settings tile / app shortcut / widget launch (resume / open / library), read
     *  by the Compose shell which then clears it. Seeded from the launch intent and
     *  refreshed on each onNewIntent (singleTop re-launch). */
    val deepLinkState = androidx.compose.runtime.mutableStateOf<String?>(null)

    /** v1.8.8 "Atlas" (Workstream H): the on-screen bounds of the gameplay image, set
     *  by the shell via [setGameplayBounds], used as the PiP `sourceRectHint` so the
     *  enter-PiP animation crops from the picture (not the whole window). */
    private var gameplayBounds: android.graphics.Rect? = null

    /** True while a ROM is loaded + running — gates auto-enter-PiP on leave-hint. */
    @Volatile
    var romRunningForPip: Boolean = false

    override fun onCreate(savedInstanceState: Bundle?) {
        // v2.0.4 "Harbor" (Android RC): install the debug-only StrictMode policies as
        // the very first thing, so main-thread I/O / leaked handles on the launch path
        // are caught too. Inert in release (guarded on BuildConfig.DEBUG), foss+play
        // shared — the host-side complement to the on-device crash-free/ANR gate.
        DebugStrictMode.install()
        // Install the Android-12+ system splash BEFORE super.onCreate(); keep it up
        // until the first Compose frame is ready (the bridge/ROM-DB load is brief).
        val splash = installSplashScreen()
        splash.setKeepOnScreenCondition { !contentReady }
        super.onCreate(savedInstanceState)
        // v1.8.8 "Atlas" (Workstream B): apply the persisted in-app UI language before
        // the first composition. AppCompat itself persists the last
        // setApplicationLocales() choice and restores it on relaunch, but we keep our
        // SharedPreferences as the single source of truth and re-assert it here so a
        // backup/restore or a prefs edit stays authoritative. System (empty tag) clears
        // any override and follows the device / per-app system language.
        applyPersistedLocale()
        gamepad = GamepadManager(applicationContext, emulator)
        registerThermalBackoff()
        // v1.8.8 "Atlas" (Workstreams D+E+L): Play services managers. All are cheap
        // no-op shells when their gates (PGS_ENABLED / PLAY_INTEGRITY_ENABLED) are
        // off — the default build constructs them but they do nothing.
        playGames = PlayGamesManager(applicationContext)
        cloudSave = CloudSaveManager(playGames)
        integrity = IntegrityManager(applicationContext)
        playUpdates = PlayUpdatesManager(applicationContext)
        // PGS v2 auto-sign-in (no-op when off). Initialize early; sign-in is silent.
        playGames.initialize()
        // The in-app FLEXIBLE-update launcher must be registered before STARTED.
        updateLauncher = registerForActivityResult(
            androidx.activity.result.contract.ActivityResultContracts.StartIntentSenderForResult(),
        ) { /* a cancelled/failed flexible update is non-fatal; the user can retry */ }
        playUpdates.onUpdateDownloaded = { updateReadyState.value = true }
        // Opt-in crash reporter (Workstream L): off by default; installs the handler
        // only when the user has opted in (read synchronously from prefs).
        CrashReporter.install(applicationContext, AppSettings(this).crashReportsEnabled)
        // v1.8.8 "Atlas" (Workstream H): a launch from a tile / shortcut / widget
        // carries the deep-link action; seed it for the shell to consume.
        deepLinkState.value = intent?.getStringExtra(DeepLink.EXTRA_ACTION)
        enableEdgeToEdge()
        hideSystemBars()
        setContent {
            val settings = remember { AppSettings(this@MainActivity) }
            // Load any persisted per-pad remap tables + the autofire toggle once.
            LaunchedEffect(Unit) { gamepad.loadRemaps(settings) }
            val dark = when (settings.themeMode) {
                ThemeMode.System -> isSystemInDarkTheme()
                ThemeMode.Light -> false
                ThemeMode.Dark -> true
            }
            // v1.8.8 "Atlas" (Workstream B): a real Material 3 theme with Material You
            // dynamic color. On Android 12+ (API 31), when the user leaves "Material You"
            // on (default), the chrome is themed from the wallpaper-derived palette
            // (dynamicLight/DarkColorScheme); otherwise — older device, or toggled off —
            // the RustyNES brand scheme is used. Either way the background is forced
            // black so the letterboxed NES picture sits on black (the gameplay area is
            // NEVER tinted), and only the chrome (bars, menus, controls, Settings) picks
            // up the dynamic/brand color.
            val colorScheme = rememberColorScheme(dark, settings.dynamicColor, settings.accessibilityTheme)
            MaterialTheme(colorScheme = colorScheme.copy(background = Color.Black)) {
                Surface(
                    modifier = Modifier.fillMaxSize(),
                    color = MaterialTheme.colorScheme.background,
                ) {
                    Box(modifier = Modifier.fillMaxSize()) {
                        EmulatorScreen(emulator, gamepad, settings)
                    }
                }
            }
            // The first composition has been laid out — let the splash dismiss.
            LaunchedEffect(Unit) { contentReady = true }
        }
    }

    override fun onResume() {
        super.onResume()
        // Start listening for controller hot-plug + enumerate connected pads.
        if (::gamepad.isInitialized) gamepad.register()
        // v1.8.8 "Atlas" (Workstream L): Play-services foreground work, all off the
        // cold-start path (first/each resume). Each no-ops on sideload / behind its flag.
        if (::playUpdates.isInitialized && !updateChecked) {
            // Flexible in-app update check (no-op on a non-Play install).
            playUpdates.checkForFlexibleUpdate(updateLauncher)
            updateChecked = true
        }
        if (::playUpdates.isInitialized) playUpdates.resumeStalledUpdate()
        // Warm the Play Integrity Standard token provider (no-op without the flag + a
        // real cloud project number). Advisory-only health signal; never blocks.
        if (::integrity.isInitialized) integrity.prepareToken()
        // Confirm PGS sign-in state (PGS v2 auto-signs-in; refresh the flag silently).
        // The PGS v2 client factories need an Activity — bind this one (held weakly).
        if (::playGames.isInitialized) {
            playGames.attachActivity(this)
            playGames.ensureSignedIn()
        }
    }

    /** Guards the one-time in-app update check (Workstream L). */
    private var updateChecked = false

    /** Whether [onStop] paused emulation, so [onStart] resumes only what it paused
     *  (a game the player paused stays paused). v2.7.4, audit AND-03. */
    private var pausedByStop = false

    // v2.7.4 (AND-03): pause emulation -- and with it the audio -- while the
    // Activity is not visible. Keyed on STOP, not PAUSE: entering picture-in-picture
    // calls onPause but not onStop, and PiP must keep playing.
    override fun onStop() {
        super.onStop()
        emulator.visible = false
        if (!emulator.paused) {
            emulator.paused = true
            pausedByStop = true
        }
        // v3.8.3: again, now that the game stands still. It ran on after onPause (and for
        // long in picture-in-picture, where the player may have paused it since), and its save
        // was written since: the state kept then is older.
        onPauseSaveState()
    }

    override fun onStart() {
        super.onStart()
        emulator.visible = true
        if (pausedByStop) {
            pausedByStop = false
            emulator.paused = false
        }
    }

    /** v3.2.0: hold `FLAG_KEEP_SCREEN_ON` while a game runs (set from the
     *  emulation loop on a change of its running state). */
    fun updateScreenWakeLock(running: Boolean) {
        runOnUiThread {
            if (running) {
                window.addFlags(android.view.WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            } else {
                window.clearFlags(android.view.WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            }
        }
    }

    override fun onPause() {
        super.onPause()
        // Stop listening for controller hot-plug while backgrounded.
        if (::gamepad.isInitialized) gamepad.unregister()
        onPauseSaveState()
    }

    // Cancel fast-forward when the device starts thermally throttling — the NES
    // itself is light, but uncapped fast-forward can heat a phone; emulation
    // speed (and thus determinism) is unaffected, only the host pacing.
    private fun registerThermalBackoff() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return
        val pm = getSystemService(POWER_SERVICE) as android.os.PowerManager
        val l = android.os.PowerManager.OnThermalStatusChangedListener { status ->
            if (status >= android.os.PowerManager.THERMAL_STATUS_SEVERE) emulator.turbo = false
        }
        pm.addThermalStatusListener(l)
        thermalListener = l
    }

    override fun onDestroy() {
        super.onDestroy()
        thermalListener?.let {
            (getSystemService(POWER_SERVICE) as android.os.PowerManager).removeThermalStatusListener(it)
        }
        // v1.8.8 "Atlas" (Workstream L): detach the in-app-update install listener.
        if (::playUpdates.isInitialized) playUpdates.release()
        // v1.8.8 "Atlas" (Workstreams D+E): clear the weakly-held Activity so PGS can't
        // touch a destroyed Activity.
        if (::playGames.isInitialized) playGames.attachActivity(null)
    }

    /** v1.8.8 "Atlas" (Workstream L): finish a downloaded flexible update (restarts the
     *  app). Called from the shell's "Restart to install" prompt. */
    fun completeFlexibleUpdate() {
        if (::playUpdates.isInitialized) playUpdates.completeFlexibleUpdate()
    }

    /** v1.8.8 "Atlas" (Workstream L): request the in-app review flow after a satisfying
     *  session (the API enforces its own quota; no CTA). No-op on sideload. */
    fun requestInAppReview() {
        if (::playUpdates.isInitialized) playUpdates.maybeRequestReview(this)
    }

    // v1.8.8 "Atlas" (Workstream H): a singleTop re-launch from a tile / shortcut /
    // widget delivers its deep-link here (the existing Activity instance is reused).
    // Update the backing intent + publish the action for the shell to consume.
    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        intent.getStringExtra(DeepLink.EXTRA_ACTION)?.let { deepLinkState.value = it }
    }

    // v1.8.8 "Atlas" (Workstream H): record the on-screen gameplay-image bounds so
    // enter-PiP can use them as the sourceRectHint (the PiP shrink animates from the
    // picture, not the whole window). Called by the shell on layout.
    fun setGameplayBounds(rect: android.graphics.Rect) {
        gameplayBounds = rect
    }

    /**
     * v1.8.8 "Atlas" (Workstream H): enter Picture-in-Picture with the NES 8:7
     * display aspect + the gameplay sourceRectHint, so the emulator keeps running in
     * a floating window when the user leaves the app. PiP is API 26+ (== minSdk).
     */
    fun enterPip() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        if (!packageManager.hasSystemFeature(
                android.content.pm.PackageManager.FEATURE_PICTURE_IN_PICTURE,
            )
        ) {
            return
        }
        val params = android.app.PictureInPictureParams.Builder()
            // NES picture is 8:7 PAR-corrected; PiP clamps extreme ratios but 8:7 is fine.
            .setAspectRatio(android.util.Rational(8, 7))
            .also { b -> gameplayBounds?.let { b.setSourceRectHint(it) } }
            .build()
        runCatching { enterPictureInPictureMode(params) }
    }

    // Auto-enter PiP when the user navigates Home (or to recents) while a ROM is
    // running — the gameplay continues in the floating window instead of pausing.
    override fun onUserLeaveHint() {
        super.onUserLeaveHint()
        if (romRunningForPip && !inPipState.value && !emulator.paused) {
            enterPip()
        }
    }

    // PiP enter/exit: publish the mode so the shell hides the controls + HUD in the
    // small window (and restores them on exit). The emulation loop is untouched — it
    // keeps producing frames, so gameplay continues in PiP.
    override fun onPictureInPictureModeChanged(
        isInPictureInPictureMode: Boolean,
        newConfig: android.content.res.Configuration,
    ) {
        super.onPictureInPictureModeChanged(isInPictureInPictureMode, newConfig)
        inPipState.value = isInPictureInPictureMode
    }

    // v1.8.8 "Atlas" (Workstream B): apply the persisted in-app UI language. An empty
    // tag (LanguageMode.System) clears any per-app override (follows the system /
    // per-app system language); a non-empty tag forces that language. This delegates
    // to LocaleManager on API 33+ and to AppCompat's own override on API 24..32.
    private fun applyPersistedLocale() {
        val tag = AppSettings(this).language.tag
        val locales = if (tag.isEmpty()) {
            LocaleListCompat.getEmptyLocaleList()
        } else {
            LocaleListCompat.forLanguageTags(tag)
        }
        AppCompatDelegate.setApplicationLocales(locales)
    }

    // Re-assert immersive mode whenever the window regains focus: the system
    // shows the bars on focus loss (dialogs, the SAF picker, fold/unfold), so
    // without this they'd stay visible and overlay the on-screen controls.
    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) hideSystemBars()
    }

    // Hide the status + navigation bars (and the large-screen taskbar) in sticky
    // immersive mode: they stay hidden during play and only reappear transiently
    // on an edge swipe, then auto-hide — so they never sit on top of the gameplay
    // buttons. Applied identically on the cover and inner displays.
    private fun hideSystemBars() {
        WindowCompat.setDecorFitsSystemWindows(window, false)
        WindowInsetsControllerCompat(window, window.decorView).apply {
            hide(WindowInsetsCompat.Type.systemBars())
            systemBarsBehavior =
                WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        }
    }

    // Save-on-background: write the `auto` save-state for the current ROM so the
    // next open of it resumes where the player left off. The bridge's internal
    // lock serialises this against the emulation thread, so the snapshot is
    // consistent; it is a quick in-memory encode, fine to do on the main thread.
    private fun onPauseSaveState() {
        // v2.7.4 (AND-09): the in-game battery save, synchronously -- the process
        // may be killed at any point once it is in the background. v3.8.3: and the state
        // of the same moment, unless a movie or a netplay session has the console.
        val kept = emulator.keepState(this)
        val ctrl = emulator.controller
        val sha = emulator.romSha
        // RetroAchievements progress sidecar (v1.8.6). A no-op when no RA session /
        // game is loaded (empty blob).
        val saves = emulator.session?.saves
        if (ctrl != null && sha != null && saves != null) {
            keepProgress(ctrl, saves::wrote) { RaProgressStore.save(this, sha, it) }
        }
        emulator.session?.takeIf { kept }?.let { session ->
            // v1.8.8 "Atlas" (Workstream D): mirror the auto-resume slot to the cloud as
            // its own Snapshot (one independently-updatable unit) so the next device
            // resumes where this one left off. No-op unless cloud saves are active
            // (PGS_ENABLED + signed-in + the toggle); local saves stay authoritative.
            if (::cloudSave.isInitialized) sendToCloud(session, AppSettings(this))
        }
    }

    /** v3.8.3: send the kept state of [session]'s game, if [CloudSync] has one to send. */
    private fun sendToCloud(session: GameSession, cfg: AppSettings) {
        if (!cloudSave.isActive(cfg)) return
        val push = session.cloud.startPush() ?: return
        cloudSave.pushSlot(
            session.sha, cfg, push,
            // A copy that is not this device's is asked about when the game is opened the next
            // time: nobody is looking now.
            onDone = {
                if (it == Sent.YES) playGames.unlock(PgsIds.ACH_FIRST_CLOUD_SYNC)
                if (session.cloud.sent(it)) sendToCloud(session, cfg)
            },
        )
    }

    // Hardware gamepad / keyboard: Android dispatches KeyEvents to the Activity.
    // Try the assigned-gamepad path first (device->port + per-pad remap); if the key
    // wasn't from an assigned pad, fall back to the fixed keyboard profile (P1).
    override fun onKeyDown(keyCode: Int, event: KeyEvent): Boolean =
        gamepad.onKey(event) || emulator.onKeyboard(keyCode, true) || super.onKeyDown(keyCode, event)

    override fun onKeyUp(keyCode: Int, event: KeyEvent): Boolean =
        gamepad.onKey(event) || emulator.onKeyboard(keyCode, false) || super.onKeyUp(keyCode, event)

    // Joystick motion: analog sticks, L/R triggers, and the d-pad-as-HAT axis arrive
    // here (NOT as KeyEvents). Without this override they were silently dropped, so
    // many pads' d-pads did nothing. Routed to the manager which decodes them per port.
    override fun onGenericMotionEvent(event: MotionEvent): Boolean =
        gamepad.onMotion(event) || super.onGenericMotionEvent(event)
}

// v1.8.8 "Atlas" (Workstream K): the RustyNES Material 3 brand color schemes. A
// deep indigo/violet primary (the launcher background family) with an amber/red
// secondary nods to the NES palette. v1.8.8 Workstream B folds in dynamic color
// (wallpaper-derived) on API 31+ via rememberColorScheme(), falling back to these.
private val BrandPrimary = Color(0xFF7C6FF0)
private val BrandSecondary = Color(0xFFFFB74D)
private val BrandTertiary = Color(0xFFE57373)

/** Light Material 3 scheme seeded with the RustyNES brand colors. */
private fun rustyNesLightColors() = lightColorScheme(
    primary = BrandPrimary,
    secondary = BrandSecondary,
    tertiary = BrandTertiary,
)

/** Dark Material 3 scheme seeded with the RustyNES brand colors. */
private fun rustyNesDarkColors() = darkColorScheme(
    primary = BrandPrimary,
    secondary = BrandSecondary,
    tertiary = BrandTertiary,
)

/**
 * v1.8.8 "Atlas" (Workstream B): resolve the active Material 3 [ColorScheme].
 *
 * Precedence (v1.8.8 WS I): an [accessibility] override (high-contrast / colorblind)
 * wins over everything — it is a stronger user need than the wallpaper palette. Else,
 * when [dynamicColor] is requested AND the device is Android 12+ (API 31), the scheme
 * is derived from the system wallpaper (Material You); otherwise the RustyNES brand
 * scheme is used. Light vs. dark is driven by [dark] (which already folds in the
 * user's Light/Dark/System theme choice + `isSystemInDarkTheme()`). The caller forces
 * the `background` to black so the gameplay letterbox is never tinted.
 */
@Composable
private fun rememberColorScheme(
    dark: Boolean,
    dynamicColor: Boolean,
    accessibility: AccessibilityTheme,
): ColorScheme {
    val context = androidx.compose.ui.platform.LocalContext.current
    // Accessibility theme overrides dynamic color + the brand scheme entirely.
    accessibilityColorScheme(accessibility, dark)?.let { return it }
    return when {
        dynamicColor && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S ->
            if (dark) dynamicDarkColorScheme(context) else dynamicLightColorScheme(context)
        dark -> rustyNesDarkColors()
        else -> rustyNesLightColors()
    }
}

/**
 * Thin holder around the optional [NesController] plus the hardware-key mapping.
 * Compose owns the per-frame [ImageBitmap]; this owns the controller lifetime so
 * the Activity's key handlers and the Compose UI share one instance.
 */
class EmulatorHandle {
    var controller: NesController? = null

    /** The loaded cartridge's battery save, or null without a battery (v2.7.4,
     *  audit AND-09). Written on change by the loop, and here on every exit path. */
    var battery: BatterySaver? = null

    /**
     * Write the battery save and the disk now if they changed, synchronously, and
     * (v3.8.3) keep the state of the same moment for the next time this game is opened
     * ([keepAutoState]). For every way a session ends -- ROM switch, close,
     * background --, where the write must land before the controller goes away, and so
     * that the state is never from before the save. A failure is logged and retried by
     * the next flush; the file keeps its previous contents. Returns whether a state was
     * kept.
     */
    fun keepState(context: Context): Boolean = session?.keep(context)?.state != null

    /** v3.8.3: what the player is told, whatever is on the screen. */
    internal val notices = Notices()

    /** v3.8.3: what the player knows the open game by. */
    @Volatile
    internal var title: String? = null

    /** The open game, for a notice about it; null with no game. */
    internal val noticeGame: NoticeGame?
        get() = romSha?.let { NoticeGame(it, title ?: "ROM") }

    /** v3.8.3: the open game's files and its cloud copy; null with no game. */
    @Volatile
    internal var session: GameSession? = null
        set(value) {
            if (value !== field) field?.cloud?.end()
            field = value
        }

    /** v3.8.3: held while one game takes another's place, or ends. */
    internal val gate = GameGate()

    /** v3.8.4: what the player is asked before a game that is not saved ends. */
    internal val leaving = Leaving()

    /**
     * The session is ending (close, teardown): write the disk one last time and
     * give up its key, so nothing writes that file until the next load claims
     * it (v3.2.0, review on #604). Call before clearing [controller].
     */
    fun releaseSaves(context: Context) {
        val ctrl = controller ?: return
        romSha?.let { sha ->
            val saves = session?.saves ?: return
            FdsSaves.close(context, ctrl, sha, saves)
            saves.ended()
        }
    }

    /** Lowercase hex SHA-256 of the loaded ROM — the save-state directory key. */
    var romSha: String? = null

    /** Raw bytes of the loaded ROM — kept so RetroAchievements can (re-)identify
     *  the game via `raLoadGame` if login completes after the ROM was opened. */
    var romBytes: ByteArray? = null

    /** Emulation paused (the loop idles, no frames advance). Read by the loop. */
    @Volatile
    var paused: Boolean = false

    /**
     * v3.6.0 (`T-ANDROID-API37`): the activity is started -- on screen, or in
     * picture-in-picture -- so the app may play audio ([audioMayPlay]). Set by
     * `onStart` / `onStop`; read by the loop, which plays nothing and asks for no
     * focus while it is false, whatever [paused] says.
     */
    @Volatile
    var visible: Boolean = true

    /** Fast-forward: drop the frame-pace delay + audio so the core runs ahead. */
    @Volatile
    var turbo: Boolean = false

    /** Mute the audio sink (the core still produces samples; they're discarded). */
    @Volatile
    var muted: Boolean = false

    /** Cancel opposite directions (neutral SOCD, see [socdNeutral]) on every port's
     *  combined mask -- v2.9.7 "Tandem" (plan item 8), mirrored from
     *  [AppSettings.cancelOpposites]. Default on, the behaviour before the setting. */
    @Volatile
    var cancelOpposites: Boolean = true

    /** On a Vs. DualSystem cabinet, present the SUB console's (right-hand) screen
     *  instead of the main one -- v2.9.7 "Tandem" (plan item 7). The phone shows one
     *  cabinet screen at a time; the control bar's Screen button flips it. Ignored
     *  for anything but a cabinet (the bridge's `subFramebuffer` is then empty). */
    @Volatile
    var showSubScreen: Boolean = false

    // Each NES port's mask is the OR of two sources that must not clobber each
    // other: P1 also gets the on-screen virtual controller (multi-touch), and every
    // port gets its assigned hardware gamepad (via GamepadManager). applyPort()
    // combines them into that port's single late-latched bridge mask.
    @Volatile
    private var touchMask: Int = 0

    /** Per-port hardware-gamepad masks (port 0..3), set by [GamepadManager]. Index 0
     *  is OR'd with [touchMask] for P1. */
    private val gamepadMasks = IntArray(4)

    /** Hardware-keyboard mask — a default profile that always feeds P1 (so a USB/BT
     *  keyboard works even with no game pad assigned to port 0). */
    @Volatile
    private var keyboardMask: Int = 0

    /** Drop a coin into the acceptor of the screen on show: 2 on a cabinet's
     *  right-hand (sub) screen, else 0. The bridge holds it three frames.
     *  v3.5.0: returns the bridge's refusal (during netplay or movie playback,
     *  where a coin on this device alone would desync the session), or null. */
    fun insertCoin(): String? {
        val c = controller ?: return null
        return try {
            c.insertCoin(if (showSubScreen && c.isDualSystem()) SUB_CONSOLE_COIN else MAIN_CONSOLE_COIN)
            null
        } catch (e: MobileException) {
            e.message
        }
    }

    private companion object {
        /** A cabinet's main (left) console owns coin acceptors 0/1, the sub
         *  (right) console 2/3; a single Vs. console has 0 and 1 (the bridge's
         *  `insert_coin`). The coin button uses the first of each pair. */
        const val MAIN_CONSOLE_COIN: UInt = 0u
        const val SUB_CONSOLE_COIN: UInt = 2u
    }

    /** Set the on-screen virtual-controller mask (the full set of pressed buttons). */
    fun setTouchMask(mask: Int) {
        // Touch + key updates can race (different threads); synchronize the
        // read-modify-combine so neither source clobbers the other's mask.
        synchronized(this) {
            touchMask = mask
            applyPort(0)
        }
    }

    /** Set a port's hardware-gamepad mask (the full pressed set), from the manager. */
    fun setGamepadMask(port: Int, mask: Int) {
        if (port !in 0..3) return
        synchronized(this) {
            gamepadMasks[port] = mask
            applyPort(port)
        }
    }

    /**
     * Hardware-keyboard fallback: a fixed default profile feeding P1, used when a
     * KeyEvent wasn't consumed by an assigned gamepad. Returns true if the key was a
     * mapped NES button.
     */
    fun onKeyboard(keyCode: Int, pressed: Boolean): Boolean {
        val bit = keyboardKeyToBit(keyCode) ?: return false
        synchronized(this) {
            keyboardMask = if (pressed) keyboardMask or bit else keyboardMask and bit.inv()
            applyPort(0)
        }
        return true
    }

    private fun applyPort(port: Int) {
        // AUD-09: opposing directions are cancelled on the COMBINED mask, as the
        // desktop does per player. The touch pad cleans its own union, but a touch
        // direction plus the opposite on a pad or keyboard would otherwise still
        // reach the core. (CodeRabbit on #563.)
        val mask = socdNeutral(
            if (port == 0) {
                touchMask or gamepadMasks[0] or keyboardMask
            } else {
                gamepadMasks[port]
            },
            cancelOpposites,
        )
        controller?.setButtons(port.toUInt(), mask.toUByte())
    }

    /** Re-push every port's mask — used after a fresh ROM load so the new controller
     *  immediately reflects any held inputs (and so port 0 isn't left stale). */
    fun reapplyAllPorts() {
        synchronized(this) { for (p in 0..3) applyPort(p) }
    }

    /** The current combined P1 mask (touch | gamepad[0] | keyboard) — the
     *  `local_mask` netplay feeds to `npAdvanceFrame` (where the bridge owns the
     *  latch, so `setButtons` is not the input path). Synchronized against the
     *  touch/key updaters. */
    fun p1Mask(): Int = synchronized(this) {
        socdNeutral(touchMask or gamepadMasks[0] or keyboardMask, cancelOpposites)
    }

    private fun keyboardKeyToBit(keyCode: Int): Int? = when (keyCode) {
        KeyEvent.KEYCODE_ENTER -> NesBit.START
        KeyEvent.KEYCODE_SPACE -> NesBit.SELECT
        KeyEvent.KEYCODE_Z -> NesBit.A
        KeyEvent.KEYCODE_X -> NesBit.B
        KeyEvent.KEYCODE_DPAD_UP -> NesBit.UP
        KeyEvent.KEYCODE_DPAD_DOWN -> NesBit.DOWN
        KeyEvent.KEYCODE_DPAD_LEFT -> NesBit.LEFT
        KeyEvent.KEYCODE_DPAD_RIGHT -> NesBit.RIGHT
        else -> null
    }
}

/** What the control bar shows for the loaded image (v2.9.7 "Tandem"): its FDS disk
 *  sides and inserted side (0-based, null = ejected), its NSF songs and current song
 *  (0-based), and whether it is a Vs. System machine or a two-console cabinet. */
private data class MediaControls(
    val diskSides: Int,
    val diskSide: Int?,
    val songs: Int,
    val song: Int,
    val dual: Boolean,
    val vs: Boolean,
)

/** NES controller button bits — matches `rustynes_core::Buttons`. */
object NesBit {
    const val A = 0x01
    const val B = 0x02
    const val SELECT = 0x04
    const val START = 0x08
    const val UP = 0x10
    const val DOWN = 0x20
    const val LEFT = 0x40
    const val RIGHT = 0x80
}

/** Everything [prepareRom] built off the main thread, for [publishRom] to swap in. */
private class PreparedRom(
    val ctrl: NesController,
    val sha: String,
    val bytes: ByteArray,
    val name: String?,
    val filter: Int?,
    val battery: BatterySaver?,
    val saves: SaveSession,
    /** What of the game's saves could not be used, each a failure of its own. */
    val notices: List<String>,
    /** v3.7.0 (`T-RA-HARDCORE-RESUME`) — what happened to the on-background state. */
    val resume: AutoResume = AutoResume.NONE,
)

/** What [GameSession.keep] kept: the state, if there was one to keep, and whether the save,
 *  the disk and the state are all in their files. */
internal class Kept(
    val state: ByteArray?,
    val complete: Boolean,
    val failed: Boolean,
    /** v3.8.4: the memory that the Datach's games share is not in its file. */
    val sharedFailed: Boolean = false,
    /** v3.8.4: what the player loses if the game ends now, and why; asked for by [GameSession.keepAll]. */
    val unsaved: String? = null,
)

/**
 * v3.8.3: one opening of a game: the controller with the files that are its own. What comes
 * back late, a last write or an answer from the cloud, has the session it belongs to with it
 * and cannot reach another game's files, nor those of the same game opened again.
 */
internal class GameSession(context: Context, private val ctrl: NesController, val sha: String, private val battery: BatterySaver?, val saves: SaveSession, private val keepsSlot: Boolean = false) {
    private val turn = AutoSlot.turns.next()
    val cloud = CloudSync(ctrl, Files(context.applicationContext))

    /**
     * Write save, disk and state of one moment ([keepAutoState]). One call at a time: of two,
     * the one with the older moment could write last.
     */
    @Synchronized
    fun keep(context: Context): Kept {
        var state: ByteArray? = null
        var failed = false
        keepAutoState(
            ctrl,
            battery,
            wrote = { thing, failure ->
                if (failure != null) failed = true
                // A state that a later session has the slot for was not kept.
                val superseded = thing == SavedThing.STATE && failure == null && state == null
                if (!superseded) saves.wrote(thing, failure)
            },
            flushDisk = { FdsSaves.flushIfDirty(context, ctrl, sha, saves) },
        ) { if (!keepsSlot && AutoSlot.keep(context, sha, turn, it.state)) state = it.state }
        val sharedFailed = battery?.sharedFailed == true
        return Kept(
            state,
            // A session that does not save, because the file could not be read, has not
            // brought the save to its file either (v3.8.4).
            complete = !failed && state != null && battery?.isOnFile != false && FdsSaves.isStored(ctrl, sha),
            // Not where nothing may be written: that session was told so.
            failed = failed || sharedFailed || FdsSaves.needsFlush(ctrl, sha),
            sharedFailed = sharedFailed,
        )
    }

    /** [keep], and the achievements' [progress], before the player ends the game (v3.8.4). */
    @Synchronized
    fun keepAll(context: Context, progress: () -> Unit): Kept {
        var kept: Kept? = null
        val unsaved = saves.unsaved {
            kept = keep(context)
            progress()
        }
        return checkNotNull(kept).run { Kept(state, complete, failed, sharedFailed, unsaved) }
    }

    private inner class Files(private val context: Context) : CloudFiles {
        override val ours get() = CloudBook.ours(context, sha)

        override fun addOurs(hash: String) = CloudBook.add(context, sha, hash)

        override fun slot() =
            SaveStateStore.load(context, sha, SaveStateStore.AUTO_SLOT)?.takeIf { it.isNotEmpty() }

        override fun store() = keep(context).complete
    }
}


/**
 * v3.2.0 -- an FDS disk's saved image: `filesDir/fds-saves/<identity>.fds.sav`,
 * the desktop's layout (`EmuCore::bind_fds_save`). FDS games save to the disk
 * itself, so the whole image is the save.
 *
 * The file is keyed by the PRISTINE disk's identity and booted through
 * [NesController.bootSavedDisk], which keeps that identity. Loading the saved
 * file as the ROM instead (the first v3.2.0 draft) changed the game's identity
 * at its first disk write and orphaned its states, RA progress and overrides.
 */
internal object FdsSaves {
    /** The bridge's own ROM size limit; a larger file is not a disk image. */
    private const val MAX_BYTES = 16L * 1024 * 1024

    private fun file(context: Context, sha: String) =
        java.io.File(java.io.File(context.filesDir, "fds-saves"), "$sha.fds.sav")

    /** Boot the saved copy if there is one; on any failure keep the pristine disk and say so.
     *  Returns that notice, and whether the disk in the drive is a saved one. */
    fun bootIfSaved(context: Context, ctrl: NesController, sha: String): Pair<String?, Boolean> {
        val restored = restoreSavedDisk(file(context, sha), MAX_BYTES) { ctrl.bootSavedDisk(it) }
        if (restored.mayWrite) keepOut.remove(sha) else keepOut.add(sha)
        restored.notice?.let { android.util.Log.w("RustyNES", it, restored.why) }
        return restored.notice to (restored.notice == null && file(context, sha).exists())
    }

    /**
     * v3.8.2: disks whose save is there and could not be read, or is damaged and could
     * not be copied. Nothing writes those files until a load says otherwise.
     */
    private val keepOut: MutableSet<String> = java.util.concurrent.ConcurrentHashMap.newKeySet()

    /**
     * Disks whose last write failed: flushed again even though now clean. A
     * concurrent set because the game loop reads it ([needsFlush]) without the
     * lock a disk write holds.
     */
    private val retry: MutableSet<String> = java.util.concurrent.ConcurrentHashMap.newKeySet()

    /** Which controller may write each key: see [SaveOwners] (review on #604). */
    private val owners = SaveOwners<NesController>()

    /**
     * Whether the periodic flush should call [flushIfDirty]: the disk changed,
     * or its last write failed. Checking the dirty flag alone left a failed
     * write unretried until the next lifecycle flush, because [flushIfDirty]
     * clears the flag before writing (CodeRabbit on #604).
     */
    fun needsFlush(ctrl: NesController, sha: String): Boolean =
        sha !in keepOut && (ctrl.diskIsDirty() || sha in retry)

    /** Whether everything the game wrote to its disk is in the file (v3.8.3). */
    fun isStored(ctrl: NesController, sha: String): Boolean = !ctrl.diskIsDirty() && sha !in retry

    /**
     * A ROM switch, or the first load: the incoming controller owns its key
     * from here, and the outgoing one keeps a retiring right to its own until
     * the new owner first writes it (see [SaveOwners]). No I/O, so call it on
     * the main thread where the running controller is swapped; then run the
     * outgoing disk's final write with [finalFlush].
     */
    fun transfer(outSha: String?, outCtrl: NesController?, inSha: String?, inCtrl: NesController?) =
        owners.transfer(outSha, outCtrl, inSha, inCtrl)

    /**
     * The outgoing controller's last write after [transfer], then its retiring
     * right is dropped. A no-op once the incoming owner has written the same
     * key: the disk on file is then newer than this one.
     */
    fun finalFlush(context: Context, ctrl: NesController, sha: String, saves: SaveSession) {
        owners.write(sha, ctrl) {
            tellRefusal(ctrl, saves, closing = true)
            writeIfDirty(context, ctrl, sha, saves)
        }
        owners.finish(sha, ctrl)
    }

    /** Closing a ROM: one last write, then nothing writes [sha] until the next load. */
    fun close(context: Context, ctrl: NesController, sha: String, saves: SaveSession) =
        owners.close(sha, ctrl) {
            tellRefusal(ctrl, saves, closing = true)
            writeIfDirty(context, ctrl, sha, saves)
        }

    /**
     * v3.8.2 (`T-FDS-REFUSAL-REPORT`): log a disk write of the game's that is
     * not in the saved image, as the desktop and libretro builds do. The bridge
     * tells each one once. [closing] when the game goes with this call: a write
     * it leaves half done is then lost too.
     */
    fun tellRefusal(ctrl: NesController, saves: SaveSession, closing: Boolean) {
        ctrl.diskSaveRefusal(closing)?.let {
            android.util.Log.w("RustyNES", "the last FDS disk write was not saved: $it")
            saves.diskRefused(it)
        }
    }

    /**
     * Write the disk if the game changed it and [ctrl] may write [sha]. A
     * refused call changes nothing (the dirty flag stays set).
     */
    fun flushIfDirty(context: Context, ctrl: NesController, sha: String, saves: SaveSession) {
        owners.write(sha, ctrl) { writeIfDirty(context, ctrl, sha, saves) }
    }

    /**
     * The write itself, atomically ([android.util.AtomicFile]: a crash
     * mid-write keeps the previous file). Called only under [owners]' lock.
     *
     * The dirty flag is cleared BEFORE the image is copied. `diskIsDirty`,
     * `diskImageBytes` and `clearDiskDirty` are three separately locked bridge
     * calls, and the game loop keeps running between them (into `onStop`, and
     * in picture-in-picture), so clearing after the write discarded any disk
     * write that landed between the copy and the clear (Cursor on #605). A write
     * after the clear sets the flag again and is caught by the next flush; a
     * failed file write is remembered in [retry] and flushed again.
     */
    private fun writeIfDirty(context: Context, ctrl: NesController, sha: String, saves: SaveSession) {
        if (sha in keepOut || (!ctrl.diskIsDirty() && sha !in retry)) return
        ctrl.clearDiskDirty()
        val bytes = ctrl.diskImageBytes()
        runCatching {
            val f = file(context, sha)
            f.parentFile?.mkdirs()
            val atomic = android.util.AtomicFile(f)
            val out = atomic.startWrite()
            try {
                out.write(bytes)
                atomic.finishWrite(out)
            } catch (e: Throwable) {
                atomic.failWrite(out)
                throw e
            }
            retry.remove(sha)
        }.onFailure { retry.add(sha) }.also { saves.wrote(SavedThing.DISK, it.exceptionOrNull()) }
    }
}

/** v3.8.3: the automatic slot, which each session of a game writes in its [Turns] turn. */
private object AutoSlot {
    val turns = Turns()

    /** Write [state] to the slot of [sha], unless a later session of it has; whether it did. */
    fun keep(context: Context, sha: String, turn: Long, state: ByteArray): Boolean =
        turns.write(sha, turn) {
            SaveStateStore.save(context, sha, SaveStateStore.AUTO_SLOT, state)
        }
}

/** The board whose games share the memory of their adapter. */
private const val DATACH_MAPPER = 157

/** A RetroAchievements login from an earlier run, for [prepareRom]. */
private class SavedLogin(val username: String, val token: String)

/**
 * The I/O half of loading a ROM (v2.7.4, frontend audit AND-04): build the
 * controller, key it by SHA-256, load its battery save and the auto-resume
 * save-state, take a persistable read grant for a SAF [uri], and record it in the
 * recents list and the library. All of it runs on `Dispatchers.IO` -- before
 * v2.7.4 this and the stream read ran on the main thread, where a slow SAF
 * provider (a cloud-backed document) could block it into an ANR. Nothing here
 * touches the running emulator; [publishRom] does, on the main thread. May throw
 * if the bytes are not a valid ROM, or [mayOpen], which is asked with the game's identity
 * first, says no (callers wrap in `runCatching`).
 */
private fun prepareRom(
    context: Context,
    notices: Notices,
    bytes: ByteArray,
    uri: Uri?,
    name: String?,
    login: SavedLogin? = null,
    raHardcore: Boolean = false,
    mayOpen: (sha: String, isDatach: Boolean) -> Unit = { _, _ -> },
): PreparedRom {
    // v2.9.7 "Tandem": the stored FDS BIOS (if the user chose one) rides along, so an
    // .fds disk boots; a cartridge or NSF ignores it. Without it a disk throws
    // MobileException.MissingFdsBios, which openRom turns into the BIOS prompt.
    val ctrl = NesController.newWithFdsBios(bytes, FdsBios.load(context), 48_000u)
    // v2.9.9 (re-audit NF-21): key every per-game store by the core's ROM identity
    // (the bytes after the iNES header, of the unpacked image), not the file as read.
    // Before any store is touched, move whatever the pre-v2.9.9 whole-file key held
    // (once; never over an existing store; see RomKeyMigration).
    val sha = ctrl.romIdentity()
    // Before anything is touched that the running game may still use: its disk's save, a login.
    mayOpen(sha, runCatching { ctrl.info().mapperId.toInt() == DATACH_MAPPER }.getOrDefault(false))
    RomKeyMigration.migrate(context.filesDir, sha256Hex(bytes), sha)
    // v3.2.0: an FDS disk boots the copy it saved last session, under the pristine
    // disk's identity (so `sha` above keys everything, the save file included).
    // Before the battery and the auto-resume state below, which are newer.
    val (diskNotice, diskOnFile) = FdsSaves.bootIfSaved(context, ctrl, sha)
    // v3.8.2: the player's four screens for this game, before its first frame and
    // before a state is loaded. The bridge ignores it on a board that takes none.
    if (GameConfig.fourScreens(context, sha)) runCatching { ctrl.setFourScreens(true) }
    // Load the cartridge's `.sav` before its first frame, and before the auto-resume
    // state below, which restores cartridge RAM too.
    val saves = SaveSession(context, NoticeGame(sha, name ?: "ROM"), notices)
    val attached = attachBattery(context, ctrl, sha, saves)
    // Auto-resume the on-background save-state for this ROM if one is present.
    // v3.7.0 (`T-RA-HARDCORE-RESUME`, maintainer 2026-11-08: keep the refusal):
    // RetroAchievements hardcore forbids loading a state. The RA session is created
    // after this controller is prepared, so the bridge alone would let the load
    // through and then power-cycle when hardcore takes effect; the game restarted
    // with nothing saying why. Decide first, and put the reason on the status line.
    // The state itself is kept: it resumes once hardcore is off.
    val slot = SaveStateStore.load(context, sha, SaveStateStore.AUTO_SLOT)
    // v3.8.3: nor does one that holds another save than the file replace it. A save that
    // is not on file, or that this session does not write, has nothing to lose.
    var resume = AutoResume.decide(slot != null, login != null, raHardcore)
    if (resume == AutoResume.LOAD && slot != null) {
        resume = resumeAutoState(ctrl, slot, attached.onFile || diskOnFile)
    }
    // v3.8.3: a Datach game finds what the adapter holds now. The running game stands still
    // and has stored its own ([GameGate]); and it goes over a resumed state, which knows only
    // its own time.
    val sharedNotice = attached.saver?.openShared(ctrl::openMainUnit)
    if (uri != null) {
        runCatching {
            context.contentResolver.takePersistableUriPermission(
                uri,
                Intent.FLAG_GRANT_READ_URI_PERMISSION,
            )
        }
        RomLibrary.remember(context, uri.toString(), name ?: uri.lastPathSegment ?: "ROM")
    }
    // v1.8.8 "Atlas" (Workstream C): record / refresh this game in the box-art
    // library, keyed by the real ROM SHA-256. The mapper/region come cheaply from
    // the just-built controller's RomInfo; lastPlayed is stamped now. The user-owned
    // fields (favorite / box art / folder) are preserved by GameLibrary.upsert.
    val display = name ?: uri?.lastPathSegment ?: "ROM"
    val info = runCatching { ctrl.info() }.getOrNull()
    GameLibrary.upsert(
        context,
        GameEntry(
            sha = sha,
            name = display,
            uri = uri?.toString() ?: "",
            mapper = info?.mapperId?.toInt() ?: -1,
            region = info?.region?.name ?: "",
            lastPlayed = System.currentTimeMillis(),
        ),
    )
    // v3.7.0 — the player's Game Genie picks for this game come back with it.
    // Before the login below: once hardcore is in force the bridge refuses a code, and
    // one that is in place it takes off and keeps for when hardcore ends.
    for (code in CheatStore.picks(context, sha)) runCatching { ctrl.cheatAddGenie(code) }
    login?.let { saved ->
        startSavedLogin(ctrl, saved.username, saved.token, raHardcore) {
            android.util.Log.w("RustyNES", "the saved login was not tried", it)
        }
    }
    val filter = GameConfig.filter(context, sha)
    return PreparedRom(ctrl, sha, bytes, name, filter, attached.saver, saves, listOfNotNull(attached.notice, sharedNotice, diskNotice), resume)
}

/** Write what the achievements have counted in the running game, while they are on. */
private fun raKeepProgress(context: Context, emulator: EmulatorHandle, settings: AppSettings, evenIfOff: Boolean = false) {
    val ctrl = emulator.controller ?: return
    val sha = emulator.romSha ?: return
    val saves = emulator.session?.saves ?: return
    if (!settings.raEnabled && !evenIfOff) return
    keepProgress(ctrl, saves::wrote) { RaProgressStore.save(context, sha, it) }
}

/**
 * The main-thread half: swap the prepared ROM into [emulator] and apply its
 * per-game settings. Returns the status line. Called while [EmulatorHandle.gate] is
 * held, since before the outgoing game was written and the incoming one's files read, so
 * the outgoing cartridge's final write, which runs on `Dispatchers.IO` AFTER the swap,
 * has something to do only when that earlier write failed.
 */
private fun publishRom(
    context: Context,
    scope: kotlinx.coroutines.CoroutineScope,
    emulator: EmulatorHandle,
    prepared: PreparedRom,
    settings: AppSettings,
): String {
    val outgoingCtrl = emulator.controller
    val outgoing = emulator.session
    val outgoingSha = emulator.romSha
    val outgoingSaves = outgoing?.saves
    // The FDS save keys change hands HERE, on the main thread, before the
    // running controller is swapped, and with no I/O (review on #604): a claim
    // made later on an I/O thread left a window in which a close or a pause
    // was refused, and two quick switches could finish out of order.
    FdsSaves.transfer(outgoingSha, outgoingCtrl, prepared.sha, prepared.ctrl)
    // Its last writes come now, and nothing tries them again.
    outgoingSaves?.ending()
    // What the achievements of that game had counted, which until v3.8.3 only closing it
    // kept. Here and not below, for the game may be the same one: its new session reads the
    // file as soon as it has logged in, and writes it later.
    if (outgoingCtrl != null && outgoingSha != null && outgoingSaves != null) {
        keepProgress(outgoingCtrl, outgoingSaves::wrote) { RaProgressStore.save(context, outgoingSha, it) }
    }
    emulator.controller = prepared.ctrl
    emulator.romSha = prepared.sha
    emulator.title = prepared.name
    emulator.romBytes = prepared.bytes
    emulator.battery = prepared.battery
    emulator.session = GameSession(
        context, prepared.ctrl, prepared.sha, prepared.battery, prepared.saves, prepared.resume.keepsSlot,
    )
    if (outgoingCtrl != null) {
        scope.launch(Dispatchers.IO) {
            // v3.8.3: with the state of the same moment. Neither replaces what a later
            // session of the same game has written ([Turns]).
            outgoing?.keep(context)
            // The outgoing disk's last write, through its retiring right: a
            // no-op if the incoming controller has already written the same
            // key (the same disk, reopened), whose image is then the newer one.
            if (outgoingSha != null && outgoingSaves != null) {
                FdsSaves.finalFlush(context, outgoingCtrl, outgoingSha, outgoingSaves)
                outgoingSaves.ended()
            }
        }
    }
    // Apply this game's remembered video filter (per-game DB), if any.
    prepared.filter?.let { f ->
        settings.filter = VideoFilter.entries.getOrElse(f) { VideoFilter.None }
    }
    // v3.7.0 — the player's EQ and correction setting reach the new controller.
    applyAudioVideoPrefs(prepared.ctrl, settings)
    for (text in prepared.notices + listOfNotNull(prepared.resume.notice?.let(context::getString))) {
        emulator.notices.say(Notice(NoticeKind.FAILED, text, emulator.noticeGame))
    }
    return "Running" + (prepared.name?.let { " · $it" } ?: "")
}

/** A question between two copies of [session]'s automatic state. */
private data class CloudQuestion(val session: GameSession, val conflict: SaveConflict)

/**
 * Put the cloud's [copy], which the player has chosen, into [session]'s game and its files, as
 * one step of that game: while no frame runs, and not once another opening has begun, whose
 * files may be the same. Null when that is so; the question then comes again.
 */
private suspend fun takeCloudCopy(
    emulator: EmulatorHandle,
    session: GameSession,
    copy: ByteArray,
): AutoResume? = withContext(Dispatchers.IO) {
    var answer: AutoResume? = null
    emulator.gate.step {
        if (emulator.session === session) answer = session.cloud.take(copy)
    }
    answer
}

/**
 * v3.7.0 — push the player's 20-band EQ gains, per-game picture-correction setting
 * and (v3.8.2) chip revisions into [ctrl]. All are bridge-side settings the bridge keeps across its own
 * `loadRom`, but every ROM opened here builds a new controller, so each one is told.
 */
internal fun applyAudioVideoPrefs(ctrl: NesController, settings: AppSettings) {
    runCatching { ctrl.setEqualizerGains(settings.eqGains.toList()) }
    runCatching { ctrl.setGameCorrectionsEnabled(settings.gameCorrections) }
    applyChipRevisions(ctrl, settings)
}

/** v3.8.2 (`T-MOBILE-CHIP-REVISIONS`) — the two chip revisions, likewise. */
internal fun applyChipRevisions(ctrl: NesController, settings: AppSettings) {
    runCatching { ctrl.setDmcUnexpectedReload(settings.late2a03) }
    runCatching { ctrl.setMmc5a(settings.mmc5a) }
}

/** A cartridge's `.sav`: its [saver] (null without a battery), a [notice] when the file
 *  could not be used, and whether the RAM now holds what is [onFile]. */
private class AttachedBattery(val saver: BatterySaver?, val notice: String?, val onFile: Boolean)

/**
 * Bind [ctrl]'s battery RAM to its `.sav` and load it (v2.7.4, AND-09). When an
 * existing save could not be used, that session is not persisted, so the
 * file is never overwritten.
 */
private fun attachBattery(
    context: Context,
    ctrl: NesController,
    sha: String,
    saves: SaveSession,
): AttachedBattery {
    if (!ctrl.hasBattery()) return AttachedBattery(null, null, onFile = false)
    val file = BatteryStore.file(context, sha)
    val saver = BatterySaver(file) { ctrl.storeMainUnit().also(saves::sharedWrote) }
    // v3.4.0: the bridge names the sizes the cartridge takes (a board whose
    // save grew still loads its earlier file).
    var onFile = false
    // v3.8.3: a save that an earlier version made longer is copied first.
    ctrl.keepLongerSave(file.path)
    val notice = when (
        val saved = saver.read(ctrl.batteryRam().size) { ctrl.acceptsBatteryRamLen(it.toULong()) }
    ) {
        is SavedBattery.Found ->
            runCatching { ctrl.loadBatteryRam(saved.bytes) }.exceptionOrNull()?.let {
                saver.disable()
                "Battery save not loaded: ${it.message}"
            }.also { onFile = it == null }
        is SavedBattery.Unusable -> saved.reason
        SavedBattery.None -> null
    }
    saver.baseline(ctrl.batteryRam())
    return AttachedBattery(saver, notice, onFile)
}

/** Resolve a SAF document's human-readable display name for the recents list. */
private fun displayName(context: Context, uri: Uri): String {
    context.contentResolver.query(
        uri,
        arrayOf(OpenableColumns.DISPLAY_NAME),
        null,
        null,
        null,
    )?.use { c ->
        if (c.moveToFirst()) {
            val i = c.getColumnIndex(OpenableColumns.DISPLAY_NAME)
            if (i >= 0) return c.getString(i)
        }
    }
    return uri.lastPathSegment ?: "ROM"
}

/**
 * Resolve a host-facing bridge [HostWarning] code to a device-locale string (v2.0.4,
 * the Android half of the host-localizable-warnings carryover). The Rust bridge returns
 * a stable code rather than baked-in English, so Android maps it through its own string
 * resources — keeping the frontends in parity while honoring the device locale. The
 * `when` is exhaustive, so a new bridge warning is a compile error here until localized.
 */
private fun hostWarningText(context: Context, warning: HostWarning): String = when (warning) {
    HostWarning.PRE_TIMEBASE_MOVIE ->
        context.getString(R.string.host_warning_pre_timebase_movie)
    // v2.7.4 (audit MOB-07): the bridge contained a panic and carried on.
    HostWarning.RECOVERED_FROM_INTERNAL_ERROR ->
        context.getString(R.string.host_warning_recovered_from_internal_error)
}

private const val NES_WIDTH = 256
private const val NES_HEIGHT = 240

// NTSC frame period in nanoseconds, until a game says its own
// (`NesController.framePeriodNanos`): the wall-clock pacing floor for ROMs that
// emit little/no audio; sound-producing ROMs are paced by the audio clock,
// AudioPacer.
private const val FRAME_NANOS = 16_639_267L

/**
 * Low-latency mono audio sink fed by the core's [NesController.drainAudio].
 *
 * The core emits deterministic `f32` samples at the host rate; this is a pure
 * sink (the determinism contract is timing-only and lives outside the emitted
 * stream). The audio clock, not the wall clock, drives frame cadence whenever
 * sound is present, while a small buffer absorbs scheduling jitter.
 *
 * v3.6.0 (`T-ANDROID-AUDIO-NONBLOCKING`): the write is non-blocking and the
 * pacing is explicit. [writeBytes] hands the track what it takes now and keeps
 * the rest ([AudioQueue]); [paceDelayNanos] tells the loop how long to sleep so
 * the track holds [AudioPacer.targetFrames] (about two NES frames). Until v3.6.0
 * a `WRITE_BLOCKING` write did both, on a shared `Dispatchers.Default` worker and
 * uncancellably; see `AudioPacing.kt` for why the change waited for its own
 * pacing (`c04da0ca`).
 */
private class AudioPlayer(sampleRate: Int, private val audioManager: AudioManager?) {
    private val track: AudioTrack

    private val attributes: AudioAttributes = AudioAttributes.Builder()
        .setUsage(AudioAttributes.USAGE_GAME)
        .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
        .build()

    /**
     * v2.7.4 (frontend audit AND-03) — audio focus. The player never asked for
     * focus, so it played over a phone call, a navigation prompt or another media
     * app. While focus is lost (transiently or not) samples are dropped instead of
     * written -- the loop then paces on its wall-clock floor -- and a duck lowers
     * the volume. Emulation itself is not paused for focus: that is tied to the
     * Activity being stopped, so a notification sound does not freeze a game.
     */
    @Volatile
    private var focusMuted = false

    /** Set after [focusMuted] when focus is lost: what [queue] holds is from
     *  before the interruption. The next [writeBytes] drops it, on the emulation
     *  thread that owns the queue. A flag of its own, because focus can come back
     *  before that (the loop was paused meanwhile). */
    @Volatile
    private var queueStale = false
    private var focusRequest: AudioFocusRequest? = null
    private var playing = true

    /** v3.6.0: the bytes the track has not taken yet, and the explicit pacing. */
    private val queue: AudioQueue
    private val pacer: AudioPacer

    /** Frames the track has accepted since it was created (for [AudioPacer.queuedFrames]). */
    private var writtenFrames = 0L

    /** Whether the current frame wrote audio, so its pacing follows the audio clock. */
    private var wroteThisFrame = false

    private val focusListener = AudioManager.OnAudioFocusChangeListener { change ->
        when (change) {
            AudioManager.AUDIOFOCUS_GAIN -> {
                focusMuted = false
                track.setVolume(1f)
            }
            AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK -> track.setVolume(DUCK_VOLUME)
            AudioManager.AUDIOFOCUS_LOSS, AudioManager.AUDIOFOCUS_LOSS_TRANSIENT -> {
                focusMuted = true
                queueStale = true
            }
        }
    }

    init {
        val minBuf = AudioTrack.getMinBufferSize(
            sampleRate,
            AudioFormat.CHANNEL_OUT_MONO,
            AudioFormat.ENCODING_PCM_FLOAT,
        )
        // ~4 NES frames of headroom (>= the platform minimum) absorbs jitter
        // without adding noticeable latency.
        val bufBytes = maxOf(minBuf, sampleRate * 4 / 60 * 4)
        track = AudioTrack.Builder()
            .setAudioAttributes(attributes)
            .setAudioFormat(
                AudioFormat.Builder()
                    .setEncoding(AudioFormat.ENCODING_PCM_FLOAT)
                    .setSampleRate(sampleRate)
                    .setChannelMask(AudioFormat.CHANNEL_OUT_MONO)
                    .build(),
            )
            .setBufferSizeInBytes(bufBytes)
            .setTransferMode(AudioTrack.MODE_STREAM)
            .setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY)
            .build()
        // The buffer the track actually got (a low-latency track may be given
        // another size than the one asked for), in frames.
        val capacityFrames = track.bufferSizeInFrames.takeIf { it > 0 } ?: (bufBytes / FLOAT_MONO_FRAME_BYTES)
        pacer = AudioPacer(sampleRate, capacityFrames, FRAME_NANOS)
        // One buffer's worth may wait outside the track; more than that means it
        // has stopped taking audio, and the oldest goes (AudioQueue).
        queue = AudioQueue(capacityFrames * FLOAT_MONO_FRAME_BYTES)
        requestFocus()
        track.play()
    }

    private fun requestFocus() {
        val am = audioManager ?: return
        val req = focusRequest ?: AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
            .setAudioAttributes(attributes)
            .setOnAudioFocusChangeListener(focusListener)
            .build()
            .also { focusRequest = it }
        focusMuted = am.requestAudioFocus(req) != AudioManager.AUDIOFOCUS_REQUEST_GRANTED
        if (focusMuted) queueStale = true else track.setVolume(1f)
    }

    /** One frame of the game that runs, for [AudioPacer.frameNanos]. */
    fun setFramePeriod(nanos: Long) {
        pacer.frameNanos = nanos
    }

    /** Stop output while emulation is paused (backgrounded or user-paused), and
     *  give audio focus back so other apps can play. */
    fun pause() {
        if (!playing) return
        playing = false
        runCatching { track.pause() }
        focusRequest?.let { req -> audioManager?.abandonAudioFocusRequest(req) }
    }

    /** Resume output when emulation resumes, asking for focus again (a permanent
     *  loss is not handed back by the system on its own). */
    fun resume() {
        if (playing) return
        playing = true
        requestFocus()
        runCatching { track.play() }
    }

    /**
     * v1.8.4 hot path: write raw little-endian `f32` bytes straight to the
     * `PCM_FLOAT` track. The bytes come from `NesController.drainAudioBytes()` as a
     * single `ByteArray` (no per-sample `Float` boxing). v3.6.0: non-blocking --
     * the track takes what fits and [queue] keeps the rest, in order, for the next
     * call; the loop then sleeps [paceDelayNanos].
     *
     * The overload is `write(ByteBuffer, Int, Int)`, which takes data in the
     * track's own format, here PCM_FLOAT. The v3.2.0 draft's
     * `write(byte[], ..., WRITE_NON_BLOCKING)` is the 8/16-bit PCM overload and
     * fails on a float track; the order is set explicitly because a wrapped
     * buffer defaults to BIG_ENDIAN while the bytes come from `to_le_bytes`
     * (Android is little-endian, so this is the identity).
     */
    fun writeBytes(bytes: ByteArray) {
        if (queueStale) {
            // Kept, it played as a stale fragment when focus came back (v3.7.6).
            queueStale = false
            queue.clear()
        }
        if (focusMuted) return // another app holds audio focus (AND-03)
        if (bytes.isEmpty()) return
        wroteThisFrame = true
        val took = queue.offer(bytes) { buf ->
            track.write(buf, buf.remaining(), AudioTrack.WRITE_NON_BLOCKING)
        }
        writtenFrames += took / FLOAT_MONO_FRAME_BYTES
    }

    /**
     * How long the loop sleeps after this frame ([AudioPacer.delayNanos]): until
     * the track is back down to its target fill when the frame wrote audio, the
     * rest of the wall-clock frame when it did not.
     */
    fun paceDelayNanos(elapsedNanos: Long): Long {
        val head = track.playbackHeadPosition
        val audioDriven = wroteThisFrame
        wroteThisFrame = false
        return pacer.delayNanos(
            pacer.queuedFrames(writtenFrames, head),
            head,
            System.nanoTime(),
            elapsedNanos,
            audioDriven,
        )
    }

    fun release() {
        queue.clear()
        runCatching { track.pause(); track.flush(); track.stop() }
        focusRequest?.let { req -> audioManager?.abandonAudioFocusRequest(req) }
        track.release()
    }

    private companion object {
        /** Output volume while another app ducks us (a navigation prompt, say). */
        const val DUCK_VOLUME = 0.2f
    }
}

/**
 * A composable boundary with its own restart scope (v2.7.4, AND-02). State read
 * inside [content] invalidates only [content], not the caller's whole body --
 * which matters when the caller is a large screen and the state changes every
 * frame.
 */
@Composable
private fun androidx.compose.foundation.layout.BoxScope.FrameScope(
    content: @Composable androidx.compose.foundation.layout.BoxScope.() -> Unit,
) {
    content()
}

@Composable
private fun EmulatorScreen(
    emulator: EmulatorHandle,
    gamepad: GamepadManager,
    settings: AppSettings,
) {
    val context = androidx.compose.ui.platform.LocalContext.current
    val activity = context as? Activity
    // v1.8.8 "Atlas" (Workstream F/H): the typed host for PiP + deep-link + capture.
    val host = context as? MainActivity
    var frame by remember { mutableStateOf<ImageBitmap?>(null) }
    // v2.7.4 (AND-02): the one thing this screen's body needs from `frame` is
    // whether there is one (the idle screen vs the picture). As derived state it
    // invalidates this body only when that answer flips, not on every new frame;
    // the picture itself reads `frame` inside its own FrameScope.
    val hasFrame by remember { derivedStateOf { frame != null } }
    // v1.8.8 "Atlas" (Workstream H): true while we are in the PiP window — drives the
    // controls/HUD hide so only the gameplay picture shows in the floating window.
    val inPip = host?.inPipState?.value ?: false
    // v1.8.8 "Atlas" (Workstream F): the latest gameplay-frame bitmap (a reference to
    // the loop's reused buffer + the HD-pack buffer), captured for screenshot/clip.
    // Plain holder (not Compose state) read on a capture tap; the loop writes it.
    val capture = remember { CaptureState() }
    var recording by remember { mutableStateOf(false) }
    // Whether a ROM is currently loaded — drives the Open/Close toggle button and
    // gates the gameplay view vs. the idle (Open + recents) screen.
    var romLoaded by remember { mutableStateOf(false) }
    // v2.9.7 "Tandem": bumped whenever the loaded image or its disk side / NSF track /
    // cabinet screen changes, so the control bar's FDS / NSF / cabinet buttons
    // re-read the controller (a plain field, not Compose state).
    var mediaTick by remember { mutableStateOf(0) }
    // v2.9.7: a disk load that failed for want of the FDS BIOS, retried once the user
    // has chosen the BIOS file (see `fdsBiosPicker`).
    var pendingFdsRetry by remember { mutableStateOf<(() -> Unit)?>(null) }
    // HD-pack (v1.8.5): `hdActive` switches the UI to the Bitmap path (the GPU
    // SurfaceView is fixed 256x240; HD output is upscaled), `hd` holds its bitmap.
    var hdActive by remember { mutableStateOf(false) }
    val hd = remember { HdRender() }
    // Lua scripting (v1.8.6): whether a script is loaded + its rolling log output.
    var scriptLoaded by remember { mutableStateOf(false) }
    var scriptLog by remember { mutableStateOf("") }
    // RetroAchievements (v1.8.6): coarse login status text, the signed-in user (or
    // null), and the live HUD toast queue drained from the bridge each frame.
    var raStatus by remember { mutableStateOf("Logged out") }
    var raUserName by remember { mutableStateOf<String?>(null) }
    var raToasts by remember { mutableStateOf<List<RaToast>>(emptyList()) }
    // Set after a game was opened so RA can (re-)identify it once login completes;
    // cleared once raLoadGame has been issued for the current login + ROM.
    var raGameLoaded by remember { mutableStateOf(false) }
    // Netplay (v1.8.6, LAN/direct-IP): the panel sheet visibility, the latest status
    // snapshot (polled in the loop at the RA cadence), and the host's bound IP:port
    // to share once listening. `npActive` is mirrored each poll so the loop's
    // controls-gate (turbo/etc.) and the overlay react without re-locking the bridge.
    var showNetplay by remember { mutableStateOf(false) }
    var npStatus by remember { mutableStateOf<uniffi.rustynes_mobile.NpStatus?>(null) }
    var npHostInfo by remember { mutableStateOf<String?>(null) }
    // Online (room-code) netplay (v1.8.7): the host's 6-char code to share, set once
    // np_host_room returns (null otherwise).
    var npRoomCode by remember { mutableStateOf<String?>(null) }
    var npActive by remember { mutableStateOf(false) }
    // Tracks the previous login status to detect the LOGGED_OUT -> LOGGED_IN edge.
    var raWasLoggedIn by remember { mutableStateOf(false) }
    var raWaits by remember { mutableStateOf<Boolean?>(null) }
    // Off-main-thread scope for the one-shot SAF loads (HD-pack parse, config I/O).
    val scope = rememberCoroutineScope()
    // What the idle screen of a large window says: that no game runs, or which one does. What
    // the player has to know goes through [say].
    var status by remember { mutableStateOf(context.getString(R.string.status_open_rom)) }

    /** Tell the player [text], over whatever is on the screen. [game] is the one it is about: a
     *  task that ends later takes it along, for another may run by then. */
    fun say(kind: NoticeKind, text: String, game: NoticeGame? = emulator.noticeGame) =
        emulator.notices.say(Notice(kind, text, game))
    var recents by remember { mutableStateOf(RomLibrary.recents(context)) }
    // v1.8.8 "Atlas" (Workstream C): the box-art library state. `libraryVersion` is
    // bumped on every mutation to recompute the filtered/sorted view + folder list.
    var libraryVersion by remember { mutableStateOf(0) }
    var libFolder by remember { mutableStateOf<String?>(null) }
    var libFavoritesOnly by remember { mutableStateOf(false) }
    var libQuery by remember { mutableStateOf("") }
    var librarySort by remember { mutableStateOf(LibrarySort.RECENT) }
    // GameLibrary.view/folders read+parse library.json (and may run a one-time
    // migration WRITE) — keep that file I/O off the main thread so composition never
    // janks. produceState starts empty and posts the computed result when ready.
    val libraryEntries by produceState<ImmutableList<GameEntry>>(
        initialValue = persistentListOf(),
        libraryVersion, libFolder, libFavoritesOnly, libQuery, librarySort,
    ) {
        value = withContext(Dispatchers.IO) {
            GameLibrary.view(context, libFolder, libFavoritesOnly, libQuery, librarySort)
        }
    }
    val libraryFolders by produceState<ImmutableList<String>>(
        initialValue = persistentListOf(),
        libraryVersion,
    ) {
        value = withContext(Dispatchers.IO) { GameLibrary.folders(context) }
    }
    // The game a long-press/context action currently targets (set box art / move).
    var boxArtTarget by remember { mutableStateOf<GameEntry?>(null) }
    var folderTarget by remember { mutableStateOf<GameEntry?>(null) }
    var boxArtPreview by remember { mutableStateOf<BoxArtPreview?>(null) }
    // Folder batch-import progress (null = idle): (done, total).
    var importProgress by remember { mutableStateOf<Pair<Int, Int>?>(null) }
    // Settings are created at the theme root and passed in (v1.8.3).
    // Drive the audio-mute flag from the persisted setting.
    LaunchedEffect(settings.muted) { emulator.muted = settings.muted }
    LaunchedEffect(settings.cancelOpposites) {
        emulator.cancelOpposites = settings.cancelOpposites
        emulator.reapplyAllPorts()
    }
    var showSettings by remember { mutableStateOf(false) }
    var showStates by remember { mutableStateOf(false) }
    var showCheats by remember { mutableStateOf(false) }
    // v1.8.8 "Atlas" (Workstream D): a surfaced cloud-save conflict awaiting the user's
    // keep-local / keep-cloud choice (null = none). Set by a Snapshots open/push that
    // diverged; cleared once resolved or dismissed.
    // (v3.8.3) with the session whose automatic state it is about.
    var cloudConflict by remember { mutableStateOf<CloudQuestion?>(null) }

    /** Ask [next]. A question that is still open gives way, and its two copies are let go. */
    fun askConflict(next: CloudQuestion) {
        cloudConflict?.let { host?.cloudSave?.leaveConflict(it.conflict) }
        cloudConflict = next
    }
    // v3.8.3: a cloud state whose save and this device's have both gone on, for the game
    // that runs in the controller beside it. The player says which one stays.
    var cloudChoice by remember { mutableStateOf<Pair<GameSession, ByteArray>?>(null) }
    var openedGames by remember { mutableStateOf(0) }
    var showAbout by remember { mutableStateOf(false) }
    var showControllers by remember { mutableStateOf(false) }
    // First-run onboarding shows until the user ticks "Do not show again".
    var showOnboarding by remember { mutableStateOf(!settings.onboardingSuppressed) }
    var screenSize by remember { mutableStateOf(androidx.compose.ui.unit.IntSize.Zero) }

    // Controller-aware UI (v1.8.7, #41). True while >= 1 hardware pad is assigned;
    // collected from the manager's StateFlow (seeded by its launch enumeration, so a
    // pad connected at start-up is covered, and disconnect flips it back declaratively).
    val controllerActive by gamepad.hardwareControllerActive.collectAsStateWithLifecycle()
    // When a pad is active AND the user left auto-hide on, the on-screen pad collapses
    // and the game view takes the freed space. Reverts automatically on unplug.
    val controlsHidden = controllerActive && settings.autoHideControllerOnPad
    // The control bar / menu surface, shared by the touch "MENU pill" and the
    // pad's Guide button / Start+Select chord. `menuOpen` mirrors into the manager so
    // it knows to route the pad to menu navigation (and consume those inputs).
    var controlsVisible by remember { mutableStateOf(false) }
    val focusManager = LocalFocusManager.current
    // First-item focus anchor so opening via pad lands focus on the menu (so the
    // d-pad immediately moves between entries, A activates, B dismisses).
    val menuFocusRequester = remember { FocusRequester() }
    // Set when the menu is opened by the pad (Guide/chord) so a LaunchedEffect grabs
    // focus once it's composed; cleared on close. Touch-opened menus don't grab focus.
    var menuWantsFocus by remember { mutableStateOf(false) }

    // Keep the manager's menuOpen flag in lockstep with the control bar's visibility,
    // so pad input is routed to navigation exactly while the menu is on screen.
    LaunchedEffect(controlsVisible) { gamepad.menuOpen = controlsVisible }

    // Wire the pad's system-menu + navigation callbacks. They fire on the input
    // dispatch thread; marshal to the UI thread before touching Compose state/focus.
    DisposableEffect(gamepad) {
        gamepad.onSystemMenu = {
            activity?.runOnUiThread {
                controlsVisible = true
                menuWantsFocus = true
            }
        }
        gamepad.onMenuNav = { dir ->
            activity?.runOnUiThread {
                focusManager.moveFocus(
                    when (dir) {
                        MenuDir.UP -> FocusDirection.Up
                        MenuDir.DOWN -> FocusDirection.Down
                        MenuDir.LEFT -> FocusDirection.Left
                        MenuDir.RIGHT -> FocusDirection.Right
                    },
                )
            }
        }
        // A activates the focused entry by dispatching a synthetic Enter key (the
        // Material Button's default key-activation), so no per-button plumbing is
        // needed. The Activity is the focus owner's window for KeyEvent dispatch.
        gamepad.onMenuSelect = {
            activity?.runOnUiThread {
                val v = activity.window?.decorView?.findFocus()
                if (v != null) {
                    val now = android.os.SystemClock.uptimeMillis()
                    v.dispatchKeyEvent(KeyEvent(now, now, KeyEvent.ACTION_DOWN, KeyEvent.KEYCODE_DPAD_CENTER, 0))
                    v.dispatchKeyEvent(KeyEvent(now, now, KeyEvent.ACTION_UP, KeyEvent.KEYCODE_DPAD_CENTER, 0))
                }
            }
        }
        gamepad.onMenuDismiss = {
            activity?.runOnUiThread {
                menuWantsFocus = false
                controlsVisible = false
                focusManager.clearFocus()
            }
        }
        onDispose {
            gamepad.onSystemMenu = null
            gamepad.onMenuNav = null
            gamepad.onMenuSelect = null
            gamepad.onMenuDismiss = null
            gamepad.menuOpen = false
        }
    }

    // When the menu is opened by the pad, grab focus onto its first entry once the bar
    // is composed (a frame after controlsVisible flips), so the d-pad drives it.
    LaunchedEffect(controlsVisible, menuWantsFocus) {
        if (controlsVisible && menuWantsFocus) {
            // Yield a frame so the control-bar Row (and its FocusRequester) exist.
            delay(50)
            runCatching { menuFocusRequester.requestFocus() }
            menuWantsFocus = false
        }
    }

    // Casting (item 1): track external presentation displays and present the
    // gameplay there while the phone keeps the controller.
    val castManager = remember { CastManager(context) }
    DisposableEffect(Unit) {
        castManager.register()
        onDispose { castManager.unregister() }
    }
    // Experimental Chromecast (CAF) spectator mirror (v1.8.7, #38) — PREPPED but
    // gated behind the default-off BuildConfig.CHROMECAST_ENABLED flag. When off,
    // the sender never touches CastContext, no Cast button is shown, and the
    // sendFrame call below compiles out. The Presentation-API cast above is the
    // primary low-latency path and is untouched.
    val chromecast = remember { ChromecastSender(context) }
    if (BuildConfig.CHROMECAST_ENABLED) {
        DisposableEffect(Unit) {
            chromecast.register()
            onDispose { chromecast.unregister() }
        }
    }
    // v1.8.8 "Atlas" (Workstream A): drive layout off Window Size Classes — the
    // single adaptive layout driver across phone / foldable cover+inner / tablet /
    // free-form / desktop / ChromeOS / TV windows. Replaces the ad-hoc
    // screenWidthDp threshold. `compact` width (< 600 dp) is the phone / folded
    // cover screen; `medium` (>= 600 dp) and `expanded` (>= 840 dp) are tablets,
    // the Z Fold inner display, and resizable desktop windows.
    // V2 rather than `currentWindowAdaptiveInfo()`, which is deprecated: the
    // original cannot report the L and XL width classes. Nothing below changes
    // -- both breakpoints tested here are "at least", so a window that now
    // reports L or XL still satisfies EXPANDED. Confirmed against the artifact:
    // `currentWindowAdaptiveInfoV2` is present in adaptive 1.3.0 and takes no
    // caller-supplied parameters.
    val windowSizeClass = currentWindowAdaptiveInfoV2().windowSizeClass
    val isMediumWidth = windowSizeClass.isWidthAtLeastBreakpoint(WindowSizeClass.WIDTH_DP_MEDIUM_LOWER_BOUND)
    val isExpandedWidth = windowSizeClass.isWidthAtLeastBreakpoint(WindowSizeClass.WIDTH_DP_EXPANDED_LOWER_BOUND)

    // Current screen mode (item 5): each remembers its own controller size/opacity.
    // Cast wins; otherwise a compact-width window is the folded cover screen and a
    // medium/expanded window (unfolded inner display, tablet, desktop) is "Inner".
    val screenMode = when {
        castManager.casting -> ScreenMode.Cast
        !isMediumWidth -> ScreenMode.Cover
        else -> ScreenMode.Inner
    }

    // Native wgpu SurfaceView renderer (v1.8.4, Workstream B). Opt-in + API 33+;
    // read ONCE at launch so it never flips mid-session. When off (default), the
    // proven Compose Bitmap path is used unchanged. The emulation loop still packs
    // the Bitmap (for casting / the idle thumbnail); the SurfaceView just draws the
    // raw frame on the GPU.
    val gpuSurface = remember {
        if (settings.useGpuRenderer &&
            Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
            NativeRenderer.ensureLoaded()
        ) {
            NesSurfaceView(context)
        } else {
            null
        }
    }
    // v3.8.3: a device whose driver cannot build the renderer shows the Bitmap picture.
    // It was black: the view was there, so nothing else drew.
    var gpuFailed by remember { mutableStateOf(false) }
    DisposableEffect(gpuSurface) {
        gpuSurface?.onUnusable = {
            gpuFailed = true
            say(NoticeKind.FAILED, "The GPU renderer does not work on this device; the standard one is used", game = null)
        }
        onDispose { gpuSurface?.onUnusable = null }
    }
    // Drive the GPU renderer's filter + its tuning params from the settings; the
    // VideoFilter ordinals line up with the native filter codes. Re-applies live
    // whenever the selected filter OR any of its sliders change. No-op without it.
    LaunchedEffect(
        gpuSurface,
        settings.filter,
        settings.scanlineIntensity,
        settings.scanlineRows,
        settings.apertureMask,
        settings.ntscSaturation,
        settings.ntscSharpness,
        settings.ntscTint,
        settings.ntscPhase,
    ) {
        gpuSurface?.setFilter(settings.filter.ordinal, settings.filterParams(settings.filter))
    }

    // Per-game DB (v1.8.5): remember the chosen filter for the loaded ROM (by SHA),
    // so it reopens with that look. Fires on filter change; a no-op without a ROM.
    LaunchedEffect(settings.filter) {
        emulator.romSha?.takeIf { it.isNotEmpty() }?.let { sha ->
            // The JSON read+write is small but still disk I/O — keep it off the main
            // thread (this effect runs on the main dispatcher).
            withContext(Dispatchers.IO) {
                GameConfig.setFilter(context, sha, settings.filter.ordinal)
            }
        }
    }

    // v2.7.4 (frontend audit AND-04): open a ROM with every blocking step -- the
    // stream read (a cloud-backed SAF document can stall), the hash, the battery
    // and save-state loads, the recents / library writes -- on Dispatchers.IO, then
    // swap it in on the main thread. Before, all of it ran on the main thread.
    // One at a time and in the order asked for (v3.8.3): of two opened quickly, the first could
    // be ready last and take the place of the second.
    val opening = remember { kotlinx.coroutines.sync.Mutex() }
    // [lose]: the player has said that what is not saved of the running game may go (v3.8.4).
    fun openRom(uri: Uri?, name: () -> String?, read: () -> ByteArray, errPrefix: String, lose: Boolean = false) {
        scope.launch {
            opening.withLock {
                runCatching {
                    // The slow part first: the running game goes on during it.
                    val (bytes, title) = withContext(Dispatchers.IO) { read() to name() }
                    status = emulator.gate.holding {
                        val prepared = withContext(Dispatchers.IO) {
                            // Write the running game's battery save and state first, so
                            // reopening the same game reads them back. v3.8.3: it stands still
                            // until the other is in its place, so nothing is missing.
                            val kept = emulator.session?.keepAll(context) { raKeepProgress(context, emulator, settings) }
                            kept?.unsaved?.takeUnless { lose }?.let { throw NotSaved(it) }
                            // And let a setting still in the queue arrive in the file.
                            withContext(GameConfig.storing) {}
                            // v3.8.2 — hardcore needs a login, so without a saved one the
                            // game resumes where it was left.
                            val savedLogin =
                                AutoResume.savedLogin(settings.raEnabled, settings.raToken, settings.raUsername)
                            val login = SavedLogin(settings.raUsername, settings.raToken).takeIf { savedLogin }
                            prepareRom(context, emulator.notices, bytes, uri, title, login, settings.raHardcore) { sha, isDatach ->
                                // The same game would begin from the older file, and its next
                                // save would replace what the running one has.
                                // Nor another Datach game from the older memory (v3.8.4).
                                val older = kept?.failed == true && sha == emulator.romSha ||
                                    kept?.sharedFailed == true && isDatach
                                check(lose || !older) {
                                    context.getString(R.string.notice_save_not_written)
                                }
                            }
                        }
                        publishRom(context, scope, emulator, prepared, settings).also {
                            // A question that is still open was about the game that has gone.
                            emulator.leaving.settle()
                        }
                    }
                    // v3.8.3: the new controller's login has not been answered yet, whatever
                    // the last one's was. Its answer is what identifies the game.
                    raGameLoaded = false
                    raWasLoggedIn = false
                    raWaits = null
                    openedGames++
                    // What was asked about the game before; it is asked again with that game.
                    cloudChoice = null
                    cloudConflict?.let {
                        host?.cloudSave?.leaveConflict(it.conflict)
                        cloudConflict = null
                    }
                    emulator.showSubScreen = false
                    mediaTick++
                    recents = withContext(Dispatchers.IO) { RomLibrary.recents(context) }
                    libraryVersion++
                }.onFailure {
                    // v2.9.7: an FDS disk with no BIOS stored -- ask for disksys.rom once,
                    // then load the same disk again (fdsBiosPicker below, which also tells
                    // what came of it: until then this is a question and not a failure).
                    if (it is MobileException.MissingFdsBios) {
                        pendingFdsRetry = { openRom(uri, name, read, errPrefix, lose) }
                    } else if (it is NotSaved) {
                        emulator.leaving.ask(it.why) { openRom(uri, name, read, errPrefix, lose = true) }
                    } else {
                        say(NoticeKind.FAILED, "$errPrefix: ${it.message}", game = null)
                    }
                }
            }
        }
    }

    // SAF document picker — no broad storage permission required. The picked
    // bytes are handed straight to the core (no path), a persistable read grant
    // is taken, and the ROM is recorded in the recents list (Workstream E).
    val picker = androidx.activity.compose.rememberLauncherForActivityResult(
        androidx.activity.result.contract.ActivityResultContracts.OpenDocument(),
    ) { uri ->
        if (uri != null) {
            openRom(
                uri,
                // A content-resolver query: resolved on the I/O thread too.
                name = { runCatching { displayName(context, uri) }.getOrNull() },
                read = {
                    (context.contentResolver.openInputStream(uri)
                        ?: throw java.io.IOException("can't open ROM stream")).use { it.readBytes() }
                },
                errPrefix = "Failed to load ROM",
            )
        }
    }

    // v2.9.7 "Tandem" (plan item 6): the FDS BIOS picker. Opened by a disk load that
    // failed with MissingFdsBios; the chosen file is validated (8 KiB), stored once in
    // app storage (FdsBios), and the pending disk load retried with it.
    val fdsBiosPicker = androidx.activity.compose.rememberLauncherForActivityResult(
        androidx.activity.result.contract.ActivityResultContracts.OpenDocument(),
    ) { uri ->
        val retry = pendingFdsRetry
        pendingFdsRetry = null
        if (uri != null) {
            scope.launch {
                val stored = withContext(Dispatchers.IO) {
                    runCatching {
                        val bytes = (context.contentResolver.openInputStream(uri)
                            ?: throw java.io.IOException("can't open BIOS stream")).use { it.readBytes() }
                        FdsBios.save(context, bytes)
                    }.getOrDefault(false)
                }
                if (stored) {
                    retry?.invoke()
                } else {
                    say(NoticeKind.FAILED, "Not an FDS BIOS: disksys.rom is exactly ${FdsBios.SIZE} bytes", game = null)
                }
            }
        } else {
            // Cancelled: say what the disk needs and how to supply it (CodeRabbit on #577).
            say(NoticeKind.FAILED, "FDS disks need the BIOS: load the disk again and choose disksys.rom", game = null)
        }
    }
    LaunchedEffect(pendingFdsRetry) {
        if (pendingFdsRetry != null) fdsBiosPicker.launch(arrayOf("*/*"))
    }

    // The game that a setting is about. Settings can be opened without one, and until v3.8.4
    // "Script loaded" and its like were then said about nothing.
    fun openGame(): NesController? = emulator.controller.also {
        if (it == null) say(NoticeKind.FAILED, "Open a ROM first", game = null)
    }

    // SAF picker for a custom .pal palette (a 192-byte RGB table; extra colours,
    // e.g. a 512-colour Mesen palette, are ignored). Applied live to the running
    // core via the bridge; presentation-only, so determinism is untouched.
    val palettePicker = androidx.activity.compose.rememberLauncherForActivityResult(
        androidx.activity.result.contract.ActivityResultContracts.OpenDocument(),
    ) { uri ->
        val ctrl = if (uri != null) openGame() else null
        if (uri != null && ctrl != null) {
            val game = emulator.noticeGame
            scope.launch {
                runCatching {
                    withContext(Dispatchers.IO) {
                        val bytes = (context.contentResolver.openInputStream(uri)
                            ?: throw java.io.IOException("can't open palette stream")).use { it.readBytes() }
                        ctrl.loadPalette(bytes)
                    }
                    if (emulator.controller !== ctrl) return@launch
                    say(NoticeKind.DONE, "Palette loaded: ${displayName(context, uri)}", game)
                }.onFailure { say(NoticeKind.FAILED, "Failed to load palette: ${it.message}", game) }
            }
        }
    }

    // SAF picker to play a .rnm TAS movie (reads the bytes, seeks to its start).
    val moviePicker = androidx.activity.compose.rememberLauncherForActivityResult(
        androidx.activity.result.contract.ActivityResultContracts.OpenDocument(),
    ) { uri ->
        val ctrl = if (uri != null) openGame() else null
        if (uri != null && ctrl != null) {
            val game = emulator.noticeGame
            scope.launch { runCatching {
                withContext(Dispatchers.IO) {
                    val bytes = (context.contentResolver.openInputStream(uri)
                        ?: throw java.io.IOException("can't open movie stream")).use { it.readBytes() }
                    ctrl.moviePlay(bytes)
                }
                if (emulator.controller !== ctrl) return@launch
                say(NoticeKind.DONE, "Playing movie: ${displayName(context, uri)}", game)
                // v2.0.4: surface any host-localizable bridge warnings queued by the
                // load (e.g. a pre-Timebase .rnm — ADR 0028) as a device-locale string
                // resource, resolving the HostWarning code rather than the bridge's
                // baked-in English, keeping Android in parity with desktop/wasm.
                ctrl.drainWarningCodes()
                    .map { hostWarningText(context, it) }
                    .takeIf { it.isNotEmpty() }
                    ?.let { say(NoticeKind.FAILED, it.joinToString("\n"), game) }
            }.onFailure { say(NoticeKind.FAILED, "Failed to play movie: ${it.message}", game) } }
        }
    }

    // SAF document creator to save the just-recorded .rnm movie (finalizes + writes).
    val movieExport = remember { MovieExport() }
    val movieSaver = androidx.activity.compose.rememberLauncherForActivityResult(
        androidx.activity.result.contract.ActivityResultContracts.CreateDocument("application/octet-stream"),
    ) { uri ->
        if (uri != null) {
            val game = emulator.noticeGame
            val ctrl = emulator.controller
            scope.launch { runCatching {
                val size = withContext(Dispatchers.IO) {
                    movieExport.write(
                        recording = ctrl?.movieIsRecording() == true,
                        stop = { ctrl?.movieStopRecording() ?: ByteArray(0) },
                    ) { bytes ->
                        (context.contentResolver.openOutputStream(uri)
                            ?: throw java.io.IOException("can't open the file")).use { it.write(bytes) }
                    }
                }
                if (size == null) {
                    say(NoticeKind.FAILED, "No movie to save", game)
                } else {
                    say(NoticeKind.DONE, "Saved movie ($size bytes)", game)
                }
            }.onFailure { say(NoticeKind.FAILED, "Movie not saved (${it.message}). It is kept: choose Stop & Save again", game) } }
        }
    }

    // SAF picker for an HD-pack .zip (Mesen-style hires.txt + PNG tiles). Loads it,
    // sizes the upscaled output bitmap, and switches the UI to the Bitmap path.
    val hdpackPicker = androidx.activity.compose.rememberLauncherForActivityResult(
        androidx.activity.result.contract.ActivityResultContracts.OpenDocument(),
    ) { uri ->
        // The game it was chosen for, which can be another one when the file is read.
        val ctrl = if (uri != null) openGame() else null
        if (uri != null && ctrl != null) {
            val game = emulator.noticeGame
            // Read + parse + decode the pack off the main thread (it can be large);
            // the bitmap/state updates land back on the main dispatcher.
            scope.launch {
                runCatching {
                    val dims = withContext(Dispatchers.IO) {
                        val bytes = (context.contentResolver.openInputStream(uri)
                            ?: throw java.io.IOException("can't open HD-pack stream")).use { it.readBytes() }
                        ctrl.loadHdpackFromZipBytes(bytes)
                        ctrl.hdpackDimensions()
                    }
                    if (emulator.controller !== ctrl) return@launch
                    val w = dims[0].toInt()
                    val h = dims[1].toInt()
                    if (w > 0 && h > 0) {
                        hd.w = w
                        hd.h = h
                        hd.bitmap = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
                        hd.pixels = IntArray(w * h)
                        hdActive = true
                        say(NoticeKind.DONE, "HD-pack loaded (${w}x$h)", game)
                    } else {
                        say(NoticeKind.FAILED, "HD-pack: no usable tiles", game)
                    }
                }.onFailure { say(NoticeKind.FAILED, "Failed to load HD-pack: ${it.message}", game) }
            }
        }
    }

    // SAF picker for a Lua script (.lua) — loaded into the sandboxed engine; its
    // on_frame callback then runs each frame and its print/log output is shown.
    val scriptPicker = androidx.activity.compose.rememberLauncherForActivityResult(
        androidx.activity.result.contract.ActivityResultContracts.OpenDocument(),
    ) { uri ->
        // The game it was chosen for, which can be another one when the file is read.
        val ctrl = if (uri != null) openGame() else null
        if (uri != null && ctrl != null) {
            val game = emulator.noticeGame
            scope.launch {
                runCatching {
                    val src = withContext(Dispatchers.IO) {
                        (context.contentResolver.openInputStream(uri)
                            ?: throw java.io.IOException("can't open script stream")).use { it.readBytes() }
                            .decodeToString()
                    }
                    withContext(Dispatchers.IO) { ctrl.loadScript(src) }
                    if (emulator.controller !== ctrl) return@launch
                    scriptLoaded = true
                    scriptLog = ""
                    say(NoticeKind.DONE, "Script loaded: ${displayName(context, uri)}", game)
                }.onFailure { say(NoticeKind.FAILED, "Failed to load script: ${it.message}", game) }
            }
        }
    }

    // v1.8.8 "Atlas" (Workstream C): SAF image picker to set a game's box art. The
    // picked content URI is persisted (a read grant taken) and stored on the entry.
    val boxArtPicker = androidx.activity.compose.rememberLauncherForActivityResult(
        androidx.activity.result.contract.ActivityResultContracts.OpenDocument(),
    ) { uri ->
        val target = boxArtTarget
        if (uri != null && target != null) {
            runCatching {
                context.contentResolver.takePersistableUriPermission(
                    uri,
                    Intent.FLAG_GRANT_READ_URI_PERMISSION,
                )
            }
            GameLibrary.setBoxArt(context, target.sha, uri.toString())
            libraryVersion++
        }
        boxArtTarget = null
        boxArtPreview = null
    }

    // v1.8.8 "Atlas" (Workstream C): batch folder import. ACTION_OPEN_DOCUMENT_TREE
    // grants a persistable read over a whole directory; we enumerate it for ROM files
    // (+ sibling box-art images) off the main thread and register each in the library.
    val treeImporter = androidx.activity.compose.rememberLauncherForActivityResult(
        androidx.activity.result.contract.ActivityResultContracts.OpenDocumentTree(),
    ) { treeUri ->
        if (treeUri != null) {
            runCatching {
                context.contentResolver.takePersistableUriPermission(
                    treeUri,
                    Intent.FLAG_GRANT_READ_URI_PERMISSION,
                )
            }
            scope.launch {
                importProgress = 0 to 0
                val added = withContext(Dispatchers.IO) {
                    LibraryImport.importTree(context, treeUri) { done, total ->
                        importProgress = done to total
                    }
                }
                importProgress = null
                libraryVersion++
                say(NoticeKind.DONE, context.getString(R.string.library_imported_count, added), game = null)
            }
        }
    }

    // v1.8.8 "Atlas" (Workstream C): auto-match box art from the libretro library for
    // a game (user-triggered). Shows a preview before applying; on no match offers the
    // manual SAF picker. Network fetch + decode run off the main thread.
    fun findBoxArt(entry: GameEntry) {
        boxArtTarget = entry
        boxArtPreview = BoxArtPreview.Searching(entry.name)
        scope.launch {
            val file = withContext(Dispatchers.IO) {
                // Prefer the user's ScreenScraper / TheGamesDB credentials if set;
                // fall back to the no-account libretro-thumbnails corpus.
                ScraperSources.fetchBoxArt(context, settings, entry.sha, entry.name)
            }
            boxArtPreview = if (file != null) {
                BoxArtPreview.Found(android.net.Uri.fromFile(file).toString(), entry.name)
            } else {
                BoxArtPreview.NotFound(entry.name)
            }
        }
    }

    // Identify the loaded ROM to RetroAchievements: compute its SHA-256, read any
    // saved progress sidecar, and call raLoadGame off-thread. A no-op unless RA is
    // enabled, a ROM is loaded, and the session is logged in. Marks raGameLoaded so
    // a login that completes after the ROM was opened can re-issue this once.
    fun raIdentifyGame() {
        val ctrl = emulator.controller ?: return
        val bytes = emulator.romBytes ?: return
        // All of one opening of one game (v3.8.4): another can take its place at any time,
        // and its sidecar and its answer are its own.
        val session = emulator.session ?: return
        val shaHex = session.sha
        if (!settings.raEnabled) return
        val game = emulator.noticeGame
        scope.launch {
            runCatching {
                // v3.8.2: loaded only if it was asked for. Until v3.8.2 a game opened
                // while the saved login was still being tried counted as loaded, so
                // the login that followed did not ask either. (From the first request
                // on, the bridge repeats it itself after a login that needs it.)
                val asked = withContext(Dispatchers.IO) {
                    if (!ctrl.raIsEnabled() || ctrl.raLoginStatus() != RaLoginStatus.LOGGED_IN) {
                        return@withContext false
                    }
                    // v2.9.9 (NF-21): read the sidecar from the key raSaveProgress
                    // writes it under (the ROM identity); until v2.9.9 this read the
                    // whole file's hash while the write used emulator.romSha.
                    val sha = shaHex.chunked(2).map { it.toInt(16).toByte() }.toByteArray()
                    val sidecar = RaProgressStore.load(context, shaHex)
                    ctrl.raLoadGame(bytes, sha, sidecar)
                    true
                }
                if (asked && emulator.session === session) raGameLoaded = true
            }.onFailure { say(NoticeKind.FAILED, "RA load failed: ${it.message}", game) }
        }
    }

    // Persist the current RA progress sidecar (if any) for the loaded ROM.
    fun raSaveProgress(evenIfOff: Boolean = false) = raKeepProgress(context, emulator, settings, evenIfOff)

    // v3.8.4: whatever ends the running game by the player's own choice goes through here.
    fun leaveGame(then: () -> Unit) {
        emulator.leaving.leave(
            unsaved = { emulator.gate.holding { emulator.session?.keepAll(context) { raSaveProgress() }?.unsaved } },
            then = then,
        )
    }

    // v3.6.0 (`T-ANDROID-API37`): LAN / direct-IP netplay needs
    // ACCESS_LOCAL_NETWORK on Android 17 once the app targets API 37; without it
    // the UDP socket's sends fail with EPERM and a join only times out. The
    // decision is LocalNetworkAccess's (JVM-tested); this asks the system when it
    // says ASK and runs the held action only on a grant.
    var pendingLanAction by remember { mutableStateOf<(() -> Unit)?>(null) }
    // Shown in the netplay sheet: `status` is drawn only on the idle screen, so a
    // refusal while a game runs (the only time LAN play can start) was invisible
    // there (found on the API 37 emulator).
    var npNotice by remember { mutableStateOf<String?>(null) }
    val localNetworkPrompt = androidx.activity.compose.rememberLauncherForActivityResult(
        androidx.activity.result.contract.ActivityResultContracts.RequestPermission(),
    ) { granted ->
        val action = pendingLanAction
        pendingLanAction = null
        when (LocalNetworkAccess.afterPrompt(granted)) {
            LocalNetworkAccess.Outcome.PROCEED -> action?.invoke()
            LocalNetworkAccess.Outcome.REFUSED -> {
                // The sheet that asked is open, and says it.
                npNotice = context.getString(R.string.netplay_local_network_refused)
            }
        }
    }

    fun withLocalNetwork(action: () -> Unit) {
        npNotice = null
        val granted = androidx.core.content.ContextCompat.checkSelfPermission(
            context,
            LocalNetworkAccess.PERMISSION,
        ) == android.content.pm.PackageManager.PERMISSION_GRANTED
        when (LocalNetworkAccess.decide(Build.VERSION.SDK_INT, context.applicationInfo.targetSdkVersion, granted)) {
            LocalNetworkAccess.Decision.PROCEED -> action()
            LocalNetworkAccess.Decision.ASK -> {
                pendingLanAction = action
                localNetworkPrompt.launch(LocalNetworkAccess.PERMISSION)
            }
        }
    }

    // Netplay (v1.8.6): begin hosting. The socket bind is network I/O, so run it off
    // the main thread; on success surface the OS-bound port + this device's LAN IP as
    // "IP:port" for the joiner to dial. A ROM must be loaded (the ROM hash gates the
    // handshake) — the bridge errors otherwise.
    fun netplayHost(localPort: UShort, numPlayers: UByte) {
        val game = emulator.noticeGame
        val ctrl = emulator.controller
        if (ctrl == null) {
            say(NoticeKind.FAILED, "Open a ROM first, then host")
            return
        }
        scope.launch {
            runCatching {
                val bound = withContext(Dispatchers.IO) { ctrl.npHost(localPort, numPlayers) }
                val ip = localWifiIpv4(context) ?: "<this device's IP>"
                npHostInfo = "$ip:$bound"
                say(NoticeKind.DONE, "Hosting on $ip:$bound — waiting for a player", game)
                host?.playGames?.unlock(PgsIds.ACH_FIRST_NETPLAY)
            }.onFailure { say(NoticeKind.FAILED, "Host failed: ${it.message}", game) }
        }
    }

    // Netplay (v1.8.6): join a host at "ip:port" (parse + bind + connect = network
    // I/O, so off the main thread). A ROM must be loaded so the ROM-hash check passes.
    fun netplayJoin(address: String) {
        val game = emulator.noticeGame
        val ctrl = emulator.controller
        if (ctrl == null) {
            say(NoticeKind.FAILED, "Open the same ROM first, then join")
            return
        }
        npHostInfo = null
        scope.launch {
            runCatching {
                withContext(Dispatchers.IO) { ctrl.npJoin(address) }
                say(NoticeKind.DONE, "Joining $address…", game)
                host?.playGames?.unlock(PgsIds.ACH_FIRST_NETPLAY)
            }.onFailure { say(NoticeKind.FAILED, "Join failed: ${it.message}", game) }
        }
    }

    // Netplay (v1.8.7): host an online (room-code) session. Registers with the
    // signaling relay + STUN/NAT traversal (all network I/O, so off the main thread);
    // on success the bridge returns a 6-char room code to share. A ROM must be loaded
    // (the ROM hash gates the handshake). The NpNetConfig endpoints come from Settings
    // (defaulting to the placeholder relay), so an unconfigured relay fails here fast.
    fun netplayHostRoom() {
        val game = emulator.noticeGame
        val ctrl = emulator.controller
        if (ctrl == null) {
            say(NoticeKind.FAILED, "Open a ROM first, then host")
            return
        }
        npHostInfo = null
        npRoomCode = null
        scope.launch {
            runCatching {
                val cfg = netplayConfig(settings)
                val code = withContext(Dispatchers.IO) { ctrl.npHostRoom(2u, cfg) }
                npRoomCode = code
                say(NoticeKind.DONE, "Hosting online — room code $code", game)
                host?.playGames?.unlock(PgsIds.ACH_FIRST_NETPLAY)
            }.onFailure { say(NoticeKind.FAILED, "Host failed: ${it.message}", game) }
        }
    }

    // Netplay (v1.8.7): join an online session by its 6-char room code. NAT traversal
    // = network I/O, so off the main thread. A ROM must be loaded so the ROM-hash check
    // passes; the code is persisted so the Join-online field prefills it next time.
    fun netplayJoinRoom(code: String) {
        val game = emulator.noticeGame
        val ctrl = emulator.controller
        if (ctrl == null) {
            say(NoticeKind.FAILED, "Open the same ROM first, then join")
            return
        }
        npHostInfo = null
        npRoomCode = null
        scope.launch {
            runCatching {
                val cfg = netplayConfig(settings)
                withContext(Dispatchers.IO) { ctrl.npJoinRoom(code, cfg) }
                say(NoticeKind.DONE, "Joining room $code…", game)
                host?.playGames?.unlock(PgsIds.ACH_FIRST_NETPLAY)
            }.onFailure { say(NoticeKind.FAILED, "Join failed: ${it.message}", game) }
        }
    }

    // Share the room code via the system ACTION_SEND chooser (v1.8.7).
    fun shareRoomCode(code: String) {
        runCatching {
            val send = android.content.Intent(android.content.Intent.ACTION_SEND).apply {
                type = "text/plain"
                putExtra(
                    android.content.Intent.EXTRA_TEXT,
                    "Join my RustyNES game — room code: $code",
                )
            }
            context.startActivity(
                android.content.Intent.createChooser(send, "Share room code"),
            )
        }.onFailure { say(NoticeKind.FAILED, "Couldn't share: ${it.message}") }
    }

    // Netplay (v1.8.6): tear the session down and return to single-player.
    fun netplayLeave() {
        scope.launch {
            withContext(Dispatchers.IO) { runCatching { emulator.controller?.npLeave() } }
            npHostInfo = null
            npRoomCode = null
            npStatus = null
            npActive = false
            say(NoticeKind.DONE, "Left netplay")
        }
    }

    // Open a recent ROM via its persistable content URI.
    fun openRecent(rom: RecentRom) {
        val uri = runCatching { Uri.parse(rom.uri) }.getOrElse {
            say(NoticeKind.FAILED, "Can't open ${rom.name}: ${it.message}", game = null)
            return
        }
        openRom(
            uri,
            name = { rom.name },
            read = {
                (context.contentResolver.openInputStream(uri)
                    ?: throw java.io.IOException("can't open recent ROM stream")).use { it.readBytes() }
            },
            errPrefix = "Can't open ${rom.name}",
        )
    }

    // v1.8.8 "Atlas" (Workstream C): open a library game by its entry. Loads from the
    // persistable SAF URI; an entry with no URI (a migrated recent that was never
    // re-opened, or a debug autoload) can't be loaded that way and reports as much.
    fun playGame(entry: GameEntry) {
        if (entry.uri.isEmpty()) {
            say(NoticeKind.FAILED, "No file for ${entry.name} — open it once to link it", game = null)
            return
        }
        val uri = runCatching { Uri.parse(entry.uri) }.getOrElse {
            say(NoticeKind.FAILED, "Can't open ${entry.name}: ${it.message}", game = null)
            return
        }
        openRom(
            uri,
            name = { entry.name },
            read = {
                (context.contentResolver.openInputStream(uri)
                    ?: throw java.io.IOException("can't open ROM stream")).use { it.readBytes() }
            },
            errPrefix = "Can't open ${entry.name}",
        )
    }

    // v1.8.8 "Atlas" (Workstream F): capture a screenshot of the current gameplay
    // frame to Pictures/RustyNES (MediaStore) and offer a share. The save (PNG
    // encode + ContentResolver I/O) runs off the main thread; a brief status/toast
    // reports the result. Gameplay-only — the captured bitmap carries no UI chrome.
    fun takeScreenshot() {
        val game = emulator.noticeGame
        if (!Capture.supported) {
            say(NoticeKind.FAILED, context.getString(R.string.capture_unsupported))
            return
        }
        // v3.7.0 (`T-ANDROID-GPU-FRAMESKIP`): pack a deferred GPU-path frame first.
        capture.refreshLatest?.invoke()
        val src = capture.latestFrame
        if (src == null) {
            say(NoticeKind.FAILED, context.getString(R.string.capture_screenshot_failed), game)
            return
        }
        // Snapshot the frame on the main thread (the loop reuses it in place), then
        // encode + save off-thread.
        val snapshot = runCatching { src.copy(Bitmap.Config.ARGB_8888, false) }.getOrNull()
        if (snapshot == null) {
            say(NoticeKind.FAILED, context.getString(R.string.capture_screenshot_failed), game)
            return
        }
        scope.launch {
            val uri = withContext(Dispatchers.IO) { Capture.saveScreenshot(context, snapshot) }
            runCatching { snapshot.recycle() }
            if (uri != null) {
                say(NoticeKind.DONE, context.getString(R.string.capture_screenshot_saved), game)
                Capture.share(context, uri, image = true)
            } else {
                say(NoticeKind.FAILED, context.getString(R.string.capture_screenshot_failed), game)
            }
        }
    }

    // v1.8.8 "Atlas" (Workstream F): toggle gameplay-clip recording. Start arms a
    // rolling ring buffer (the loop offers frames to it); Stop drains it, encodes the
    // MP4 off-thread to Movies/RustyNES, and offers a share. Video-only for now (the
    // audio mux is recorded as not done in Capture.kt, MOB-08).
    fun toggleRecording() {
        if (!Capture.supported) {
            say(NoticeKind.FAILED, context.getString(R.string.capture_unsupported))
            return
        }
        val existing = capture.clip
        if (existing == null) {
            // Start: size the ring from the active picture (HD-pack vs base NES).
            val w = if (hdActive && hd.w > 0) hd.w else NES_WIDTH
            val h = if (hdActive && hd.h > 0) hd.h else NES_HEIGHT
            capture.clip = Capture.ClipBuffer(w, h)
            recording = true
            say(NoticeKind.DONE, context.getString(R.string.capture_recording))
        } else {
            val game = emulator.noticeGame
            // Stop: detach the ring + encode it.
            capture.clip = null
            recording = false
            val w = existing.width
            val h = existing.height
            scope.launch {
                val frames = existing.drain()
                val uri = withContext(Dispatchers.IO) { Capture.encodeClip(context, frames, w, h) }
                if (uri != null) {
                    say(NoticeKind.DONE, context.getString(R.string.capture_clip_saved), game)
                    Capture.share(context, uri, image = false)
                } else {
                    say(NoticeKind.FAILED, context.getString(R.string.capture_clip_failed), game)
                }
            }
        }
    }

    // v1.8.8 "Atlas" (Workstream H): keep the host's PiP gate in sync with whether a
    // ROM is actually running, so onUserLeaveHint only auto-enters PiP during play.
    LaunchedEffect(romLoaded, openedGames) {
        host?.romRunningForPip = romLoaded
        // v1.8.8 "Atlas" (Workstream E): "first ROM loaded" PGS achievement. No-op
        // behind the default-off PGS_ENABLED flag / when not signed in; unlock is
        // idempotent server-side. DISTINCT from RetroAchievements (per-game) above.
        if (romLoaded) host?.playGames?.unlock(PgsIds.ACH_FIRST_ROM)
        // v1.8.8 "Atlas" (Workstream D): on first open of a ROM, pull any cloud copy of
        // its auto save-slot down so a save made on another device resumes here. No-op
        // unless cloud saves are active (flag + signed-in + toggle); local saves stay
        // authoritative otherwise. Runs off the main thread (Snapshot I/O is blocking).
        val session = emulator.session
        if (romLoaded && session != null && host?.cloudSave?.isActive(settings) == true && session.cloud.ask()) {
            // The Snapshots Tasks dispatch their own callbacks; just kick it off.
            //
            // The game was opened with this device's own state (#166), so a cloud copy goes
            // into the running controller, and into the local slot only then. Until v3.8.3
            // it replaced the slot first, whatever became of it. What may happen when is
            // CloudSync's; a call for a game that is no longer open changes nothing.
            scope.launch {
                val past = withContext(Dispatchers.IO) { session.cloud.past() }
                host.cloudSave.pullSlot(session.sha, settings, past) { pulled ->
                    when (pulled) {
                        is Pulled.Conflict ->
                            if (session.cloud.conflict() && emulator.session === session) {
                                askConflict(CloudQuestion(session, pulled.conflict))
                            } else {
                                host.cloudSave.leaveConflict(pulled.conflict)
                            }
                        // Neither replaced nor asked about: nobody knows what it is.
                        Pulled.Unsettled -> if (session.cloud.conflict() && emulator.session === session) {
                            say(NoticeKind.FAILED, context.getString(R.string.notice_cloud_unsettled))
                        }
                        Pulled.Nothing, is Pulled.Copy -> scope.launch {
                            val copy = (pulled as? Pulled.Copy)?.bytes
                            if (copy != null) host.playGames.unlock(PgsIds.ACH_FIRST_CLOUD_SYNC)
                            // By now the game runs, so another device's copy is the player's to
                            // take or to leave.
                            val another = withContext(Dispatchers.IO) { session.cloud.arrived(copy) }
                            if (copy != null && another && emulator.session === session) cloudChoice = session to copy
                        }
                    }
                }
            }
        }
    }

    // v1.8.8 "Atlas" (Workstream H): consume a deep-link action from a Quick Settings
    // tile / app shortcut / widget launch. "resume" opens the last-played library
    // game; "open" raises the SAF picker; "library" shows the idle/library screen.
    // The action is cleared once handled so a recomposition/config-change doesn't
    // re-fire it.
    LaunchedEffect(host?.deepLinkState?.value) {
        val action = host?.deepLinkState?.value ?: return@LaunchedEffect
        when (action) {
            DeepLink.ACTION_RESUME -> DeepLink.lastPlayed(context)?.let { playGame(it) }
            DeepLink.ACTION_OPEN -> picker.launch(arrayOf("*/*"))
            DeepLink.ACTION_LIBRARY -> { /* idle screen already shows the library */ }
        }
        host.deepLinkState.value = null
    }

    // (Re-)identify the loaded game to RA whenever the ROM changes (keyed by SHA).
    // A no-op until logged in; the login-edge handler in the loop re-issues it then.
    LaunchedEffect(emulator.romSha) {
        raGameLoaded = false
        raIdentifyGame()
    }

    // Debug-only convenience: auto-load a ROM pushed to the app's external files
    // dir (`/sdcard/Android/data/<pkg>/files/autoload.nes`) so the render path
    // can be verified on-device without driving the SAF picker by hand. Never
    // shipped (BuildConfig.DEBUG-gated); release boots straight to the picker.
    LaunchedEffect(Unit) {
        if (BuildConfig.DEBUG && emulator.controller == null) {
            val auto = java.io.File(context.getExternalFilesDir(null), "autoload.nes")
            if (auto.exists()) {
                openRom(null, name = { "autoload" }, read = { auto.readBytes() }, errPrefix = "Autoload failed")
            }
        }
    }

    // v1.8.8 "Atlas" (Workstream K): predictive back. Under targetSdk 36 on Android
    // 16, Activity.onBackPressed is no longer called, so every dismissable surface is
    // closed through OnBackPressedDispatcher via Compose BackHandler. The Compose
    // Dialog / ModalBottomSheet surfaces (Settings/States/About/Controllers/Netplay/
    // Onboarding) wire their own back-to-dismiss internally; these handlers cover the
    // custom (non-dialog) overlays the in-app menu opens. Ordering: Compose dispatches
    // to the most-recently-composed enabled handler first, so the menu bar closes
    // before any "exit app" fallthrough. We intentionally do NOT consume back when
    // nothing is open, so the system performs the default (predictive) exit.
    // v3.8.4: but one that ends the game asks first if the game is not saved. Before the menu's
    // handler, which so comes first. The intent is the task's, as for the system: the activity's
    // own is that of the last tile or widget (`onNewIntent`).
    val fromLauncher = remember {
        val tasks = runCatching { context.getSystemService(android.app.ActivityManager::class.java)?.appTasks }.getOrNull()
        tasks?.firstOrNull()?.taskInfo?.baseIntent?.let {
            it.action == Intent.ACTION_MAIN && it.hasCategory(Intent.CATEGORY_LAUNCHER)
        } == true
    }
    BackHandler(
        enabled = romLoaded && backEndsTheGame(
            Build.VERSION.SDK_INT,
            isRoot = activity?.isTaskRoot == true,
            fromLauncher = fromLauncher,
        ),
    ) {
        leaveGame { activity?.finish() }
    }
    BackHandler(enabled = controlsVisible) {
        controlsVisible = false
        menuWantsFocus = false
        focusManager.clearFocus()
    }

    // v1.8.8 "Atlas" (Workstream A): expanded-width adaptive two-pane. On a tablet,
    // the Z Fold inner display, or a resized desktop/ChromeOS window (width >= 840 dp)
    // a persistent library rail is shown beside the player so the extra horizontal
    // space is used — tap a recent ROM in the rail to load it without opening a menu.
    // Compact/medium widths keep the single-pane phone layout. This is a solid first
    // version of the list-detail pane; not done (v3.7.0 MOB-08: an expanded-window
    // layout verifiable only on a foldable / tablet, docs/android.md): grow the rail into the full
    // box-art library grid (favorites / folders / search) via NavigableListDetailPaneScaffold.
    // v1.8.8 "Atlas" (Workstream C): the shared box-art library content, used as the
    // expanded-width list pane (below) and the compact idle screen (when no ROM is
    // loaded). The same handlers drive both so a phone and a tablet behave identically.
    val libraryContent: @Composable (Modifier) -> Unit = { mod ->
        LibraryScreen(
            entries = libraryEntries,
            folders = libraryFolders,
            selectedFolder = libFolder,
            favoritesOnly = libFavoritesOnly,
            query = libQuery,
            sort = librarySort,
            onOpen = { picker.launch(arrayOf("*/*")) },
            onImportFolder = { treeImporter.launch(null) },
            onSelectFolder = { folder, favs -> libFolder = folder; libFavoritesOnly = favs },
            onQueryChange = { libQuery = it },
            onSortChange = { librarySort = it },
            onPlay = { playGame(it) },
            onToggleFavorite = {
                GameLibrary.setFavorite(context, it.sha, !it.favorite)
                libraryVersion++
            },
            onSetBoxArt = { findBoxArt(it) },
            onMoveToFolder = { folderTarget = it },
            onRemove = {
                GameLibrary.remove(context, it.sha)
                libraryVersion++
            },
            modifier = mod,
        )
    }

    Row(modifier = Modifier.fillMaxSize()) {
        if (isExpandedWidth) {
            libraryContent(
                Modifier
                    .fillMaxHeight()
                    .width(340.dp)
                    .windowInsetsPadding(WindowInsets.safeDrawing),
            )
        }
    Column(
        modifier = Modifier
            .fillMaxHeight()
            .weight(1f),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        // The NES image takes the remaining vertical space and letterboxes
        // (ContentScale.Fit) — driving height from width would overflow on a
        // wide/foldable display and push the controls off-screen.
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .weight(1f)
                .background(Color.Black)
                // v1.8.8 "Atlas" (Workstream H): publish the gameplay-image bounds in
                // window coordinates so enter-PiP can crop the shrink animation from
                // the picture (sourceRectHint), not the whole window.
                .onGloballyPositioned { coords ->
                    val b = coords.boundsInWindow()
                    host?.setGameplayBounds(
                        android.graphics.Rect(
                            b.left.toInt(), b.top.toInt(), b.right.toInt(), b.bottom.toInt(),
                        ),
                    )
                },
            contentAlignment = Alignment.Center,
        ) {
            // GPU SurfaceView render path (opt-in, v1.8.4). Mounted continuously and
            // draws each submitted frame on the GPU (black until the first frame).
            // GPU path is bypassed while an HD-pack is active (its output is upscaled,
            // but the GPU texture is fixed 256x240 — HD goes through the Bitmap path).
            // During netplay the frame is presented via the Bitmap path (the loop reads
            // the non-advancing index framebuffer into ARGB), so the GPU SurfaceView is
            // bypassed too — same as the HD-pack path.
            if (gpuSurface != null && !gpuFailed && !hdActive && !npActive && romLoaded) {
                androidx.compose.ui.viewinterop.AndroidView(
                    factory = { gpuSurface },
                    modifier = Modifier.fillMaxSize(),
                )
            }
            // v2.7.4 (frontend audit AND-02): read the per-frame bitmap inside its
            // own restart scope. `frame` changes every emulated frame, and this Box
            // sits in an inline Row -> Column -> Box chain, so reading it here
            // invalidated the whole of EmulatorScreen 60 times a second. Only this
            // lambda re-runs now.
            FrameScope {
                val current = frame
                if ((gpuSurface == null || gpuFailed || hdActive || npActive) && current != null) {
                    // Crisp 8:7 PAR on the Bitmap path: the source bitmap is 256x240
                    // (1:1), so constrain the Image to the NES 8:7 display aspect and
                    // centre it — height-bounded + letterboxed on a wide (unfolded) inner
                    // screen, not stretched. The GPU SurfaceView path already applies this
                    // PAR letterbox internally (gfx.rs), so it is NOT wrapped here (no
                    // double-apply). HD-pack frames carry their own aspect (the upscaled
                    // bitmap), so they keep fillMaxSize + ContentScale.Fit instead.
                    val nesAspect = if (hdActive) {
                        Modifier.fillMaxSize()
                    } else {
                        Modifier
                            .aspectRatio(8f / 7f, matchHeightConstraintsFirst = true)
                            .align(Alignment.Center)
                    }
                    Image(
                        bitmap = current,
                        contentDescription = stringResource(R.string.cd_nes_screen),
                        modifier = nesAspect
                            .onSizeChanged { screenSize = it }
                            .then(
                                if (videoFiltersSupported && settings.filter != VideoFilter.None && screenSize.width > 0) {
                                    Modifier.graphicsLayer {
                                        renderEffect = buildRenderEffect(
                                            settings.filter,
                                            screenSize.width.toFloat(),
                                            screenSize.height.toFloat(),
                                        )
                                    }
                                } else {
                                    Modifier
                                },
                            ),
                        contentScale = ContentScale.Fit,
                        // Nearest-neighbour: preserve the crisp pixel grid.
                        filterQuality = FilterQuality.None,
                    )
                }
            }
            // RetroAchievements toast HUD (v1.8.6) — unlock + login/server messages.
            // Text-only cards (no badge images); error toasts tint red. They clear
            // when the next poll returns an empty queue.
            if (raToasts.isNotEmpty()) {
                Column(
                    modifier = Modifier
                        .align(Alignment.TopEnd)
                        .padding(8.dp),
                    horizontalAlignment = Alignment.End,
                    verticalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    raToasts.forEach { toast ->
                        Column(
                            modifier = Modifier
                                .background(if (toast.isError) Color(0xD0701010) else Color(0xC0102030))
                                .padding(horizontal = 8.dp, vertical = 6.dp),
                        ) {
                            Text(
                                toast.title,
                                color = if (toast.isError) Color(0xFFFFCDD2) else Color.White,
                                fontSize = 12.sp,
                                fontWeight = androidx.compose.ui.text.font.FontWeight.Bold,
                            )
                            if (toast.detail.isNotEmpty()) {
                                Text(toast.detail, color = Color(0xFFCFD8DC), fontSize = 10.sp)
                            }
                        }
                    }
                }
            }
            // Netplay status overlay (v1.8.6) — a compact "connecting / synced f=… "
            // line while a LAN session is active. Reuses the RA/Lua overlay pattern.
            npStatus?.takeIf { npActive && it.phase != uniffi.rustynes_mobile.NpPhase.IDLE }?.let { s ->
                val line = when (s.phase) {
                    uniffi.rustynes_mobile.NpPhase.NEGOTIATING, uniffi.rustynes_mobile.NpPhase.CONNECTING ->
                        "Netplay: ${s.detail.ifEmpty { "connecting" }}…"
                    uniffi.rustynes_mobile.NpPhase.IN_GAME ->
                        "Netplay: synced f=${s.currentFrame}" +
                            (s.pingMs?.let { " ping=${it}ms" } ?: "") +
                            (if (s.stalled) " (stall)" else "")
                    uniffi.rustynes_mobile.NpPhase.ERROR ->
                        "Netplay: ${s.message.ifEmpty { "disconnected" }}"
                    uniffi.rustynes_mobile.NpPhase.IDLE -> ""
                }
                Text(
                    line,
                    color = if (s.phase == uniffi.rustynes_mobile.NpPhase.ERROR || s.desync) {
                        Color(0xFFEF9A9A)
                    } else {
                        Color(0xFF80D8FF)
                    },
                    fontSize = 11.sp,
                    modifier = Modifier
                        .align(Alignment.BottomStart)
                        .padding(8.dp)
                        .background(Color(0xC0000000))
                        .padding(horizontal = 6.dp, vertical = 4.dp),
                )
            }
            // Lua script log overlay (v1.8.6) — the script's print/log output.
            if (scriptLoaded && scriptLog.isNotEmpty()) {
                Text(
                    scriptLog,
                    color = Color(0xFF7CFC00),
                    fontSize = 10.sp,
                    modifier = Modifier
                        .align(Alignment.TopStart)
                        .padding(8.dp)
                        .background(Color(0xC0000000))
                        .padding(horizontal = 6.dp, vertical = 4.dp),
                )
            }
            if (!hasFrame) {
                // Idle screen. On a compact / medium-width window (phone, folded cover
                // screen) show the full box-art library grid here (v1.8.8 WS C). On an
                // expanded-width window the library already lives in the persistent side
                // pane, so the player area just shows the status line. Inset-padded so
                // nothing tucks under the system bars (visible on the idle screen).
                if (isExpandedWidth) {
                    // i18n (MOB-08, PARTIAL at v3.7.0): `status` is a dynamic,
                    // frequently-reassigned string (load results, error messages);
                    // v3.7.0's own lines are resources, the older literals a separate sweep.
                    Text(
                        status,
                        color = Color.White,
                        modifier = Modifier.safeDrawingPadding().padding(16.dp),
                    )
                } else {
                    libraryContent(
                        Modifier
                            .fillMaxSize()
                            .safeDrawingPadding(),
                    )
                }
            }
            // Folder batch-import progress banner (v1.8.8 WS C).
            importProgress?.let { (done, total) ->
                ImportProgressBanner(
                    done,
                    total,
                    modifier = Modifier.align(Alignment.BottomCenter).padding(12.dp),
                )
            }
            // Not in picture-in-picture, where nobody could read it: it waits.
            if (!inPip) {
                NoticeCard(emulator.notices, emulator.romSha, Modifier.align(Alignment.TopCenter))
            }
            // While casting, a small banner over the (still-mirrored) phone picture.
            if (castManager.casting) {
                Text(
                    stringResource(R.string.casting_to, castManager.displayName ?: "TV"),
                    color = Color(0xFF80D8FF),
                    modifier = Modifier.align(Alignment.TopCenter).padding(8.dp),
                )
            }
        }

        // Control bar: open / states / reset / pause / fast-forward / settings.
        // Hidden until the controller's "RustyNES" pill is first tapped (it
        // toggles thereafter). Horizontally scrollable so all controls reach on a
        // narrow cover screen.
        var paused by remember { mutableStateOf(false) }
        var turbo by remember { mutableStateOf(false) }
        // `controlsVisible` is hoisted to EmulatorScreen scope (v1.8.7, #41) so the
        // pad's Guide/chord can open the same menu the touch "MENU pill" toggles.
        // Close the current ROM: persist RA progress, unload, and return to the idle
        // screen (Open button + recent-ROMs list). Mirrors the desktop close_rom.
        fun endRom() {
            // v2.7.4 (AND-09): the final battery write before the controller goes. v3.8.3:
            // and its state, so that the game goes on from here and not from an earlier
            // time the app was in the background.
            emulator.gate.holding {
                // Here and not before (v3.8.4): the game ran on meanwhile.
                emulator.session?.saves?.ending()
                raSaveProgress()
                emulator.keepState(context)
                emulator.releaseSaves(context)
                emulator.session = null
                emulator.battery = null
                // Nor does the loop run another frame of it.
                val ctrl = emulator.controller
                emulator.controller = null
                if (settings.raEnabled) runCatching { ctrl?.raUnloadGame() }
            }
            cloudChoice = null
            cloudConflict?.let {
                host?.cloudSave?.leaveConflict(it.conflict)
                cloudConflict = null
            }
            emulator.romSha = null
            emulator.romBytes = null
            raGameLoaded = false
            frame = null
            romLoaded = false
            paused = false
            emulator.paused = false
            // v1.8.8 "Atlas" (Workstream F): discard any in-progress clip + the last
            // captured frame so a closed ROM leaves nothing to capture/encode.
            capture.clip?.clear()
            capture.clip = null
            capture.latestFrame = null
            recording = false
            status = "No ROM loaded"
            // v1.8.8 "Atlas" (Workstream L): closing a ROM is a natural "finished a
            // satisfying session" moment — request the in-app review flow. The Play API
            // enforces its own quota (so this no-ops most of the time, with no CTA) and
            // no-ops entirely on a sideloaded / non-Play install.
            host?.requestInAppReview()
        }
        // v1.8.8 "Atlas" (Workstream H): in the small PiP window, show only the
        // gameplay picture — the control bar is hidden (and the on-screen pad below).
        if (controlsVisible && !inPip) {
            Row(
            // focusGroup so the d-pad can move between entries when the menu is
            // opened via the pad's Guide button / Start+Select chord (v1.8.7, #41).
            // The Buttons are focusable by default; the first carries a FocusRequester
            // that a LaunchedEffect requests so focus lands here on a pad-open.
            modifier = Modifier
                .fillMaxWidth()
                // v1.8.8 "Atlas" (Workstream K): edge-to-edge is enforced at SDK 35+,
                // so pad the control bar in from the system bars / display cutout — the
                // gameplay Box above stays full-bleed, but the controls never sit under
                // a transient status/nav bar, a cutout, or the large-screen taskbar.
                .windowInsetsPadding(WindowInsets.safeDrawing)
                .horizontalScroll(rememberScrollState())
                .focusGroup()
                .padding(horizontal = 8.dp, vertical = 4.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            // Open a ROM, or Close the running one (toggles on whether one is loaded).
            if (romLoaded) {
                Button(
                    onClick = { leaveGame(::endRom) },
                    modifier = Modifier.focusRequester(menuFocusRequester),
                ) { Text(stringResource(R.string.action_close)) }
            } else {
                Button(
                    onClick = { picker.launch(arrayOf("*/*")) },
                    modifier = Modifier.focusRequester(menuFocusRequester),
                ) { Text(stringResource(R.string.action_open)) }
            }
            OutlinedButton(onClick = { showStates = true }) { Text(stringResource(R.string.action_states)) }
            OutlinedButton(onClick = { emulator.controller?.reset() }) { Text(stringResource(R.string.action_reset)) }
            // v3.8.4: what the game's own messages ask for, and what brings the player's save
            // back after a movie or a match. The bridge does nothing while one of those runs.
            OutlinedButton(onClick = {
                val ctrl = emulator.controller
                when {
                    ctrl == null -> Unit
                    ctrl.npIsActive() || ctrl.movieIsPlaying() || ctrl.movieIsRecording() ->
                        say(NoticeKind.FAILED, context.getString(R.string.notice_power_cycle_later))
                    else -> scope.launch { withContext(Dispatchers.Default) { ctrl.powerCycle() } }
                }
            }) { Text(stringResource(R.string.action_power_cycle)) }
            // v2.9.7 "Tandem" (plan items 6 and 7): the FDS disk side, the NSF track, and
            // a Vs. cabinet's screen and coin -- shown only for the image that has them.
            val media = remember(mediaTick, romLoaded) {
                emulator.controller?.let { c ->
                    MediaControls(
                        diskSides = c.diskSideCount().toInt(),
                        diskSide = c.insertedDiskSide()?.toInt(),
                        songs = c.nsfSongCount().toInt(),
                        song = c.nsfCurrentSong().toInt(),
                        dual = c.isDualSystem(),
                        vs = c.info().isVsSystem,
                    )
                }
            }
            if (media != null && media.diskSides > 0) {
                // Next side, wrapping; from ejected, side A. A game's "insert side B"
                // prompt is answered here.
                OutlinedButton(onClick = {
                    val next = media.diskSide?.let { (it + 1) % media.diskSides } ?: 0
                    // v3.5.0: the bridge refuses a swap during netplay or movie
                    // playback (it would desync the session); say why.
                    try {
                        emulator.controller?.setDiskSide(next.toUInt())
                    } catch (e: MobileException) {
                        say(NoticeKind.FAILED, e.message.orEmpty())
                    }
                    mediaTick++
                }) {
                    Text(
                        stringResource(
                            R.string.action_disk_side,
                            media.diskSide?.let { ('A' + it).toString() } ?: "-",
                        ),
                    )
                }
            }
            if (media != null && media.songs > 0) {
                OutlinedButton(onClick = {
                    emulator.controller?.nsfSetSong(((media.song + media.songs - 1) % media.songs).toUInt())
                    mediaTick++
                }) { Text("<") }
                OutlinedButton(onClick = {
                    emulator.controller?.nsfSetSong(((media.song + 1) % media.songs).toUInt())
                    mediaTick++
                }) { Text(stringResource(R.string.action_nsf_track, media.song + 1, media.songs)) }
            }
            if (media != null && media.dual) {
                OutlinedButton(onClick = {
                    emulator.showSubScreen = !emulator.showSubScreen
                    mediaTick++
                }) {
                    Text(
                        stringResource(
                            if (emulator.showSubScreen) R.string.action_screen_right else R.string.action_screen_left,
                        ),
                    )
                }
            }
            if (media != null && (media.vs || media.dual)) {
                // The coin goes to the screen on show: on a cabinet, acceptors
                // 0/1 are the main (left) console's and 2/3 the sub's. A single
                // Vs. console always uses 0. (Copilot on #577, for iOS.)
                OutlinedButton(onClick = {
                    emulator.insertCoin()?.let {
                        say(NoticeKind.FAILED, it)
                    }
                }) {
                    Text(stringResource(R.string.action_insert_coin))
                }
            }
            OutlinedButton(onClick = {
                paused = !paused
                emulator.paused = paused
            }) { Text(stringResource(if (paused) R.string.action_resume else R.string.action_pause)) }
            // Fast-forward — disabled during netplay (rollback owns pacing). The ">>"
            // glyph is a universal fast-forward symbol, not a translatable word.
            OutlinedButton(
                onClick = {
                    turbo = !turbo
                    emulator.turbo = turbo
                },
                enabled = !npActive,
            ) { Text(if (turbo) ">> On" else ">>") }
            // v1.8.8 "Atlas" (Workstream F): screenshot + gameplay-clip capture.
            // Both gated to a running ROM and to API 29+ (scoped MediaStore). The
            // screenshot grabs the current frame; Record toggles a rolling MP4 clip.
            if (romLoaded && Capture.supported) {
                OutlinedButton(onClick = { takeScreenshot() }) {
                    Text(stringResource(R.string.action_screenshot))
                }
                OutlinedButton(onClick = { toggleRecording() }) {
                    Text(
                        stringResource(
                            if (recording) R.string.action_stop_record else R.string.action_record,
                        ),
                    )
                }
            }
            // v1.8.8 "Atlas" (Workstream H): enter Picture-in-Picture — gameplay keeps
            // running in a floating window. API 26+; shown only with a ROM loaded.
            if (romLoaded && Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                OutlinedButton(onClick = {
                    controlsVisible = false
                    host?.enterPip()
                }) { Text(stringResource(R.string.action_pip)) }
            }
            OutlinedButton(onClick = { showSettings = true }) { Text(stringResource(R.string.action_settings)) }
            // Hardware controllers (v1.8.7): port assignment, remapping, autofire.
            OutlinedButton(onClick = { showControllers = true }) { Text(stringResource(R.string.action_controllers)) }
            // Direct-IP / LAN netplay (v1.8.6). Ungated (not a paid feature here).
            OutlinedButton(onClick = { showNetplay = true }) {
                Text(stringResource(if (npActive) R.string.action_netplay_active else R.string.action_netplay))
            }
            OutlinedButton(onClick = { showAbout = true }) { Text(stringResource(R.string.action_about)) }
            // Cast gameplay to a connected TV/external display (only when present).
            if (castManager.available) {
                OutlinedButton(onClick = { castManager.toggle() }) {
                    Text(stringResource(if (castManager.casting) R.string.action_stop_cast else R.string.action_cast_to_tv))
                }
            }
            // Experimental Chromecast (CAF) spectator mirror (v1.8.7, #38). Only
            // compiled in / shown when the default-off flag is set. The standard CAF
            // MediaRouteButton handles device discovery + the chooser/controller
            // dialog; once a session connects, the emulation loop streams ~20-30fps
            // frames to the custom Web Receiver. Label clarifies it's a spectator view.
            if (BuildConfig.CHROMECAST_ENABLED) {
                Text(
                    if (chromecast.isCasting) "Casting…" else "Cast to TV (spectator ~20-30fps):",
                    color = Color.Gray,
                )
                // v2.0.1 (ADR 0025): build the CAF MediaRouteButton via the flavor
                // `ChromecastSender` façade (real button in `play`, a blank inert View
                // in `foss`) so this shared src/main file links no `androidx.mediarouter`
                // / `com.google.android.gms.cast.*` and compiles in the FOSS flavor.
                androidx.compose.ui.viewinterop.AndroidView(
                    factory = { ctx -> chromecast.mediaRouteButton(ctx) },
                )
            }
            }
        } // end control bar (toggled by the RustyNES pill)

        // The multi-touch virtual NES controller, sized to the NES-001 aspect
        // (123:53, the real NES-004 proportions). Its width is `controllerScale`
        // (0.25–1.1×) of the available width, centered, so it rescales for the
        // active display AND the user's preference; >1 overruns the screen edges
        // by design. Its hit regions remap in lockstep (art + regions both derive
        // from the measured size). The host Box reserves the LARGEST (110%)
        // controller height, so changing the size never reflows/shifts the
        // gameplay view above it (item 7).
        //
        // Controller-aware UI (v1.8.7, #41): when a hardware pad is connected (and
        // auto-hide is on) the whole reserved block collapses, so its height frees up
        // and the gameplay Box above (which has weight(1f)) grows to fill it — the
        // game maximizes, especially on the unfolded inner screen. The pad's
        // Guide/chord still reaches the menu, and the touch "MENU pill" path is
        // unaffected when the controller is shown. Disconnect restores it declaratively.
        if (!controlsHidden && !inPip) {
            BoxWithConstraints(
                // v1.8.8 "Atlas" (Workstream K): keep the on-screen pad's bottom row
                // clear of the gesture-nav bar / cutout under edge-to-edge. Only the
                // safeDrawing insets are consumed (left/right/bottom) so the pad sits
                // fully in the safe area; the gameplay Box above remains full-bleed.
                modifier = Modifier
                    .fillMaxWidth()
                    .windowInsetsPadding(WindowInsets.safeDrawing),
            ) {
                val mw = maxWidth // capture: not visible inside the inner BoxScope
                val reserved = mw * 1.1f * 53f / 123f
                Box(
                    modifier = Modifier.fillMaxWidth().height(reserved),
                    contentAlignment = Alignment.Center,
                ) {
                    VirtualController(
                        emulator,
                        settings.hapticLevel,
                        { controlsVisible = !controlsVisible },
                        Modifier
                            .width(mw * settings.controllerScale(screenMode))
                            .aspectRatio(123f / 53f)
                            .alpha(settings.controllerOpacity(screenMode)),
                    )
                }
            }
        }
    } // end emulator Column
    } // end adaptive Row (the expanded-width library rail + the player column)

    // Settings + save-state manager sheets (v1.8.3).
    if (showSettings) {
        SettingsSheet(
            settings,
            screenMode,
            onLoadPalette = { palettePicker.launch(arrayOf("*/*")) },
            onClearPalette = {
                openGame()?.let {
                    it.clearPalette()
                    say(NoticeKind.DONE, "Palette reset to default")
                }
            },
            onMovieRecord = {
                val ctrl = emulator.controller
                ctrl?.movieRecordFromPowerOn()
                if (ctrl?.movieIsRecording() == true) movieExport.forget()
                // v3.8.3: the bridge does not record a cabinet or a netplay session.
                when {
                    ctrl == null -> say(NoticeKind.FAILED, "Open a ROM first, then record")
                    ctrl.movieIsRecording() -> say(NoticeKind.DONE, "Recording movie from power-on")
                    else -> say(NoticeKind.FAILED, "This game cannot be recorded now")
                }
            },
            onMoviePlay = { moviePicker.launch(arrayOf("*/*")) },
            onMovieSave = {
                if (movieExport.hasMovie(emulator.controller?.movieIsRecording() == true)) {
                    movieSaver.launch("movie.rnm")
                } else {
                    say(NoticeKind.FAILED, "No movie to save")
                }
            },
            onMovieStop = {
                openGame()?.let { ctrl ->
                    // A recording thrown away, and not a playback that ends (as on iOS).
                    if (ctrl.movieIsRecording()) movieExport.forget()
                    ctrl.movieStop()
                    say(NoticeKind.DONE, "Movie stopped")
                }
            },
            onLoadHdpack = { hdpackPicker.launch(arrayOf("*/*")) },
            onUnloadHdpack = {
                val ctrl = openGame()
                ctrl?.unloadHdpack()
                hdActive = false
                hd.bitmap = null
                if (ctrl != null) say(NoticeKind.DONE, "HD-pack unloaded")
            },
            onLoadScript = { scriptPicker.launch(arrayOf("*/*")) },
            onUnloadScript = {
                val ctrl = openGame()
                ctrl?.unloadScript()
                scriptLoaded = false
                scriptLog = ""
                if (ctrl != null) say(NoticeKind.DONE, "Script unloaded")
            },
            raStatus = raStatus,
            raUser = raUserName,
            onRaLogin = { user, pass ->
                // Off-thread, like the SAF loads: init the session at the current
                // hardcore setting and fire the async password login. Status/toasts
                // are polled in the emulation loop; on the LOGGED_IN edge the token
                // is persisted and the loaded game is identified.
                settings.raUsername = user
                val requested = settings.raHardcore
                scope.launch {
                    // `null` = no controller yet; otherwise the live mode (null
                    // if even reading it back failed) and whether the login
                    // started. The settings and status are written after the IO
                    // block, on the main context (v3.4.0 review).
                    val outcome = withContext(Dispatchers.IO) {
                        val ctrl = emulator.controller ?: return@withContext null
                        // v3.4.0 — show the mode the session runs in (see
                        // the auto-login above). Init and login are caught
                        // separately, so a login exception keeps the mode.
                        val mode = runCatching { ctrl.raInit(requested) }
                            .recoverCatching { ctrl.raHardcore() }
                            .getOrNull()
                        val started = mode != null &&
                            runCatching { ctrl.raLoginPassword(user, pass) }.isSuccess
                        mode to started
                    }
                    if (outcome == null) {
                        raStatus = "Open a ROM first, then log in"
                    } else {
                        val (live, started) = outcome
                        if (live != null && live != settings.raHardcore) settings.raHardcore = live
                        raStatus = if (started) "Logging in…" else "Login failed to start"
                    }
                }
            },
            onRaLogout = {
                scope.launch {
                    withContext(Dispatchers.IO) { runCatching { emulator.controller?.raLogout() } }
                    settings.raToken = ""
                    raUserName = null
                    raStatus = "Logged out"
                }
            },
            raEnabled = settings.raEnabled,
            onRaEnabledChange = { on ->
                settings.raEnabled = on
                if (on) {
                    val requested = settings.raHardcore
                    scope.launch {
                        // v3.4.0 — show the mode the session runs in; written on
                        // the main context, not inside the IO block.
                        val live = withContext(Dispatchers.IO) {
                            val ctrl = emulator.controller ?: return@withContext null
                            runCatching { ctrl.raInit(requested) }
                                .recoverCatching { ctrl.raHardcore() }
                                .getOrNull()
                        }
                        if (live != null && live != settings.raHardcore) {
                            settings.raHardcore = live
                        }
                        // v3.8.4: the login that was kept when it was switched off.
                        val ctrl = emulator.controller
                        if (ctrl != null && AutoResume.savedLogin(true, settings.raToken, settings.raUsername)) {
                            withContext(Dispatchers.IO) {
                                startSavedLogin(ctrl, settings.raUsername, settings.raToken, settings.raHardcore) {
                                    android.util.Log.w("RustyNES", "the saved login was not tried", it)
                                }
                            }
                        }
                    }
                } else {
                    // v3.8.4: off is off for the game that runs too. Its session went on, and
                    // hardcore with it. The saved login stays for when it is switched on again.
                    raSaveProgress(evenIfOff = true)
                    scope.launch {
                        withContext(Dispatchers.IO) { runCatching { emulator.controller?.raLogout() } }
                        raGameLoaded = false
                        raWasLoggedIn = false
                        raWaits = null
                        raUserName = null
                        raToasts = emptyList()
                        raStatus = ""
                    }
                }
            },
            raHardcore = settings.raHardcore,
            onRaHardcoreChange = { hc ->
                settings.raHardcore = hc
                scope.launch {
                    // v3.4.0 — the bridge refuses switching hardcore ON while a
                    // movie or netplay session owns the timeline (the reset RA
                    // requires would break it) and returns the mode the session
                    // actually runs in. Put the toggle back when it differs, so
                    // the UI never claims hardcore while achievements are casual.
                    // A missing controller is no mismatch: no session exists, and
                    // the next `raInit` applies the stored value. A bridge failure
                    // (UniFFI surfaces an internal panic as an exception, which may
                    // leave state partly updated) is reconciled by reading the live
                    // mode back, not by restoring the previous value (v3.4.0 review).
                    val live = withContext(Dispatchers.IO) {
                        val ctrl = emulator.controller ?: return@withContext null
                        runCatching { ctrl.raSetHardcore(hc) }
                            .recoverCatching { ctrl.raHardcore() }
                            .getOrNull()
                    }
                    if (live != null && live != hc) {
                        settings.raHardcore = live
                        raStatus = "Stop the movie or netplay session before enabling hardcore"
                    }
                }
            },
            // Play Games cloud saves (Workstreams D+E) — DISTINCT from RA above. Only
            // surfaced when the Play Games build is active (BuildConfig.PGS_ENABLED).
            pgsSignedIn = host?.playGames?.isSignedIn == true,
            cloudSavesEnabled = settings.cloudSavesEnabled,
            onCloudSavesChange = { settings.cloudSavesEnabled = it },
            onPgsSignIn = { host?.playGames?.ensureSignedIn() },
            // v1.8.8 "Atlas" (Workstream B): apply the picked UI language immediately.
            // setApplicationLocales recreates the Activity so the new locale's resources
            // load; AppCompat persists the choice (and our AppSettings mirror is the
            // source of truth, re-asserted in onCreate). System (empty tag) clears the
            // override and follows the per-app / system language.
            onLanguageChange = { lang ->
                val locales = if (lang.tag.isEmpty()) {
                    LocaleListCompat.getEmptyLocaleList()
                } else {
                    LocaleListCompat.forLanguageTags(lang.tag)
                }
                // That ends the running game too (v3.8.4). Refused, it comes at the next start.
                leaveGame { AppCompatDelegate.setApplicationLocales(locales) }
            },
            // v3.7.0 (D24 row 3, `T-MOBILE-GAME-CORRECTIONS`).
            eqFrequencies = remember { runCatching { equalizerBandFrequencies() }.getOrDefault(emptyList()) },
            onEqChange = { g -> emulator.controller?.let { c -> runCatching { c.setEqualizerGains(g.toList()) } } },
            onGameCorrectionsChange = { on ->
                emulator.controller?.let { c -> runCatching { c.setGameCorrectionsEnabled(on) } }
            },
            gameCorrectionListed = runCatching { emulator.controller?.gameCorrectionListed() }.getOrNull() == true,
            // v3.8.2 (`T-MOBILE-CHIP-REVISIONS`).
            onChipRevisionsChange = { emulator.controller?.let { applyChipRevisions(it, settings) } },
            // v3.8.2 (`T-MIRRORING-SETTING-HOSTS`): this game's own switch.
            fourScreens = runCatching {
                emulator.controller?.takeIf { it.fourScreensAvailable() }?.fourScreens()
            }.getOrNull(),
            onFourScreensChange = { on ->
                val applied = emulator.controller?.let { c -> runCatching { c.setFourScreens(on) }.getOrNull() } == true
                emulator.romSha?.takeIf { applied && it.isNotEmpty() }?.let { sha ->
                    val game = emulator.noticeGame
                    // In the order of the taps, and to the end though the screen closes.
                    scope.launch(start = CoroutineStart.UNDISPATCHED) {
                        val kept = withContext(NonCancellable + GameConfig.storing) {
                            GameConfig.setFourScreens(context, sha, on)
                        }
                        if (!kept) {
                            say(NoticeKind.FAILED, context.getString(R.string.settings_four_screens_not_kept), game)
                        }
                    }
                }
                applied
            },
            onOpenCheats = {
                showSettings = false
                showCheats = true
            },
            onDismiss = { showSettings = false },
        )
    }
    // v3.7.0 (D24 row 3) — the Game Genie sheet: the database's codes for this game
    // and a typed code, each persisted per game (CheatStore).
    if (showCheats) {
        CheatsSheet(
            controller = emulator.controller,
            romSha = emulator.romSha,
            onStatus = { kind, text -> say(kind, text) },
            onDismiss = { showCheats = false },
        )
    }
    if (showStates) {
        StatesSheet(
            context, emulator.romSha, emulator,
            onStatus = { kind, text, game -> say(kind, text, game) },
            // v3.7.0 (MOB-08): the live frame for the slot thumbnail (packing a
            // deferred GPU-path frame first).
            currentFrame = {
                capture.refreshLatest?.invoke()
                capture.latestFrame?.takeIf { it.width == NES_WIDTH && it.height == NES_HEIGHT }?.let { b ->
                    IntArray(NES_WIDTH * NES_HEIGHT).also { b.getPixels(it, 0, NES_WIDTH, 0, 0, NES_WIDTH, NES_HEIGHT) }
                }
            },
            onSlotSaved = {
                // v1.8.8 "Atlas" (Workstream E): "first save-state" PGS achievement
                // (idempotent; no-op behind the default-off gate). DISTINCT from RA.
                host?.playGames?.unlock(PgsIds.ACH_FIRST_SAVE_STATE)
            },
            onDismiss = { showStates = false },
        )
    }
    // v1.8.8 "Atlas" (Workstream L): a FLEXIBLE in-app update finished downloading —
    // offer a "Restart to install" prompt (the user chose when; flexible never forces).
    if (host?.updateReadyState?.value == true) {
        androidx.compose.material3.AlertDialog(
            onDismissRequest = { host.updateReadyState.value = false },
            title = { Text(stringResource(R.string.update_ready_title)) },
            text = { Text(stringResource(R.string.update_ready_body)) },
            confirmButton = {
                androidx.compose.material3.TextButton(onClick = {
                    host.updateReadyState.value = false
                    leaveGame { host.completeFlexibleUpdate() }
                }) { Text(stringResource(R.string.update_ready_restart)) }
            },
            dismissButton = {
                androidx.compose.material3.TextButton(onClick = {
                    host.updateReadyState.value = false
                }) { Text(stringResource(R.string.about_close)) }
            },
        )
    }

    // v3.8.4: the running game is not saved, and the player was about to end it.
    emulator.leaving.question?.let { unsaved ->
        androidx.compose.material3.AlertDialog(
            onDismissRequest = { emulator.leaving.settle() },
            title = { Text("RustyNES") },
            text = { Text(unsaved.why + " " + stringResource(R.string.unsaved_body)) },
            confirmButton = {
                androidx.compose.material3.TextButton(onClick = { emulator.leaving.lose() }) {
                    Text(stringResource(R.string.unsaved_lose), color = MaterialTheme.colorScheme.error)
                }
            },
            dismissButton = {
                androidx.compose.material3.TextButton(onClick = { emulator.leaving.settle() }) {
                    Text(stringResource(R.string.unsaved_stay))
                }
            },
        )
    }

    // v1.8.8 "Atlas" (Workstream D): the cloud-save conflict picker. Surfaced when a
    // Snapshot open/push diverged between this device and the cloud; the user picks
    // which copy to keep (last-write-wins is the auto path; this is the manual
    // fallback). A 3-way merge does not apply to a binary save state (MOB-08).
    // The player has chosen the cloud's [copy]. If another game is just being opened, the
    // choice cannot be carried out; should that game not open, the question is there again.
    fun takeChosen(session: GameSession, copy: ByteArray) {
        // Not the game that runs by now: the cloud's answer may be late.
        val game = session.saves.game
        scope.launch {
            val answer = takeCloudCopy(emulator, session, copy)
            answer?.notice?.let { say(NoticeKind.FAILED, context.getString(it), game) }
            val open = emulator.session === session && session.cloud.state == CloudState.HELD
            if (answer == null && open) cloudChoice = session to copy
        }
    }
    cloudConflict?.let { question ->
        val (session, conflict) = question
        var askedAgain = false
        // Two copies again, one of which nobody has seen: a new question.
        val another: (SaveConflict) -> Unit = { next ->
            askedAgain = true
            if (emulator.session === session) {
                askConflict(CloudQuestion(session, next))
            } else {
                host?.cloudSave?.leaveConflict(next)
            }
        }
        // A closed game's question comes again with that game.
        val sayOf: (Chosen) -> Unit = { done ->
            val comesAgain = emulator.session !== session
            done.toldOf(askedAgain, comesAgain)?.let { say(NoticeKind.FAILED, context.getString(it), session.saves.game) }
        }
        androidx.compose.material3.AlertDialog(
            onDismissRequest = {
                host?.cloudSave?.leaveConflict(conflict)
                cloudConflict = null
            },
            title = { Text(stringResource(R.string.cloud_conflict_title)) },
            text = { Text(stringResource(R.string.cloud_conflict_body)) },
            confirmButton = {
                androidx.compose.material3.TextButton(onClick = {
                    cloudConflict = null
                    host?.cloudSave?.resolveConflict(conflict, keepLocal = true, another) { done ->
                        if (done != Chosen.YES) {
                            sayOf(done)
                        } else {
                            scope.launch {
                                val noted = withContext(Dispatchers.IO) { session.cloud.keepMine(conflict.localBytes) }
                                if (!noted && emulator.session === session) {
                                    say(NoticeKind.FAILED, context.getString(R.string.notice_choice_not_noted))
                                }
                            }
                        }
                    }
                }) { Text(stringResource(R.string.cloud_conflict_keep_local)) }
            },
            dismissButton = {
                androidx.compose.material3.TextButton(onClick = {
                    cloudConflict = null
                    host?.cloudSave?.resolveConflict(conflict, keepLocal = false, another) { done ->
                        // v3.8.3: the running game goes on from it as well. It played on from
                        // its own, and its next state replaced the one just chosen.
                        if (done != Chosen.YES) {
                            sayOf(done)
                        } else {
                            takeChosen(session, conflict.cloudBytes)
                        }
                    }
                }) { Text(stringResource(R.string.cloud_conflict_keep_cloud)) }
            },
        )
    }
    cloudChoice?.let { (session, copy) ->
        androidx.compose.material3.AlertDialog(
            // Not chosen: both stay as they are, and the question comes again when the game
            // is opened the next time.
            onDismissRequest = { cloudChoice = null },
            title = { Text(stringResource(R.string.cloud_conflict_title)) },
            text = { Text(stringResource(R.string.cloud_conflict_body)) },
            confirmButton = {
                androidx.compose.material3.TextButton(onClick = {
                    cloudChoice = null
                    // From here on this device's state is sent again.
                    scope.launch {
                        // It writes a file.
                        if (!withContext(Dispatchers.IO) { session.cloud.keepMine(copy) }) {
                            say(NoticeKind.FAILED, context.getString(R.string.notice_choice_not_noted))
                        }
                    }
                }) { Text(stringResource(R.string.cloud_conflict_keep_local)) }
            },
            dismissButton = {
                androidx.compose.material3.TextButton(onClick = {
                    cloudChoice = null
                    takeChosen(session, copy)
                }) { Text(stringResource(R.string.cloud_conflict_keep_cloud)) }
            },
        )
    }
    if (showAbout) {
        AboutDialog(onDismiss = { showAbout = false })
    }
    if (showControllers) {
        ControllersSheet(
            gamepad = gamepad,
            settings = settings,
            onDismiss = { showControllers = false },
        )
    }
    if (showNetplay) {
        NetplaySheet(
            status = npStatus,
            hostInfo = npHostInfo,
            notice = npNotice,
            roomCode = npRoomCode,
            lastJoinAddress = settings.lastJoinAddress,
            lastRoomCode = settings.lastRoomCode,
            // Online play needs a real (non-placeholder) signaling relay, or a
            // hosted base compiled into this build (v3.4.1).
            onlineConfigured = onlineNetplayConfigured(settings),
            onHost = { port, players -> withLocalNetwork { netplayHost(port, players) } },
            onJoin = { addr -> withLocalNetwork { netplayJoin(addr) } },
            onHostRoom = { netplayHostRoom() },
            onJoinRoom = { code -> netplayJoinRoom(code) },
            onLeave = { netplayLeave() },
            onSaveJoinAddress = { settings.lastJoinAddress = it },
            onSaveRoomCode = { settings.lastRoomCode = it },
            onShareRoomCode = { shareRoomCode(it) },
            onDismiss = { showNetplay = false },
        )
    }
    if (showOnboarding) {
        OnboardingDialogs(
            onSuppress = { settings.onboardingSuppressed = true },
            onFinished = { showOnboarding = false },
        )
    }

    // v1.8.8 "Atlas" (Workstream C): move-to-folder dialog (pick/create a collection).
    folderTarget?.let { target ->
        MoveToFolderDialog(
            current = target.folder,
            folders = libraryFolders,
            onConfirm = { folder ->
                GameLibrary.setFolder(context, target.sha, folder)
                libraryVersion++
                folderTarget = null
            },
            onDismiss = { folderTarget = null },
        )
    }

    // v1.8.8 "Atlas" (Workstream C): box-art preview dialog (auto-match -> preview ->
    // apply, or fall back to the manual SAF image picker).
    boxArtPreview?.let { preview ->
        BoxArtPreviewDialog(
            state = preview,
            onApply = { uri ->
                boxArtTarget?.let { GameLibrary.setBoxArt(context, it.sha, uri); libraryVersion++ }
                boxArtPreview = null
                boxArtTarget = null
            },
            onPickManually = { boxArtPicker.launch(arrayOf("image/*")) },
            onDismiss = { boxArtPreview = null; boxArtTarget = null },
        )
    }

    // Emulation loop: run frames + render audio on a background dispatcher, then
    // publish each frame to Compose. Pacing is audio-clocked when sound is present
    // (v3.6.0: the loop sleeps while the track holds more than its target fill,
    // AudioPacer; until then a blocking AudioTrack write did it) with a wall-clock
    // floor so silent ROMs still run at ~60 Hz.
    LaunchedEffect(Unit) {
        val reuse = Bitmap.createBitmap(NES_WIDTH, NES_HEIGHT, Bitmap.Config.ARGB_8888)
        // v3.7.0 (`T-ANDROID-GPU-FRAMESKIP`): the CPU copy of the picture, packed only
        // when something reads it (see CpuFrame). A screenshot asks for it here.
        val cpuFrame = CpuFrame(NES_WIDTH * NES_HEIGHT)
        capture.refreshLatest = {
            cpuFrame.materializeInto(always = false) {
                reuse.setPixels(it, 0, NES_WIDTH, 0, 0, NES_WIDTH, NES_HEIGHT)
            }
        }
        val audio = AudioPlayer(
            48_000,
            context.getSystemService(Context.AUDIO_SERVICE) as? AudioManager,
        )
        // RetroAchievements is polled at a low cadence (every ~15 frames) — toasts
        // and login status don't need per-frame granularity, and skipping the FFI
        // round-trips keeps the hot path clean when RA is off.
        var raFrame = 0
        // Netplay status is polled at the same low cadence as RA, on its own
        // always-advancing counter (the RA counter only ticks when RA is enabled).
        var npFrame = 0
        // v2.7.4 (AND-09): the battery save is compared once a second (60 frames)
        // and written on a change, on Dispatchers.IO so the loop never waits on disk.
        var batteryFrame = 0
        // v3.2.0: an FDS game's disk is checked on the same once-a-second cadence.
        var fdsFrame = 0
        // v2.7.4: host warnings are drained on the same low cadence (see below).
        var warnFrame = 0
        // v1.8.8 "Atlas" (Workstream E): accumulate frames run with fast-forward
        // (turbo) engaged and post the PGS incremental achievement in batches (every
        // ~30 turbo frames) to avoid a per-frame FFI/Task hit. No-op behind the
        // default-off PGS_ENABLED gate; the increment auto-unlocks at the Console step
        // target. DISTINCT from RetroAchievements.
        var turboFrames = 0
        // v3.2.0: keep the screen on while a game is running (a gamepad player
        // never touches the screen, so it would otherwise dim and sleep), and let
        // it sleep again when paused or closed. Only a change calls through.
        var keepScreenOn: Boolean? = null
        // v3.8.3: the controller whose pace and pads are applied. Asked of the controller
        // and not of `romLoaded`, which stays true when one game replaces another.
        var paced: NesController? = null
        // Whether the last turn ran a frame: a match that waits for another player runs none.
        var frameRan = true
        var pausedTurn = 0
        fun pollAchievements() {
            val rctrl = emulator.controller
            if (rctrl != null && rctrl.raIsEnabled()) {
                // Assign unconditionally: raPollToasts returns the live,
                // TTL'd toast set (it does not drain), so reflecting it
                // every poll both shows new toasts and clears them once
                // they expire (an empty poll => the HUD goes away).
                raToasts = rctrl.raPollToasts()
                val st = rctrl.raLoginStatus()
                val loggedIn = st == RaLoginStatus.LOGGED_IN
                if (loggedIn && !raWasLoggedIn) {
                    // LOGGED_OUT -> LOGGED_IN edge: persist the token + user
                    // (never the password) for silent re-login, surface the
                    // user, and identify the loaded game if not yet done.
                    rctrl.raToken()?.let { settings.raToken = it }
                    raUserName = rctrl.raUser()?.displayName ?: settings.raUsername
                    if (!raGameLoaded) raIdentifyGame()
                } else if (!loggedIn && raWasLoggedIn) {
                    raUserName = null
                    raStatus = "Logged out"
                } else if (st == RaLoginStatus.ERROR) {
                    raStatus = "Login failed"
                }
                raWasLoggedIn = loggedIn
                // v3.8.3: ticked is not in force. A login that came during a
                // movie or a netplay session waits for the next power-on. Said
                // when it changes, so that another message stays to be read.
                val waits = if (loggedIn) settings.raHardcore && !rctrl.raHardcore() else null
                val news = waits != raWaits
                raWaits = waits
                if (news && waits != null) {
                    raStatus = if (waits) {
                        "Signed in. Hardcore starts at the next Power Cycle or game"
                    } else {
                        "Signed in"
                    }
                }
            }
        }
        // What the bridge has queued for the player.
        fun sayWarnings(ctrl: NesController) {
            ctrl.drainWarningCodes()
                .takeIf { it.isNotEmpty() }
                ?.let { codes -> say(NoticeKind.FAILED, codes.joinToString("\n") { hostWarningText(context, it) }) }
        }
        try {
            while (isActive) {
                try {
                    val ctrl = emulator.controller
                    // A match does not wait for one player's Pause (v3.8.4), as on the desktop.
                    val running = ctrl != null && (!emulator.paused || ctrl.npIsActive())
                    if (running != keepScreenOn) {
                        keepScreenOn = running
                        (context as? MainActivity)?.updateScreenWakeLock(running)
                    }
                    if (ctrl != null && !romLoaded) {
                        romLoaded = true
                    }
                    if (ctrl != null && ctrl !== paced) {
                        paced = ctrl
                        val period = ctrl.framePeriodNanos().toLong()
                        audio.setFramePeriod(period)
                        gpuSurface?.setFramePeriod(period)
                        // A fresh controller just appeared: (re-)apply Four Score for the
                        // current pad count and re-push every port's held mask onto it.
                        gamepad.onControllerReady()
                        emulator.reapplyAllPorts()
                    }
                    // v3.6.0 (`T-ANDROID-API37`): only while the activity is
                    // started. Android 17 silences playback and refuses focus for an
                    // app with no visible activity and no foreground service, and a
                    // focus request refused there left the game muted after it came
                    // back. onStop also pauses (AND-03); this holds even if something
                    // unpauses in between.
                    if (ctrl == null || !audioMayPlay(emulator.visible, running)) {
                        audio.pause() // AND-03: silence + release focus while paused
                        // v3.8.4: a login made in the settings while the game is paused is
                        // answered, and what the bridge has to say is said.
                        if (ctrl != null && emulator.visible && ++pausedTurn % 5 == 0) {
                            if (settings.raEnabled) {
                                ctrl.raPoll()
                                pollAchievements()
                            }
                            sayWarnings(ctrl)
                        }
                        delay(50)
                        continue
                    }
                    audio.resume()
                    val saver = emulator.battery
                    val saves = emulator.session?.saves
                    if (saver != null && ++batteryFrame >= 60) {
                        batteryFrame = 0
                        if (saver.tryBegin()) {
                            launch(Dispatchers.IO) {
                                try {
                                    saver.flush({ saves?.wrote(SavedThing.BATTERY, it) }) { ctrl.batteryRam() }
                                } finally {
                                    saver.end()
                                }
                            }
                        }
                    }
                    // v3.2.0: an FDS disk was written only from the lifecycle flush
                    // (onPause/onStop, a ROM switch), so a process killed in the
                    // background lost every disk write since the last one; the
                    // desktop flushes it every frame (Cursor on #605). Once a
                    // second, like the battery above; flushIfDirty is synchronized
                    // and clears the flag first, so a write during it is kept.
                    // `ctrl` was read at the top of this iteration and the key is
                    // read here, so after a ROM switch in between they name two
                    // games; FdsSaves refuses a controller that does not own the
                    // key, so that pair writes nothing (Cursor on #604). A failed
                    // write is retried here too, not only by the next lifecycle
                    // flush (CodeRabbit on #604).
                    val fdsSha = emulator.romSha
                    if (fdsSha != null && ++fdsFrame >= 60) {
                        fdsFrame = 0
                        if (saves != null) FdsSaves.tellRefusal(ctrl, saves, closing = false)
                        if (saves != null && FdsSaves.needsFlush(ctrl, fdsSha)) {
                            launch(Dispatchers.IO) { FdsSaves.flushIfDirty(context, ctrl, fdsSha, saves) }
                        }
                    }
                    // Advance the turbo/autofire pulse once per emulated frame, then push
                    // the per-port masks updated below. Cheap no-op when nothing is held
                    // in turbo. Must run BEFORE the input is latched into the core.
                    // Not while a match waits (v3.8.4): the pulse is counted in frames.
                    if (frameRan) gamepad.onFrameTick()
                    // Netplay (v1.8.6): while a session is active the loop drives the core
                    // via `npAdvanceFrame` (rollback owns pacing), NOT `runFrame`. Force
                    // speed to 100% — no turbo / fast-forward / frame-skip / rewind — and
                    // present + drain audio only on a frame that actually advanced.
                    val np = ctrl.npIsActive()
                    val turbo = !np && emulator.turbo
                    // v1.8.8 "Atlas" (Workstream E): batch the turbo-frames achievement.
                    if (turbo) {
                        turboFrames++
                        if (turboFrames >= 30) {
                            host?.playGames?.increment(PgsIds.ACH_TURBO_100, turboFrames)
                            turboFrames = 0
                        }
                    }
                    val start = System.nanoTime()
                    // Emulate, play this frame's audio, and pack the framebuffer all
                    // off the main thread (the audio write and the 61k-pixel
                    // RGBA->ARGB pack must never run on the UI thread). Only the cheap
                    // setPixels + asImageBitmap stay on the UI thread.
                    var usedHd = false
                    var logLines: List<String> = emptyList()
                    // Whether this iteration produced a frame to present (always for
                    // single-player; for netplay only when the tick advanced — a stalled /
                    // connecting / error tick produces nothing and skips present + audio).
                    var producedFrame = true
                    // Capture the HD bitmap once per iteration so an Unload on the UI
                    // thread can't null it mid-frame (the local keeps the object alive).
                    val hdBmp = if (np) null else if (hdActive) hd.bitmap else null
                    val gpu = gpuSurface.takeIf { !gpuFailed }
                    val ran = withContext(Dispatchers.Default) { emulator.gate.step {
                        // The game may have been replaced since the top of the loop.
                        if (emulator.controller !== ctrl) {
                            producedFrame = false
                            return@step
                        }
                        if (np) {
                            // Netplay tick: REPLACES runFrame. `npAdvanceFrame` advanced the
                            // same `Nes`, so read the picture without advancing it again
                            // (running runFrame again would desync rollback).
                            val tick = ctrl.npAdvanceFrame(emulator.p1Mask().toUByte())
                            if (!tick.producedFrame) {
                                producedFrame = false
                                // Still drain the audio ring so it doesn't back up while
                                // connecting / stalling (discarded — no present this tick).
                                ctrl.drainAudioBytes()
                                return@step
                            }
                            // The GPU SurfaceView is bypassed during netplay — the picture
                            // goes through the Bitmap path, like the HD-pack path. v3.8.3:
                            // the core's own picture, so in the player's palette.
                            val rgba = ctrl.framebufferBytes()
                            cpuFrame.overwrite { packRgbaToArgb(rgba, it) }
                            val audioBytes = ctrl.drainAudioBytes()
                            if (!emulator.muted) audio.writeBytes(audioBytes)
                            if (scriptLoaded) logLines = ctrl.drainScriptLog()
                            return@step
                        }
                        // v2.9.7: a Vs. DualSystem cabinet ran both consoles; show the
                        // right-hand one when the user flipped to it (empty = no cabinet).
                        val fb = ctrl.runFrame().let { main ->
                            if (emulator.showSubScreen) {
                                ctrl.subFramebuffer().takeIf { it.isNotEmpty() } ?: main
                            } else {
                                main
                            }
                        }
                        if (hdBmp != null) {
                            // HD-pack: composite the upscaled frame (Bitmap path only —
                            // the GPU SurfaceView is fixed at 256x240).
                            val comp = ctrl.compositeHdFrame()
                            if (comp.size == hd.w * hd.h * 4) {
                                packRgbaToArgb(comp, hd.pixels)
                                usedHd = true
                            } else {
                                cpuFrame.publish(fb, eager = true)
                            }
                        } else {
                            // Bisqwit needs the palette-index frame + NTSC phase; submit it
                            // BEFORE the frame so the render thread pairs them (it consumes
                            // the frame first). Only fetched while that filter is active.
                            if (gpu != null && settings.filter == VideoFilter.Bisqwit) {
                                gpu.submitIndexFrame(ctrl.indexFramebufferBytes(), ctrl.ntscPhase().toInt())
                            }
                            // Hand the raw RGBA frame to the GPU SurfaceView (opt-in path);
                            // no-op when the GPU renderer is off.
                            gpu?.submitFrame(fb)
                            // v3.7.0 (`T-ANDROID-GPU-FRAMESKIP`): packed now on the
                            // Bitmap path and while a clip records or the external
                            // display mirrors the game (each reads every frame); on the
                            // GPU path otherwise only remembered, and packed if a
                            // screenshot asks (capture.refreshLatest). A v3.2.0 draft
                            // skipped the pack outright and left all three stale.
                            cpuFrame.publish(
                                fb,
                                eager = CpuFrame.eagerEveryFrame(
                                    gpuPath = gpu != null,
                                    clipRecording = capture.clip != null,
                                    externalDisplay = castManager.casting,
                                ),
                            )
                        }
                        // Hot path: drain audio as raw bytes (no per-sample Float boxing)
                        // and write straight to the PCM_FLOAT track.
                        val audioBytes = ctrl.drainAudioBytes()
                        // In fast-forward the audio is dropped (writing it would block
                        // the loop back to real time); otherwise play unless muted.
                        if (!turbo && !emulator.muted) audio.writeBytes(audioBytes)
                        // Lua: drain the script's print/log output (cheap when empty).
                        if (scriptLoaded) logLines = ctrl.drainScriptLog()
                    } }
                    if (ran == null || emulator.controller !== ctrl) {
                        // Another game is taking its place, or it was closed while this frame
                        // ran: shown now, the frame would stay, and hide the library.
                        delay(5)
                        continue
                    }
                    frameRan = producedFrame
                    if (producedFrame) {
                        val presented: Bitmap
                        if (usedHd && hdBmp != null) {
                            hdBmp.setPixels(hd.pixels, 0, hd.w, 0, 0, hd.w, hd.h)
                            frame = hdBmp.asImageBitmap()
                            presented = hdBmp
                        } else {
                            // A deferred GPU-path frame is not blitted (nothing shows the
                            // Compose image on that path) unless a clip or the external
                            // display started since the publish, which then gets it now.
                            if (!cpuFrame.isDeferred || capture.clip != null || castManager.casting) {
                                cpuFrame.materializeInto(always = true) {
                                    reuse.setPixels(it, 0, NES_WIDTH, 0, 0, NES_WIDTH, NES_HEIGHT)
                                }
                            }
                            frame = reuse.asImageBitmap()
                            presented = reuse
                        }
                        // v1.8.8 "Atlas" (Workstream F): publish the gameplay frame for
                        // capture (a reference to the just-blitted buffer, no UI chrome),
                        // and feed the clip ring when recording (it copies on the throttle
                        // beat). Both are cheap; the encode happens off-loop on Stop.
                        capture.latestFrame = presented
                        capture.clip?.offer(presented)
                        // Append new script log lines (keep the last 8 for the overlay).
                        if (logLines.isNotEmpty()) {
                            scriptLog = (scriptLog.split("\n").filter { it.isNotEmpty() } + logLines)
                                .takeLast(8).joinToString("\n")
                        }
                        // Mirror the picture to the external display while casting (no-op
                        // otherwise). Same main-thread publish point as the Compose frame.
                        castManager.pushFrame(presented)
                        // Experimental Chromecast (CAF) spectator mirror (v1.8.7, #38):
                        // stream the palette-index plane to the Web Receiver, internally
                        // throttled to ~20-30fps and 64 KB-capped. Compiled out entirely
                        // in default builds (flag off); a cheap no-op when no Cast session.
                        if (BuildConfig.CHROMECAST_ENABLED) {
                            chromecast.sendFrame(ctrl.indexFramebufferBytes())
                        }
                    }
                    // Netplay status poll (v1.8.6): refresh the panel/overlay snapshot at a
                    // low cadence whether or not a frame was produced (so a stall / connect
                    // shows live). Its counter always advances (unlike the RA one).
                    if (np) {
                        if (!npActive) npActive = true
                        if (++npFrame % 15 == 0) npStatus = ctrl.npStatus()
                    } else if (npActive) {
                        // A session that ended (Leave / error tear-down) clears the snapshot.
                        npStatus = null
                        npActive = false
                        npHostInfo = null
                        npRoomCode = null
                    }
                    // RetroAchievements: poll the toast queue + login status at a low
                    // cadence. Cheap when RA is off (a single `raIsEnabled` bool check).
                    if (settings.raEnabled && (++raFrame % 15) == 0) pollAchievements()
                    // v2.7.4: surface the host warnings the bridge queues -- among them
                    // RECOVERED_FROM_INTERNAL_ERROR, which a contained panic leaves
                    // (MOB-07). Before, they were drained only after a movie load, so
                    // that message never reached the screen.
                    if ((++warnFrame % 15) == 0) sayWarnings(ctrl)
                    // Fast-forward skips the pacing delay so the core runs ahead.
                    // v3.6.0 (`T-ANDROID-AUDIO-NONBLOCKING`): the audio clock paces
                    // the loop here, by a cancellable delay, instead of inside a
                    // blocking write (AudioPacer); a frame that wrote no audio
                    // paces on the wall clock as before.
                    if (!turbo) {
                        val remainingMs = audio.paceDelayNanos(System.nanoTime() - start) / 1_000_000
                        if (remainingMs > 0) delay(remainingMs)
                    }
                } catch (e: InternalException) {
                    // v2.7.4 (review of MOB-03): a panic in a bridge call outside
                    // the frame paths (those contain their own, and freeze the
                    // game) comes back as InternalException. Uncaught, it would end
                    // this LaunchedEffect and crash the app. Log it and carry on:
                    // the next bridge call recovers the lock, freezes the machine and
                    // queues the warning the poll above shows.
                    android.util.Log.e("RustyNES", "bridge panic contained", e)
                    delay(FRAME_NANOS / 1_000_000)
                }
            }
        } finally {
            audio.release()
        }
    }

    DisposableEffect(Unit) {
        onDispose {
            emulator.gate.holding {
                // Its last writes: what fails now is said once, as lost (v3.8.4).
                emulator.session?.saves?.ending()
                // Persist RA progress before tearing down the controller (ROM unload).
                raSaveProgress()
                emulator.keepState(context)
                emulator.releaseSaves(context)
                emulator.session = null
                emulator.battery = null
                emulator.controller = null
            }
        }
    }
}

/**
 * Render state for an active HD-pack (v1.8.5): the upscaled output bitmap + its
 * scratch ARGB buffer and dimensions. Plain holder (not Compose state) read by the
 * emulation loop; the `hdActive` flag that switches the UI to the Bitmap path is a
 * separate Compose state.
 */
private class HdRender {
    var bitmap: Bitmap? = null
    var pixels: IntArray = IntArray(0)
    var w = 0
    var h = 0
}

/**
 * v1.8.8 "Atlas" (Workstream F): capture state shared between the emulation loop and
 * the screenshot/clip controls. The loop publishes the latest gameplay-frame bitmap
 * each presented frame (the same buffer it blits to Compose — no UI chrome) and, when
 * a clip is recording, offers each frame to the ring buffer. Reads/writes are cheap
 * references; the encode (on Stop) happens off the loop.
 */
private class CaptureState {
    /** The latest gameplay-frame bitmap (the loop's reused 256x240 buffer, or the
     *  HD-pack upscaled buffer when active). A capture copies from it. */
    @Volatile
    var latestFrame: Bitmap? = null

    /** v3.7.0 (`T-ANDROID-GPU-FRAMESKIP`) — brings [latestFrame] up to date when the
     *  GPU path deferred the pack (see CpuFrame). Main thread only, as is the blit. */
    var refreshLatest: (() -> Unit)? = null

    /** Live clip ring buffer while recording (null when not). */
    @Volatile
    var clip: Capture.ClipBuffer? = null
}



// The on-screen controls now live in `VirtualController.kt` — a single multi-touch
// Canvas (the old per-button `TouchOverlay`/`PadButton` registered one input at a
// time and was replaced in v1.8.2).
