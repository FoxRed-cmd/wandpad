package dev.wandpad.client.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.DarkMode
import androidx.compose.material.icons.filled.ErrorOutline
import androidx.compose.material.icons.filled.Info
import androidx.compose.material.icons.filled.LightMode
import androidx.compose.material.icons.filled.MoreVert
import androidx.compose.material.icons.filled.QrCodeScanner
import androidx.compose.material.icons.filled.Swipe
import androidx.compose.material.icons.filled.TouchApp
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.wandpad.client.R
import dev.wandpad.client.protocol.Capability
import dev.wandpad.client.session.HostAddress
import dev.wandpad.client.session.HostAgeBucket
import dev.wandpad.client.session.PairingCode
import dev.wandpad.client.session.PairingMetadata
import dev.wandpad.client.session.customPairingName
import dev.wandpad.client.session.hostAge

/** Everything the Hosts screen displays. */
internal data class HostsScreenState(
    val hosts: List<PairingMetadata>,
    val currentId: String?,
    val isConnected: Boolean,
    val isConnecting: Boolean = false,
    val pairingMessage: String?,
    val message: String? = null,
    val canReconnect: Boolean = false,
)

/** Everything the Hosts screen can ask the Activity to do. */
internal data class HostsScreenActions(
    val onScan: () -> Unit,
    val onManualPair: (String, String) -> Boolean,
    val onSelect: (String) -> Unit,
    val onForget: (String) -> Unit,
    val onRename: (String, String?) -> Unit,
    val onEditEndpoint: (String, HostAddress) -> Unit,
    val onReconnect: () -> Unit,
    val onOpenControls: () -> Unit,
    val onBack: (() -> Unit)?,
    val onThemeChange: (ThemeMode) -> Unit,
    val onCancelConnection: (() -> Unit)?,
)

/**
 * The Hosts screen: a hero, saved Host cards and an "Add a Host" card.
 * Adding a Host is the same QR/manual pairing flow as #8; a successful pair
 * writes the new record and the list reloads.
 */
@Composable
internal fun HostsScreen(
    state: HostsScreenState,
    actions: HostsScreenActions,
) {
    val hosts = state.hosts
    val currentId = state.currentId
    val isConnected = state.isConnected
    val isConnecting = state.isConnecting
    val pairingMessage = state.pairingMessage
    val message = state.message
    val canReconnect = state.canReconnect
    val onScan = actions.onScan
    val onManualPair = actions.onManualPair
    val onSelect = actions.onSelect
    val onForget = actions.onForget
    val onRename = actions.onRename
    val onEditEndpoint = actions.onEditEndpoint
    val onReconnect = actions.onReconnect
    val onOpenControls = actions.onOpenControls
    val onBack = actions.onBack

    var renaming by remember { mutableStateOf<PairingMetadata?>(null) }
    var editingAddress by remember { mutableStateOf<PairingMetadata?>(null) }

    val now = System.currentTimeMillis()
    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(horizontal = 16.dp, vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        HostsHero(
            hasPairings = hosts.isNotEmpty() || currentId != null,
            isConnected = isConnected,
            isConnecting = isConnecting,
            onBack = onBack,
            onCancel = actions.onCancelConnection,
            onThemeChange = actions.onThemeChange,
        )
        if (message != null) {
            HostsBanner(
                text = message,
                container = MaterialTheme.colorScheme.errorContainer,
                content = MaterialTheme.colorScheme.onErrorContainer,
                tone = BannerTone.ERROR,
                actionLabel = if (canReconnect) {
                    stringResource(R.string.session_reconnect)
                } else {
                    null
                },
                onAction = if (canReconnect) onReconnect else null,
            )
        } else if (canReconnect) {
            HostsBanner(
                text = stringResource(R.string.session_disconnected),
                container = MaterialTheme.colorScheme.surfaceContainerHigh,
                content = MaterialTheme.colorScheme.onSurface,
                tone = BannerTone.INFO,
                actionLabel = stringResource(R.string.session_reconnect),
                onAction = onReconnect,
            )
        }
        if (pairingMessage != null) {
            HostsBanner(
                text = pairingMessage,
                container = MaterialTheme.colorScheme.secondaryContainer,
                content = MaterialTheme.colorScheme.onSecondaryContainer,
                tone = BannerTone.INFO,
            )
        }
        if (hosts.isEmpty()) {
            HostsEmptyCard()
        } else {
            Text(
                text = stringResource(R.string.hosts_title),
                style = MaterialTheme.typography.titleSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.padding(start = 4.dp, top = 4.dp),
            )
            for (host in hosts) {
                HostCard(
                    host = host,
                    connected = isConnected && host.pairingId == currentId,
                    connecting = isConnecting && host.pairingId == currentId,
                    isCurrent = host.pairingId == currentId,
                    now = now,
                    onOpenControls = onOpenControls,
                    onSelect = onSelect,
                    onRename = { renaming = host },
                    onEditAddress = { editingAddress = host },
                    onForget = { onForget(host.pairingId) },
                )
            }
        }
        AddHostCard(onScan = onScan, onManualPair = onManualPair)
        Spacer(Modifier.height(4.dp))
    }

    renaming?.let { target ->
        RenameHostDialog(
            initialName = target.pairingLabel,
            host = target.host,
            onDismiss = { renaming = null },
            onSave = { name ->
                onRename(target.pairingId, name)
                renaming = null
            },
        )
    }
    editingAddress?.let { target ->
        EditAddressDialog(
            initialHost = target.host,
            initialPort = target.port.toString(),
            onDismiss = { editingAddress = null },
            onSave = { address ->
                onEditEndpoint(target.pairingId, address)
                editingAddress = null
            },
        )
    }
}

/** The connect screen's rounded card; a border keeps it readable in both themes. */
@Composable
private fun HostsCard(
    modifier: Modifier = Modifier,
    container: Color = MaterialTheme.colorScheme.surfaceContainerLow,
    border: BorderStroke? = BorderStroke(
        1.dp,
        MaterialTheme.colorScheme.outlineVariant,
    ),
    content: @Composable ColumnScope.() -> Unit,
) {
    PanelCard(
        modifier = modifier,
        contentPadding = PaddingValues(16.dp),
        contentSpacing = 10.dp,
        container = container,
        border = border,
        shape = RoundedCornerShape(20.dp),
        content = content,
    )
}

/** App name, current state and the way back into the Session. */
@Composable
private fun HostsHero(
    hasPairings: Boolean,
    isConnected: Boolean,
    isConnecting: Boolean,
    onBack: (() -> Unit)?,
    onCancel: (() -> Unit)?,
    onThemeChange: (ThemeMode) -> Unit,
) {
    val accents = LocalWandpadAccents.current
    val dark = LocalWandpadDark.current
    val stateColor = when {
        isConnected -> accents.success
        isConnecting -> accents.warning
        else -> MaterialTheme.colorScheme.onSurfaceVariant
    }
    val stateText = when {
        isConnected -> stringResource(R.string.hosts_hero_connected)
        isConnecting -> stringResource(R.string.hosts_hero_connecting)
        !hasPairings -> stringResource(R.string.hosts_hero_unpaired)
        else -> stringResource(R.string.hosts_hero_idle)
    }
    HostsCard {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Surface(
                shape = CircleShape,
                color = MaterialTheme.colorScheme.primaryContainer,
                contentColor = MaterialTheme.colorScheme.onPrimaryContainer,
            ) {
                Icon(
                    imageVector = Icons.Filled.Swipe,
                    contentDescription = null,
                    modifier = Modifier
                        .padding(10.dp)
                        .size(26.dp),
                )
            }
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    text = stringResource(R.string.app_name),
                    style = MaterialTheme.typography.titleLarge,
                    fontWeight = FontWeight.Bold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                ) {
                    Box(
                        modifier = Modifier
                            .size(8.dp)
                            .clip(CircleShape)
                            .background(stateColor),
                    )
                    Text(
                        text = stateText,
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            if (onBack != null) {
                TextButton(onClick = onBack) {
                    Text(stringResource(R.string.session_back))
                }
            }
            IconButton(
                onClick = {
                    onThemeChange(if (dark) ThemeMode.LIGHT else ThemeMode.DARK)
                },
            ) {
                Icon(
                    imageVector = if (dark) Icons.Filled.LightMode else Icons.Filled.DarkMode,
                    contentDescription = stringResource(
                        if (dark) R.string.theme_light else R.string.theme_dark,
                    ),
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        Text(
            text = stringResource(R.string.hosts_hero_hint),
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
        )
        if (onCancel != null) {
            TextButton(
                onClick = onCancel,
                contentPadding = PaddingValues(horizontal = 4.dp),
            ) {
                Text(stringResource(R.string.session_cancel_connection))
            }
        }
    }
}

/** One saved Host: name, state, address, capabilities and its actions. */
@Composable
private fun HostCard(
    host: PairingMetadata,
    connected: Boolean,
    connecting: Boolean,
    isCurrent: Boolean,
    now: Long,
    onOpenControls: () -> Unit,
    onSelect: (String) -> Unit,
    onRename: () -> Unit,
    onEditAddress: () -> Unit,
    onForget: () -> Unit,
) {
    val accents = LocalWandpadAccents.current
    var menu by remember { mutableStateOf(false) }
    val borderColor = when {
        connected -> accents.success.copy(alpha = 0.7f)
        connecting -> accents.warning.copy(alpha = 0.7f)
        isCurrent -> MaterialTheme.colorScheme.primary.copy(alpha = 0.4f)
        else -> MaterialTheme.colorScheme.outlineVariant
    }
    HostsCard(border = BorderStroke(1.dp, borderColor)) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                text = host.pairingLabel,
                style = MaterialTheme.typography.titleMedium,
                fontWeight = FontWeight.Bold,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            when {
                connected -> HostBadge(
                    text = stringResource(R.string.hosts_connected),
                    color = accents.success,
                )

                connecting -> HostBadge(
                    text = stringResource(R.string.hosts_connecting),
                    color = accents.warning,
                )

                isCurrent -> HostBadge(
                    text = stringResource(R.string.hosts_current),
                    color = MaterialTheme.colorScheme.primary,
                )
            }
        }
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                text = "${host.host}:${host.port}",
                style = MaterialTheme.typography.bodySmall,
                fontFamily = FontFamily.Monospace,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            Text(
                text = lastSeenText(host.lastSeenAt, now),
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
            )
        }
        if (host.capabilities.isNotEmpty()) {
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                host.capabilities.forEach { capability ->
                    CapabilityChip(capability)
                }
            }
        }
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            Button(
                onClick = {
                    if (connected) {
                        onOpenControls()
                    } else {
                        onSelect(host.pairingId)
                    }
                },
                enabled = connected || !connecting,
                modifier = Modifier.weight(1f),
            ) {
                Text(
                    stringResource(
                        when {
                            connected -> R.string.hosts_open_controls
                            connecting -> R.string.hosts_connecting
                            else -> R.string.hosts_connect
                        },
                    ),
                )
            }
            Box {
                IconButton(onClick = { menu = true }) {
                    Icon(
                        imageVector = Icons.Filled.MoreVert,
                        contentDescription = stringResource(R.string.hosts_more_actions),
                        tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    )
                }
                DropdownMenu(
                    expanded = menu,
                    onDismissRequest = { menu = false },
                ) {
                    DropdownMenuItem(
                        text = { Text(stringResource(R.string.hosts_rename)) },
                        onClick = {
                            menu = false
                            onRename()
                        },
                    )
                    DropdownMenuItem(
                        text = { Text(stringResource(R.string.hosts_edit_address)) },
                        onClick = {
                            menu = false
                            onEditAddress()
                        },
                    )
                    DropdownMenuItem(
                        text = {
                            Text(
                                text = stringResource(R.string.hosts_forget),
                                color = MaterialTheme.colorScheme.error,
                            )
                        },
                        onClick = {
                            menu = false
                            onForget()
                        },
                    )
                }
            }
        }
    }
}

/** A small tinted pill for the connected/current/connecting state. */
@Composable
private fun HostBadge(text: String, color: Color) {
    Surface(
        shape = RoundedCornerShape(50),
        color = color.copy(alpha = 0.14f),
        contentColor = color,
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(5.dp),
        ) {
            Box(
                modifier = Modifier
                    .size(6.dp)
                    .clip(CircleShape)
                    .background(color),
            )
            Text(
                text = text,
                style = MaterialTheme.typography.labelSmall,
                fontWeight = FontWeight.Medium,
                maxLines = 1,
            )
        }
    }
}

/** One capability as a quiet label, localised rather than an enum name. */
@Composable
private fun CapabilityChip(capability: Capability) {
    Surface(
        shape = RoundedCornerShape(8.dp),
        color = MaterialTheme.colorScheme.surfaceContainerHigh,
    ) {
        Text(
            text = stringResource(
                when (capability) {
                    Capability.MOUSE -> R.string.hosts_capability_mouse
                    Capability.KEYBOARD -> R.string.hosts_capability_keyboard
                    Capability.MEDIA -> R.string.hosts_capability_media
                },
            ),
            style = MaterialTheme.typography.labelSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.padding(horizontal = 8.dp, vertical = 3.dp),
        )
    }
}

/** The empty saved-Hosts list, still a card so the screen never reads as loose text. */
@Composable
private fun HostsEmptyCard() {
    HostsCard {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Surface(
                shape = CircleShape,
                color = MaterialTheme.colorScheme.surfaceContainerHigh,
                contentColor = MaterialTheme.colorScheme.onSurfaceVariant,
            ) {
                Icon(
                    imageVector = Icons.Filled.TouchApp,
                    contentDescription = null,
                    modifier = Modifier
                        .padding(12.dp)
                        .size(28.dp),
                )
            }
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    text = stringResource(R.string.hosts_empty_title),
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.Bold,
                )
                Text(
                    text = stringResource(R.string.hosts_empty),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
    }
}

/** Errors and pairing notices sit in a tinted banner, never as loose text. */
@Composable
private fun HostsBanner(
    text: String,
    container: Color,
    content: Color,
    tone: BannerTone,
    actionLabel: String? = null,
    onAction: (() -> Unit)? = null,
) {
    Surface(
        shape = RoundedCornerShape(16.dp),
        color = container,
        contentColor = content,
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Icon(
                imageVector = if (tone == BannerTone.ERROR) {
                    Icons.Filled.ErrorOutline
                } else {
                    Icons.Filled.Info
                },
                contentDescription = null,
                modifier = Modifier.size(18.dp),
            )
            Text(
                text = text,
                style = MaterialTheme.typography.bodySmall,
                modifier = Modifier.weight(1f),
            )
            if (actionLabel != null && onAction != null) {
                TextButton(
                    onClick = onAction,
                    contentPadding = PaddingValues(horizontal = 8.dp),
                ) {
                    Text(actionLabel)
                }
            }
        }
    }
}

private enum class BannerTone { ERROR, INFO }

/** The "Add a Host" card: QR first, manual address/code grouped below. */
@Composable
private fun AddHostCard(
    onScan: () -> Unit,
    onManualPair: (String, String) -> Boolean,
) {
    HostsCard {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Surface(
                shape = CircleShape,
                color = MaterialTheme.colorScheme.secondaryContainer,
                contentColor = MaterialTheme.colorScheme.onSecondaryContainer,
            ) {
                Icon(
                    imageVector = Icons.Filled.QrCodeScanner,
                    contentDescription = null,
                    modifier = Modifier
                        .padding(10.dp)
                        .size(24.dp),
                )
            }
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    text = stringResource(R.string.hosts_add),
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.Bold,
                )
                Text(
                    text = stringResource(R.string.hosts_add_hint),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant,
                )
            }
        }
        PairingForm(onScan = onScan, onManualPair = onManualPair)
    }
}

@Composable
private fun RenameHostDialog(
    initialName: String,
    host: String,
    onDismiss: () -> Unit,
    onSave: (String?) -> Unit,
) {
    var name by rememberSaveable(initialName) { mutableStateOf(initialName) }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.hosts_rename_title)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it },
                    modifier = Modifier.fillMaxWidth(),
                    label = { Text(stringResource(R.string.hosts_name)) },
                    singleLine = true,
                )
                Text(
                    text = stringResource(R.string.hosts_name_blank_hint),
                    style = MaterialTheme.typography.bodySmall,
                )
            }
        },
        confirmButton = {
            TextButton(
                onClick = {
                    onSave(customPairingName(name, host))
                },
            ) {
                Text(stringResource(R.string.action_save))
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text(stringResource(R.string.action_cancel))
            }
        },
    )
}

@Composable
private fun EditAddressDialog(
    initialHost: String,
    initialPort: String,
    onDismiss: () -> Unit,
    onSave: (HostAddress) -> Unit,
) {
    var host by rememberSaveable(initialHost) { mutableStateOf(initialHost) }
    var port by rememberSaveable(initialPort) { mutableStateOf(initialPort) }
    var invalid by rememberSaveable { mutableStateOf(false) }
    val save = {
        val address = HostAddress.parse("$host:$port")
        invalid = address == null
        // The dialog closes only through the caller after this validation;
        // invalid input keeps it open with the error visible.
        if (address != null) {
            onSave(address)
        }
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        title = { Text(stringResource(R.string.hosts_edit_address_title)) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(
                    value = host,
                    onValueChange = {
                        host = it
                        invalid = false
                    },
                    modifier = Modifier.fillMaxWidth(),
                    label = { Text(stringResource(R.string.hosts_host)) },
                    singleLine = true,
                    isError = invalid,
                )
                OutlinedTextField(
                    value = port,
                    onValueChange = {
                        port = it
                        invalid = false
                    },
                    modifier = Modifier.fillMaxWidth(),
                    label = { Text(stringResource(R.string.hosts_port)) },
                    singleLine = true,
                    isError = invalid,
                )
                if (invalid) {
                    Text(
                        text = stringResource(R.string.hosts_edit_address_invalid),
                        color = MaterialTheme.colorScheme.error,
                        style = MaterialTheme.typography.bodySmall,
                    )
                }
            }
        },
        confirmButton = {
            TextButton(onClick = save) {
                Text(stringResource(R.string.action_save))
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text(stringResource(R.string.action_cancel))
            }
        },
    )
}

@Composable
private fun lastSeenText(lastSeenAt: Long?, now: Long): String {
    val age = hostAge(lastSeenAt, now)
    val relative = when (age.bucket) {
        HostAgeBucket.NEVER -> stringResource(R.string.hosts_seen_never)
        HostAgeBucket.JUST_NOW -> stringResource(R.string.hosts_seen_just_now)
        HostAgeBucket.MINUTES -> stringResource(R.string.hosts_seen_minutes, age.amount)
        HostAgeBucket.HOURS -> stringResource(R.string.hosts_seen_hours, age.amount)
        HostAgeBucket.DAYS -> stringResource(R.string.hosts_seen_days, age.amount)
    }
    return stringResource(R.string.hosts_last_seen, relative)
}

@Composable
private fun PairingForm(
    onScan: () -> Unit,
    onManualPair: (String, String) -> Boolean,
) {
    var address by rememberSaveable { mutableStateOf(HostAddress.DEFAULT.text) }
    var code by rememberSaveable { mutableStateOf("") }
    var invalidAddress by rememberSaveable { mutableStateOf(false) }
    var invalidCode by rememberSaveable { mutableStateOf(false) }

    val attemptPair = {
        invalidAddress = HostAddress.parse(address) == null
        invalidCode = PairingCode.normalize(code) == null
        if (!invalidAddress && !invalidCode) {
            onManualPair(address, code)
        }
    }

    Button(onClick = onScan, modifier = Modifier.fillMaxWidth()) {
        Icon(
            imageVector = Icons.Filled.QrCodeScanner,
            contentDescription = null,
            modifier = Modifier.size(18.dp),
        )
        Spacer(Modifier.width(8.dp))
        Text(stringResource(R.string.pair_scan))
    }
    Text(
        text = stringResource(R.string.pair_or_manual),
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        textAlign = TextAlign.Center,
        modifier = Modifier.fillMaxWidth(),
    )
    OutlinedTextField(
        value = address,
        onValueChange = {
            address = it
            invalidAddress = false
        },
        modifier = Modifier.fillMaxWidth(),
        label = { Text(stringResource(R.string.session_host_address)) },
        singleLine = true,
        isError = invalidAddress,
        supportingText = if (invalidAddress) {
            { Text(stringResource(R.string.session_host_address_invalid)) }
        } else {
            null
        },
    )
    OutlinedTextField(
        value = code,
        onValueChange = {
            // Keep the raw digits; the visual transformation draws the
            // `123 456` grouping. Re-formatting the value here moved the
            // cursor and left stray spaces behind on backspace.
            code = it.filter { character -> character.isDigit() }
                .take(PairingCode.LENGTH)
            invalidCode = false
        },
        modifier = Modifier.fillMaxWidth(),
        label = { Text(stringResource(R.string.pair_code)) },
        singleLine = true,
        isError = invalidCode,
        visualTransformation = PairingCodeVisualTransformation,
        supportingText = {
            Text(
                stringResource(
                    if (invalidCode) {
                        R.string.pair_code_invalid
                    } else {
                        R.string.pair_code_hint
                    },
                ),
            )
        },
    )
    Text(
        text = stringResource(R.string.pair_manual_warning),
        style = MaterialTheme.typography.bodySmall,
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        textAlign = TextAlign.Center,
    )
    FilledTonalButton(onClick = attemptPair, modifier = Modifier.fillMaxWidth()) {
        Text(stringResource(R.string.pair_pair))
    }
}
