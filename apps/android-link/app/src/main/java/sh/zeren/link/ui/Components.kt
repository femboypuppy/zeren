package sh.zeren.link.ui

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.text.format.DateUtils
import androidx.compose.animation.animateContentSize
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.background
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Check
import androidx.compose.material.icons.filled.Info
import androidx.compose.material.icons.filled.Warning
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.produceState
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay
import sh.zeren.link.R
import sh.zeren.link.data.Status
import sh.zeren.link.net.LinkState
import sh.zeren.link.net.Problem

fun copyToClipboard(context: Context, text: String) {
    val manager = context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
    manager.setPrimaryClip(ClipData.newPlainText("Zeren", text))
}

@Composable
fun relativeTime(seconds: Long): String {
    if (seconds <= 0) return ""
    return DateUtils.getRelativeTimeSpanString(seconds * 1000, System.currentTimeMillis(), DateUtils.MINUTE_IN_MILLIS, DateUtils.FORMAT_ABBREV_RELATIVE).toString()
}

/** Status as text and colour together, so it never depends on colour alone. */
@Composable
fun StatusChip(status: Status) {
    val (label, color) = when (status) {
        Status.Running -> stringResource(R.string.status_running) to MaterialTheme.colorScheme.primary
        Status.Waiting -> stringResource(R.string.status_waiting) to MaterialTheme.colorScheme.error
        Status.Idle -> stringResource(R.string.status_idle) to MaterialTheme.colorScheme.onSurfaceVariant
    }
    Row(verticalAlignment = Alignment.CenterVertically) {
        Box(Modifier.size(8.dp).background(color, CircleShape))
        Spacer(Modifier.width(6.dp))
        Text(label, style = MaterialTheme.typography.labelMedium, color = color)
    }
}

/** A calm full-width message with an optional action: empty, offline and error states all use it. */
@Composable
fun Notice(
    title: String,
    body: String,
    modifier: Modifier = Modifier,
    icon: ImageVector = Icons.Filled.Info,
    tone: Tone = Tone.Neutral,
    action: Pair<String, () -> Unit>? = null,
    secondary: Pair<String, () -> Unit>? = null,
) {
    val spacing = LocalSpacing.current
    val (container, content) = when (tone) {
        Tone.Neutral -> MaterialTheme.colorScheme.surfaceContainer to MaterialTheme.colorScheme.onSurface
        Tone.Warning -> MaterialTheme.colorScheme.errorContainer to MaterialTheme.colorScheme.onErrorContainer
        Tone.Good -> MaterialTheme.colorScheme.primaryContainer to MaterialTheme.colorScheme.onPrimaryContainer
    }
    Surface(modifier.fillMaxWidth().animateContentSize(), shape = MaterialTheme.shapes.large, color = container, contentColor = content) {
        Column(Modifier.padding(spacing.m), verticalArrangement = Arrangement.spacedBy(spacing.s)) {
            Row(verticalAlignment = Alignment.Top, horizontalArrangement = Arrangement.spacedBy(spacing.s)) {
                Icon(icon, contentDescription = null, Modifier.padding(top = 2.dp).size(20.dp))
                Column(verticalArrangement = Arrangement.spacedBy(spacing.xs)) {
                    Text(title, style = MaterialTheme.typography.titleMedium)
                    Text(body, style = MaterialTheme.typography.bodyMedium)
                }
            }
            if (action != null || secondary != null) {
                Row(horizontalArrangement = Arrangement.spacedBy(spacing.s)) {
                    action?.let { (label, run) -> Button(run, Modifier.heightIn(min = MinTouch)) { Text(label) } }
                    secondary?.let { (label, run) -> TextButton(run, Modifier.heightIn(min = MinTouch)) { Text(label) } }
                }
            }
        }
    }
}

enum class Tone { Neutral, Warning, Good }

/** Centered empty state with the Zeren mark, used when there is nothing to list yet. */
@Composable
fun Empty(title: String, body: String, modifier: Modifier = Modifier, action: Pair<String, () -> Unit>? = null) {
    val spacing = LocalSpacing.current
    Column(
        modifier.fillMaxWidth().padding(spacing.xl),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(spacing.m),
    ) {
        ZerenMark(40.dp, MaterialTheme.colorScheme.outline)
        Text(title, style = MaterialTheme.typography.titleLarge, textAlign = TextAlign.Center)
        Text(body, style = MaterialTheme.typography.bodyLarge, color = MaterialTheme.colorScheme.onSurfaceVariant, textAlign = TextAlign.Center)
        action?.let { (label, run) -> Button(run, Modifier.heightIn(min = MinTouch)) { Text(label) } }
    }
}

@Composable
fun Loading(text: String, modifier: Modifier = Modifier) {
    val spacing = LocalSpacing.current
    Row(
        modifier.fillMaxWidth().padding(spacing.l).semantics { liveRegion = LiveRegionMode.Polite },
        horizontalArrangement = Arrangement.Center,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        CircularProgressIndicator(Modifier.size(20.dp), strokeWidth = 2.dp)
        Spacer(Modifier.width(spacing.s))
        Text(text, style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

fun problemTitleRes(problem: Problem) = when (problem) {
    Problem.Unreachable -> R.string.conn_offline_unreachable
    Problem.TimedOut -> R.string.conn_offline_timeout
    Problem.Refused -> R.string.conn_offline_refused
    Problem.Protocol -> R.string.conn_offline_protocol
    else -> R.string.conn_offline_other
}

/** Where the connection stands, in words, with a live countdown and a way to retry. Silent while connected. */
@Composable
fun ConnectionBanner(state: LinkState, onRetry: () -> Unit, onLink: () -> Unit, onRemove: () -> Unit, modifier: Modifier = Modifier) {
    when (state) {
        is LinkState.Connected -> Unit
        is LinkState.Connecting -> Loading(stringResource(R.string.conn_connecting), modifier)
        is LinkState.NoComputer -> Notice(stringResource(R.string.no_computer_title), stringResource(R.string.no_computer_body), modifier, action = stringResource(R.string.computers_link) to onLink)
        is LinkState.Unlinked -> Notice(
            stringResource(R.string.conn_unlinked_title), stringResource(R.string.conn_unlinked_body), modifier,
            icon = Icons.Filled.Warning, tone = Tone.Warning, action = stringResource(R.string.computer_unlink) to onRemove,
        )
        is LinkState.Offline -> {
            val seconds by produceState(initialValue = 0L, state) {
                while (true) {
                    value = ((state.retryAtMillis - System.currentTimeMillis()) / 1000).coerceAtLeast(0)
                    delay(1000)
                }
            }
            Notice(
                stringResource(problemTitleRes(state.problem)),
                stringResource(R.string.conn_retry_in, seconds.toInt()),
                modifier.semantics { liveRegion = LiveRegionMode.Polite },
                icon = Icons.Filled.Warning, tone = Tone.Warning,
                action = stringResource(R.string.conn_retry_now) to onRetry,
            )
        }
    }
}

@Composable
fun Done(text: String) {
    Row(verticalAlignment = Alignment.CenterVertically) {
        Icon(Icons.Filled.Check, contentDescription = null, Modifier.size(16.dp), tint = MaterialTheme.colorScheme.primary)
        Spacer(Modifier.width(4.dp))
        Text(text, style = MaterialTheme.typography.labelMedium, color = MaterialTheme.colorScheme.primary)
    }
}

@Composable
fun SecondaryButton(label: String, onClick: () -> Unit, modifier: Modifier = Modifier) {
    OutlinedButton(onClick, modifier.heightIn(min = MinTouch)) { Text(label) }
}
