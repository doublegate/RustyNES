package com.doublegate.rustynes

import android.content.Context
import android.text.format.DateUtils
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import java.io.File
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * The save-state manager (v1.8.3): explicit numbered slots keyed by ROM SHA, each
 * with its last-saved time and Save / Load / Delete. Replaces the single Save/Load
 * pair. The `auto` resume slot is managed separately (save-on-background).
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun StatesSheet(
    context: Context,
    sha: String?,
    emulator: EmulatorHandle,
    // With the game it is about, which need not be the one that runs by then.
    onStatus: (NoticeKind, String, NoticeGame?) -> Unit,
    // v1.8.8 "Atlas" (Workstream E): notified after a successful user save, so the host can
    // fire the "first save-state" PGS achievement (a no-op behind its default-off gate).
    onSlotSaved: () -> Unit = {},
    // v3.7.0 (MOB-08): the current 256x240 ARGB frame for the slot thumbnail, read
    // on the main thread when Save is pressed (null with no frame).
    currentFrame: () -> IntArray? = { null },
    onDismiss: () -> Unit,
) {
    // Bump to recompute slot timestamps after a save/delete.
    var refresh by remember { mutableIntStateOf(0) }
    // v2.7.4 (frontend audit AND-04): every file access in this sheet -- the slot
    // timestamps and thumbnails read while composing, and the save / load / delete
    // behind each button -- ran on the main thread. They now run on
    // Dispatchers.IO; results come back to the main thread for the UI.
    val scope = rememberCoroutineScope()
    val slots by produceState(emptyMap<String, Pair<Long, File?>>(), refresh, sha) {
        value = if (sha == null) {
            emptyMap()
        } else {
            withContext(Dispatchers.IO) {
                SaveStateStore.USER_SLOTS.associateWith { slot ->
                    SaveStateStore.lastModified(context, sha, slot) to
                        SaveStateStore.thumbFile(context, sha, slot).takeIf { it.exists() }
                }
            }
        }
    }
    ModalBottomSheet(onDismissRequest = onDismiss) {
        Column(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Text("Save states")
            if (sha == null) {
                Text("Load a ROM to use save states.")
            } else {
                SaveStateStore.USER_SLOTS.forEach { slot ->
                    val ts = slots[slot]?.first ?: 0L
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                    ) {
                        // THM thumbnail beside the slot (v1.8.8 WS C). v3.7.0
                        // (MOB-08): Save now captures it from the live frame
                        // (currentFrame, Thumbs.downscale) beside the .rns.
                        val thumb = slots[slot]?.second
                        if (thumb != null) {
                            coil3.compose.AsyncImage(
                                model = thumb,
                                contentDescription = "Slot $slot thumbnail",
                                modifier = Modifier.size(48.dp, 45.dp),
                            )
                        }
                        Column(modifier = Modifier.weight(1f)) {
                            Text("Slot $slot")
                            Text(
                                if (ts > 0L) {
                                    DateUtils.getRelativeTimeSpanString(
                                        ts, System.currentTimeMillis(), DateUtils.MINUTE_IN_MILLIS,
                                    ).toString()
                                } else {
                                    "Empty"
                                },
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                        }
                        OutlinedButton(onClick = {
                            val ctrl = emulator.controller
                            val game = emulator.noticeGame
                            if (ctrl != null) {
                                // The frame is read here, on the main thread, where
                                // the loop's bitmap lives; the encode runs below.
                                val thumb = currentFrame()?.let { Thumbs.downscale(it, 256, 240) }
                                scope.launch {
                                    runCatching {
                                        withContext(Dispatchers.IO) {
                                            SaveStateStore.save(context, sha, slot, ctrl.saveState())
                                            if (thumb != null) {
                                                SaveStateStore.saveThumb(context, sha, slot, thumb, Thumbs.W, Thumbs.H)
                                            }
                                        }
                                    }
                                        .onSuccess { onStatus(NoticeKind.DONE, "Saved slot $slot", game); refresh++; onSlotSaved() }
                                        .onFailure { onStatus(NoticeKind.FAILED, "Save failed: ${it.message}", game) }
                                }
                            }
                        }) { Text("Save") }
                        OutlinedButton(
                            enabled = ts > 0L,
                            onClick = {
                                val ctrl = emulator.controller
                                val game = emulator.noticeGame
                                // The read itself can throw (I/O error); keep it in
                                // runCatching so a failure reports a status, not a crash.
                                scope.launch {
                                    runCatching {
                                        withContext(Dispatchers.IO) {
                                            val blob = SaveStateStore.load(context, sha, slot)
                                            if (ctrl != null && blob != null) ctrl.loadState(blob)
                                            blob != null
                                        }
                                    }
                                        .onSuccess { ok ->
                                            if (ok) { onStatus(NoticeKind.DONE, "Loaded slot $slot", game); onDismiss() }
                                        }
                                        .onFailure { onStatus(NoticeKind.FAILED, "Load failed: ${it.message}", game) }
                                }
                            },
                        ) { Text("Load") }
                        TextButton(
                            enabled = ts > 0L,
                            onClick = {
                                val game = emulator.noticeGame
                                scope.launch {
                                    withContext(Dispatchers.IO) {
                                        SaveStateStore.delete(context, sha, slot)
                                    }
                                    onStatus(NoticeKind.DONE, "Deleted slot $slot", game); refresh++
                                }
                            },
                        ) { Text("Delete") }
                    }
                }
            }
        }
    }
}
