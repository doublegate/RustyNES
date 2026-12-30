package com.doublegate.rustynes

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawingPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.focusProperties
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalAccessibilityManager
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay

/**
 * v3.8.3: the notice whose turn it is, over the game [running] or the library. A tap puts it
 * away. Its time runs only while this window has the focus: under a sheet, a dialog or the
 * file picker, where it is not seen or hardly, it waits.
 *
 * No Toast, which cuts a text after two lines (Android 12) and is gone in three seconds.
 */
@Composable
internal fun NoticeCard(notices: Notices, running: String?, modifier: Modifier = Modifier) {
    val notice = notices.current ?: return
    val seen = LocalWindowInfo.current.isWindowFocused
    // Longer for those who have asked the system for more time.
    val time = LocalAccessibilityManager.current
        ?.calculateRecommendedTimeoutMillis(notice.kind.shownMs, containsText = true)
        ?: notice.kind.shownMs
    LaunchedEffect(notice, seen) {
        if (seen) {
            delay(time)
            notices.done(notice)
        }
    }
    Text(
        notice.over(running),
        color = if (notice.kind == NoticeKind.FAILED) Color(0xFFFFB4AB) else Color.White,
        // A reason out of the system can be a page long. The log has all of it.
        maxLines = 8,
        overflow = TextOverflow.Ellipsis,
        modifier = modifier
            .safeDrawingPadding()
            .padding(8.dp)
            .widthIn(max = 560.dp)
            .clip(RoundedCornerShape(8.dp))
            .background(Color(0xFF202020))
            // The controller's buttons stay the game's.
            .focusProperties { canFocus = false }
            .clickable { notices.done(notice) }
            .semantics { liveRegion = LiveRegionMode.Polite }
            .padding(horizontal = 12.dp, vertical = 8.dp),
    )
}
