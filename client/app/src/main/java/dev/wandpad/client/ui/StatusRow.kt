package dev.wandpad.client.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.DarkMode
import androidx.compose.material.icons.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.LightMode
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import dev.wandpad.client.R
import dev.wandpad.client.session.SessionState

/**
 * The one-line Session status: connection state, RTT, theme toggle and the
 * optional Cancel action. It is also the way back to the Hosts screen.
 */
@Composable
internal fun StatusRow(
    state: SessionState,
    onHosts: (() -> Unit)? = null,
    onCancel: (() -> Unit)? = null,
    onThemeChange: (ThemeMode) -> Unit,
    compact: Boolean = false,
    modifier: Modifier = Modifier,
) {
    val accents = LocalWandpadAccents.current
    val color = when (state) {
        is SessionState.Connected -> accents.success
        is SessionState.Connecting -> accents.warning
        is SessionState.Busy -> accents.warning
        is SessionState.ConfirmIdentity -> accents.warning
        is SessionState.Disconnected -> accents.danger
    }
    val text = when (state) {
        is SessionState.Connected -> {
            val connected = stringResource(R.string.session_connected, state.hostName)
            val rtt = state.rttMs?.let { stringResource(R.string.session_rtt, it) }
            if (rtt == null) connected else "$connected · $rtt"
        }

        is SessionState.Connecting -> stringResource(R.string.session_connecting)
        is SessionState.Busy -> stringResource(R.string.session_busy_title, state.hostName)
        is SessionState.ConfirmIdentity -> stringResource(R.string.pair_identity_status)
        is SessionState.Disconnected -> stringResource(R.string.session_disconnected)
    }

    val buttonContentPadding = if (compact) {
        PaddingValues(horizontal = 8.dp, vertical = 4.dp)
    } else {
        ButtonDefaults.TextButtonContentPadding
    }

    // The status line itself is the way back to the saved-Hosts screen;
    // the separate Hosts button is gone.
    Row(
        modifier = modifier
            .fillMaxWidth()
            .padding(
                horizontal = if (compact) 8.dp else 16.dp,
                vertical = if (compact) 2.dp else 12.dp,
            ),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(if (compact) 6.dp else 8.dp),
    ) {
        val statusModifier = Modifier
            .weight(1f)
            .clip(RoundedCornerShape(10.dp))
            .then(
                if (onHosts != null) {
                    Modifier.clickable(role = Role.Button, onClick = onHosts)
                } else {
                    Modifier
                },
            )
            .padding(
                horizontal = if (compact) 2.dp else 6.dp,
                vertical = if (compact) 4.dp else 6.dp,
            )
        Row(
            modifier = statusModifier,
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(if (compact) 6.dp else 8.dp),
        ) {
            Box(
                modifier = Modifier
                    .size(if (compact) 8.dp else 10.dp)
                    .clip(CircleShape)
                    .background(color),
            )
            Text(
                text = text,
                style = if (compact) {
                    MaterialTheme.typography.labelMedium
                } else {
                    MaterialTheme.typography.bodyMedium
                },
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            if (onHosts != null) {
                Icon(
                    imageVector = Icons.Filled.KeyboardArrowRight,
                    contentDescription = null,
                    tint = MaterialTheme.colorScheme.onSurfaceVariant,
                    modifier = Modifier.size(if (compact) 16.dp else 18.dp),
                )
            }
        }
        val dark = LocalWandpadDark.current
        IconButton(
            onClick = {
                onThemeChange(if (dark) ThemeMode.LIGHT else ThemeMode.DARK)
            },
            modifier = Modifier.size(if (compact) 34.dp else 40.dp),
        ) {
            Icon(
                imageVector = if (dark) Icons.Filled.LightMode else Icons.Filled.DarkMode,
                contentDescription = stringResource(
                    if (dark) R.string.theme_light else R.string.theme_dark,
                ),
                tint = MaterialTheme.colorScheme.onSurfaceVariant,
                modifier = Modifier.size(if (compact) 18.dp else 20.dp),
            )
        }
        if (onCancel != null) {
            TextButton(
                onClick = onCancel,
                contentPadding = buttonContentPadding,
            ) {
                Text(stringResource(R.string.session_cancel_connection))
            }
        }
    }
}
