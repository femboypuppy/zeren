package sh.zeren.link.ui

import android.text.format.DateUtils
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import sh.zeren.link.R
import sh.zeren.link.Settings
import sh.zeren.link.data.Desktop
import sh.zeren.link.data.ThemeChoice
import sh.zeren.link.net.LinkState
import sh.zeren.link.protocol.Address

@Composable
private fun Heading(text: String) {
    Text(text, Modifier.padding(top = LocalSpacing.current.m).semantics { heading() }, style = MaterialTheme.typography.titleLarge)
}

/** The linked computer: its connection, the addresses this phone tries, and how to rename or unlink it. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ComputersScreen(
    desktops: List<Desktop>,
    unreadable: Boolean,
    link: LinkState,
    onLink: () -> Unit,
    onRename: (String, String) -> Unit,
    onAddAddress: (String, String) -> Boolean,
    onRemoveAddress: (String, Address) -> Unit,
    onRetry: () -> Unit,
    onUnlink: (String) -> Unit,
    onForget: (String) -> Unit,
) {
    val spacing = LocalSpacing.current
    Scaffold(topBar = { TopAppBar(title = { Text(stringResource(R.string.computers_title), Modifier.semantics { heading() }) }) }) { padding ->
        Column(Modifier.padding(padding).fillMaxSize().verticalScroll(rememberScrollState()).padding(spacing.m), verticalArrangement = Arrangement.spacedBy(spacing.m)) {
            if (unreadable) Notice(stringResource(R.string.computers_title), stringResource(R.string.storage_unreadable), tone = Tone.Warning)
            ConnectionBanner(link, onRetry, onLink, { desktops.firstOrNull()?.let { onForget(it.id) } })
            if (link is LinkState.Connected) Notice(stringResource(R.string.conn_connected, link.desktopName), "", tone = Tone.Good)
            if (desktops.isEmpty()) {
                Empty(stringResource(R.string.no_computer_title), stringResource(R.string.computers_none), action = stringResource(R.string.computers_link) to onLink)
            }
            desktops.forEach { Computer(it, onRename, onAddAddress, onRemoveAddress, onUnlink) }
            Heading(stringResource(R.string.conn_help_title))
            Text(stringResource(R.string.conn_help_running), style = MaterialTheme.typography.bodyMedium)
            Text(stringResource(R.string.conn_help_network), style = MaterialTheme.typography.bodyMedium)
            Text(stringResource(R.string.conn_help_add), style = MaterialTheme.typography.bodyMedium)
        }
    }
}

@Composable
private fun Computer(
    desktop: Desktop,
    onRename: (String, String) -> Unit,
    onAddAddress: (String, String) -> Boolean,
    onRemoveAddress: (String, Address) -> Unit,
    onUnlink: (String) -> Unit,
) {
    val spacing = LocalSpacing.current
    var name by rememberSaveable(desktop.id, desktop.name) { mutableStateOf(desktop.name) }
    var address by rememberSaveable { mutableStateOf("") }
    var badAddress by rememberSaveable { mutableStateOf(false) }
    var confirming by rememberSaveable { mutableStateOf(false) }
    Column(verticalArrangement = Arrangement.spacedBy(spacing.s)) {
        OutlinedTextField(name, { name = it }, Modifier.fillMaxWidth(), label = { Text(stringResource(R.string.computer_name)) }, singleLine = true)
        if (name.trim() != desktop.name && name.isNotBlank()) Button({ onRename(desktop.id, name) }, Modifier.heightIn(min = MinTouch)) { Text(stringResource(R.string.save)) }
        Text(
            desktop.lastConnected?.let { stringResource(R.string.computer_last, DateUtils.getRelativeTimeSpanString(it * 1000, System.currentTimeMillis(), DateUtils.MINUTE_IN_MILLIS).toString()) }
                ?: stringResource(R.string.computer_never),
            style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        Heading(stringResource(R.string.computer_addresses))
        desktop.reachable.forEach { a ->
            Row(Modifier.fillMaxWidth().heightIn(min = MinTouch), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.SpaceBetween) {
                Text(a.toString(), style = MaterialTheme.typography.bodyMedium)
                TextButton({ onRemoveAddress(desktop.id, a) }, Modifier.heightIn(min = MinTouch)) { Text(stringResource(R.string.computer_remove_address)) }
            }
        }
        OutlinedTextField(
            address, { address = it; badAddress = false }, Modifier.fillMaxWidth(),
            label = { Text(stringResource(R.string.computer_add_address)) }, placeholder = { Text(stringResource(R.string.computer_address_hint)) },
            singleLine = true, isError = badAddress,
            supportingText = if (badAddress) ({ Text(stringResource(R.string.computer_address_bad)) }) else null,
        )
        SecondaryButton(stringResource(R.string.computer_add_address), { if (onAddAddress(desktop.id, address)) address = "" else badAddress = true }, Modifier.fillMaxWidth())
        TextButton({ confirming = true }, Modifier.heightIn(min = MinTouch)) { Text(stringResource(R.string.computer_unlink), color = MaterialTheme.colorScheme.error) }
        HorizontalDivider()
    }
    if (confirming) {
        AlertDialog(
            onDismissRequest = { confirming = false },
            title = { Text(stringResource(R.string.computer_unlink_title, desktop.name)) },
            text = { Text(stringResource(R.string.computer_unlink_body)) },
            confirmButton = { TextButton({ confirming = false; onUnlink(desktop.id) }, Modifier.heightIn(min = MinTouch)) { Text(stringResource(R.string.computer_unlink_confirm)) } },
            dismissButton = { TextButton({ confirming = false }, Modifier.heightIn(min = MinTouch)) { Text(stringResource(R.string.cancel)) } },
        )
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SettingsScreen(
    settings: Settings,
    version: String,
    cleared: Boolean,
    onTheme: (ThemeChoice) -> Unit,
    onKeepCopy: (Boolean) -> Unit,
    onClear: () -> Unit,
) {
    val spacing = LocalSpacing.current
    Scaffold(topBar = { TopAppBar(title = { Text(stringResource(R.string.settings_title), Modifier.semantics { heading() }) }) }) { padding ->
        Column(Modifier.padding(padding).fillMaxSize().verticalScroll(rememberScrollState()).padding(spacing.m), verticalArrangement = Arrangement.spacedBy(spacing.s)) {
            Heading(stringResource(R.string.settings_appearance))
            ThemeChoice.entries.forEach { choice ->
                Row(
                    Modifier.fillMaxWidth().heightIn(min = MinTouch).selectable(settings.theme == choice, onClick = { onTheme(choice) }, role = Role.RadioButton),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    RadioButton(settings.theme == choice, null)
                    Text(stringResource(when (choice) { ThemeChoice.System -> R.string.theme_system; ThemeChoice.Light -> R.string.theme_light; ThemeChoice.Dark -> R.string.theme_dark }), Modifier.padding(start = spacing.s))
                }
            }
            Heading(stringResource(R.string.settings_privacy))
            Row(
                Modifier.fillMaxWidth().heightIn(min = MinTouch).toggleable(settings.keepCopy, onValueChange = onKeepCopy, role = Role.Switch),
                verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                Column(Modifier.weight(1f)) {
                    Text(stringResource(R.string.settings_keep_copy), style = MaterialTheme.typography.titleMedium)
                    Text(stringResource(R.string.settings_keep_copy_body), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
                Switch(settings.keepCopy, null)
            }
            Text(stringResource(R.string.settings_clear_copy_body), style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
            SecondaryButton(stringResource(R.string.settings_clear_copy), onClear, Modifier.fillMaxWidth())
            if (cleared) Done(stringResource(R.string.settings_cleared))
            Heading(stringResource(R.string.settings_permissions))
            Text(stringResource(R.string.settings_permissions_body), style = MaterialTheme.typography.bodyMedium)
            Heading(stringResource(R.string.settings_background))
            Text(stringResource(R.string.settings_background_body), style = MaterialTheme.typography.bodyMedium)
            Heading(stringResource(R.string.settings_about))
            Text(stringResource(R.string.settings_version, version), style = MaterialTheme.typography.bodyMedium)
        }
    }
}
