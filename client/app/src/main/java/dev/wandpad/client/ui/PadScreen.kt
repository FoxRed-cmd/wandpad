package dev.wandpad.client.ui

import androidx.annotation.StringRes
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowLeft
import androidx.compose.material.icons.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.filled.SwapVert
import androidx.compose.material.icons.filled.Swipe
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material.icons.filled.Vibration
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.IconToggleButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import dev.wandpad.client.R
import dev.wandpad.client.keyboard.KeyCap
import dev.wandpad.client.keyboard.KeyboardController
import dev.wandpad.client.keyboard.KeyboardLayouts
import dev.wandpad.client.keyboard.LockedModifierBar
import dev.wandpad.client.media.CompactMediaControls
import dev.wandpad.client.media.MediaScreenState
import dev.wandpad.client.pad.PadCommand
import dev.wandpad.client.pad.PadPreferences
import dev.wandpad.client.pad.PadView
import dev.wandpad.client.protocol.MediaAction
import dev.wandpad.client.session.SessionState
import kotlin.math.roundToInt

/** One Pad arrow: its Material icon and the TalkBack label it announces. */
private data class PadArrow(
    val icon: ImageVector,
    @StringRes val labelRes: Int,
)

/** The four Pad arrows, in [KeyboardLayouts.arrowRow] order. */
private val PAD_ARROWS = listOf(
    PadArrow(Icons.Filled.KeyboardArrowLeft, R.string.pad_arrow_left),
    PadArrow(Icons.Filled.KeyboardArrowUp, R.string.pad_arrow_up),
    PadArrow(Icons.Filled.KeyboardArrowDown, R.string.pad_arrow_down),
    PadArrow(Icons.Filled.KeyboardArrowRight, R.string.pad_arrow_right),
)

/**
 * The Pad surface: media, pad settings and arrows around the touch surface.
 *
 * In portrait the strip runs across the top and the arrows sit under the
 * Pad. In landscape the controls move into a narrow column on the left
 * and the Pad takes the rest of the screen, which is the space a thumb
 * actually needs.
 */
@Composable
internal fun PadScreen(
    state: SessionState.Connected,
    mediaState: MediaScreenState,
    preferences: PadPreferences,
    keyboardAvailable: Boolean,
    onShowHosts: () -> Unit,
    onPreferencesChange: (PadPreferences) -> Unit,
    onMedia: (MediaAction) -> Unit,
    onCommand: (PadCommand) -> Unit,
    controller: KeyboardController,
    landscape: Boolean,
    onThemeChange: (ThemeMode) -> Unit,
    modifier: Modifier = Modifier,
) {
    if (landscape) {
        BoxWithConstraints(modifier = modifier.padding(8.dp)) {
            val controlsWidth = (maxWidth * 0.38f).coerceIn(260.dp, 330.dp)
            Row(
                modifier = Modifier.fillMaxSize(),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Column(
                    modifier = Modifier
                        .width(controlsWidth)
                        .fillMaxHeight(),
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    // In landscape the status lives here instead of a full-width
                    // top bar, so the Pad can use the whole height.
                    StatusRow(
                        state = state,
                        onHosts = onShowHosts,
                        compact = true,
                        onThemeChange = onThemeChange,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    PadControlsHeader(
                        mediaState = mediaState,
                        preferences = preferences,
                        onPreferencesChange = onPreferencesChange,
                        onMedia = onMedia,
                        controller = controller,
                        compact = true,
                        modifier = Modifier.fillMaxWidth(),
                    )
                    Spacer(Modifier.weight(1f))
                    if (keyboardAvailable) {
                        PadArrowRow(
                            controller = controller,
                            modifier = Modifier.fillMaxWidth(),
                        )
                    }
                }
                PadSurface(
                    preferences = preferences,
                    keyboardAvailable = keyboardAvailable,
                    onCommand = onCommand,
                    modifier = Modifier
                        .weight(1f)
                        .fillMaxHeight(),
                )
            }
        }
    } else {
        Column(
            modifier = modifier.padding(horizontal = 8.dp, vertical = 4.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            PadControlsHeader(
                mediaState = mediaState,
                preferences = preferences,
                onPreferencesChange = onPreferencesChange,
                onMedia = onMedia,
                controller = controller,
                compact = false,
                modifier = Modifier.fillMaxWidth(),
            )
            PadSurface(
                preferences = preferences,
                keyboardAvailable = keyboardAvailable,
                onCommand = onCommand,
                modifier = Modifier
                    .weight(1f)
                    .fillMaxWidth(),
            )
            if (keyboardAvailable) {
                PadArrowRow(
                    controller = controller,
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        }
    }
}

/** Media, locked modifiers and settings, shared by the two Pad layouts. */
@Composable
private fun PadControlsHeader(
    mediaState: MediaScreenState,
    preferences: PadPreferences,
    onPreferencesChange: (PadPreferences) -> Unit,
    onMedia: (MediaAction) -> Unit,
    controller: KeyboardController,
    compact: Boolean,
    modifier: Modifier = Modifier,
) {
    val contentPadding = PaddingValues(
        horizontal = 8.dp,
        vertical = if (compact) 6.dp else 8.dp,
    )
    Column(
        modifier = modifier,
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        PanelCard(
            label = stringResource(R.string.pad_section_media),
            contentPadding = contentPadding,
            contentSpacing = 4.dp,
        ) {
            // Portrait keeps the six controls on one row; the narrow landscape
            // column keeps the documented 3×2 grid so it still fits.
            CompactMediaControls(
                state = mediaState,
                onAction = onMedia,
                modifier = Modifier.fillMaxWidth(),
                columns = if (compact) 3 else 6,
            )
        }
        // A modifier locked on the keyboard stays down for Shift+click, so the
        // Pad must show it and let a tap lift it; otherwise every Pad click is
        // silently modified.
        if (controller.state.locked.isNotEmpty()) {
            PanelCard(
                contentPadding = PaddingValues(horizontal = 8.dp, vertical = 6.dp),
            ) {
                LockedModifierBar(controller = controller)
            }
        }
        PanelCard(
            label = stringResource(R.string.pad_section_settings),
            contentPadding = contentPadding,
        ) {
            PadSettingsBar(
                preferences = preferences,
                onPreferencesChange = onPreferencesChange,
                modifier = Modifier.fillMaxWidth(),
            )
        }
    }
}

/**
 * The large touch surface in a quiet frame: a tonal inner area carries the
 * Pad and a small label marks it as a distinct region. The frame does not
 * change how PadView reads gestures; the inset is the only part it does not
 * receive.
 */
@Composable
private fun PadSurface(
    preferences: PadPreferences,
    keyboardAvailable: Boolean,
    onCommand: (PadCommand) -> Unit,
    modifier: Modifier = Modifier,
) {
    Surface(
        modifier = modifier,
        shape = RoundedCornerShape(20.dp),
        color = MaterialTheme.colorScheme.surfaceContainerLow,
        border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant),
    ) {
        Box(
            modifier = Modifier
                .fillMaxSize()
                .padding(5.dp)
                .clip(RoundedCornerShape(16.dp))
                .background(MaterialTheme.colorScheme.surfaceContainer),
        ) {
            AndroidView(
                factory = { context ->
                    PadView(context).also { view ->
                        view.updatePreferences(preferences)
                        view.pinchEnabled = keyboardAvailable
                        view.onCommand = onCommand
                    }
                },
                update = { view ->
                    view.updatePreferences(preferences)
                    view.pinchEnabled = keyboardAvailable
                    view.onCommand = onCommand
                },
                modifier = Modifier.fillMaxSize(),
            )
            // A hint for the eye only: PadView already announces itself as the
            // touch surface, so the duplicate label stays out of TalkBack.
            Text(
                text = stringResource(R.string.pad_section_touchpad),
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.7f),
                modifier = Modifier
                    .align(Alignment.TopStart)
                    .padding(10.dp)
                    .clearAndSetSemantics {},
            )
        }
    }
}

/**
 * One compact line for Pad tuning: a slider with its value and three lit icon
 * toggles. The old text buttons did not fit a phone width and hid inertia
 * entirely; icons keep every control visible and give on/off a clear state.
 */
@Composable
private fun PadSettingsBar(
    preferences: PadPreferences,
    onPreferencesChange: (PadPreferences) -> Unit,
    modifier: Modifier = Modifier,
) {
    Row(
        modifier = modifier,
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        SensitivityRow(
            preferences = preferences,
            onPreferencesChange = onPreferencesChange,
            modifier = Modifier.weight(1f),
        )
        PadToggles(
            preferences = preferences,
            onPreferencesChange = onPreferencesChange,
        )
    }
}

/**
 * The slider and its percentage. The thumb and track are customised because
 * the default expressive slider is too heavy for a single control line.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun SensitivityRow(
    preferences: PadPreferences,
    onPreferencesChange: (PadPreferences) -> Unit,
    modifier: Modifier = Modifier,
) {
    val percent = (preferences.sensitivity * 100).roundToInt()
    val sensitivityLabel = stringResource(R.string.pad_sensitivity, percent)
    val percentLabel = stringResource(R.string.pad_sensitivity_value, percent)
    Row(
        modifier = modifier,
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        Icon(
            imageVector = Icons.Filled.Tune,
            contentDescription = null,
            tint = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.size(18.dp),
        )
        Slider(
            value = preferences.sensitivity,
            onValueChange = { value ->
                // Rounding keeps the stored value at one decimal instead of a
                // binary fraction.
                val tenths = (value * 10f).roundToInt()
                onPreferencesChange(
                    preferences.copy(
                        sensitivity = (tenths / 10f).coerceIn(
                            PadPreferences.MIN_SENSITIVITY,
                            PadPreferences.MAX_SENSITIVITY,
                        ),
                    ),
                )
            },
            valueRange = PadPreferences.MIN_SENSITIVITY..PadPreferences.MAX_SENSITIVITY,
            modifier = Modifier
                .weight(1f)
                .semantics { contentDescription = sensitivityLabel },
            thumb = {
                // A plain round thumb reads better at this small size than the
                // tall expressive bar the default theme draws.
                Box(
                    modifier = Modifier
                        .size(18.dp)
                        .clip(CircleShape)
                        .background(MaterialTheme.colorScheme.primary),
                )
            },
            track = { sliderState ->
                SliderDefaults.Track(
                    sliderState = sliderState,
                    colors = SliderDefaults.colors(
                        activeTrackColor = MaterialTheme.colorScheme.primary,
                        inactiveTrackColor = MaterialTheme.colorScheme.surfaceContainerHighest,
                    ),
                    drawStopIndicator = null,
                )
            },
        )
        Text(
            text = percentLabel,
            style = MaterialTheme.typography.labelMedium,
            textAlign = TextAlign.End,
            modifier = Modifier.width(42.dp),
        )
    }
}

@Composable
private fun PadToggles(
    preferences: PadPreferences,
    onPreferencesChange: (PadPreferences) -> Unit,
) {
    Row(horizontalArrangement = Arrangement.spacedBy(2.dp)) {
        PadPreferenceToggle(
            icon = Icons.Filled.Vibration,
            checked = preferences.hapticsEnabled,
            onLabel = R.string.pad_haptics_on,
            offLabel = R.string.pad_haptics_off,
            onCheckedChange = { enabled ->
                onPreferencesChange(preferences.copy(hapticsEnabled = enabled))
            },
        )
        PadPreferenceToggle(
            icon = Icons.Filled.Swipe,
            checked = preferences.inertiaEnabled,
            onLabel = R.string.pad_inertia_on,
            offLabel = R.string.pad_inertia_off,
            onCheckedChange = { enabled ->
                onPreferencesChange(preferences.copy(inertiaEnabled = enabled))
            },
        )
        PadPreferenceToggle(
            icon = Icons.Filled.SwapVert,
            checked = preferences.invertScroll,
            onLabel = R.string.pad_scroll_invert_on,
            offLabel = R.string.pad_scroll_invert_off,
            onCheckedChange = { enabled ->
                onPreferencesChange(preferences.copy(invertScroll = enabled))
            },
        )
    }
}

/** A [PadToggle] whose accessibility label names its own on/off state. */
@Composable
private fun PadPreferenceToggle(
    icon: ImageVector,
    checked: Boolean,
    @StringRes onLabel: Int,
    @StringRes offLabel: Int,
    onCheckedChange: (Boolean) -> Unit,
) {
    PadToggle(
        icon = icon,
        checked = checked,
        label = stringResource(if (checked) onLabel else offLabel),
        onCheckedChange = onCheckedChange,
    )
}

/** A 40 dp icon toggle that is filled while on and bare while off. */
@Composable
private fun PadToggle(
    icon: ImageVector,
    checked: Boolean,
    label: String,
    onCheckedChange: (Boolean) -> Unit,
) {
    IconToggleButton(
        checked = checked,
        onCheckedChange = onCheckedChange,
        modifier = Modifier.size(40.dp),
        colors = IconButtonDefaults.iconToggleButtonColors(
            containerColor = Color.Transparent,
            contentColor = MaterialTheme.colorScheme.onSurfaceVariant,
            checkedContainerColor = MaterialTheme.colorScheme.primaryContainer,
            checkedContentColor = MaterialTheme.colorScheme.onPrimaryContainer,
        ),
    ) {
        Icon(
            imageVector = icon,
            contentDescription = label,
            modifier = Modifier.size(20.dp),
        )
    }
}

@Composable
private fun PadArrowRow(
    controller: KeyboardController,
    modifier: Modifier = Modifier,
) {
    PanelCard(
        modifier = modifier,
        contentPadding = PaddingValues(horizontal = 6.dp, vertical = 6.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            KeyboardLayouts.arrowRow().zip(PAD_ARROWS) { key, arrow ->
                KeyCap(
                    key = key,
                    controller = controller,
                    modifier = Modifier.weight(1f),
                    height = 44.dp,
                    corner = 12.dp,
                    contentDescription = stringResource(arrow.labelRes),
                    icon = arrow.icon,
                )
            }
        }
    }
}
