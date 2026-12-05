package dev.wandpad.client

import android.Manifest
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.content.pm.PackageManager
import android.os.Build
import android.os.Bundle
import android.os.IBinder
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import dev.wandpad.client.keyboard.KeyboardController
import dev.wandpad.client.keyboard.KeyboardLocale
import dev.wandpad.client.keyboard.KeyboardPanel
import dev.wandpad.client.keyboard.KeyboardSettings
import dev.wandpad.client.keyboard.LockedModifierBar
import dev.wandpad.client.pad.PadCommand
import dev.wandpad.client.pad.PadPreferences
import dev.wandpad.client.pad.PadSettings
import dev.wandpad.client.pad.PadView
import dev.wandpad.client.protocol.Capability
import dev.wandpad.client.session.Fingerprint
import dev.wandpad.client.session.HostAddress
import dev.wandpad.client.session.HostSettings
import dev.wandpad.client.session.SessionService
import dev.wandpad.client.session.SessionState
import kotlin.math.roundToInt

class MainActivity : ComponentActivity() {
    private var sessionBinder by mutableStateOf<SessionService.LocalBinder?>(null)
    private var binding = false

    private val serviceConnection = object : ServiceConnection {
        override fun onServiceConnected(name: ComponentName?, service: IBinder?) {
            sessionBinder = service as? SessionService.LocalBinder
        }

        override fun onServiceDisconnected(name: ComponentName?) {
            sessionBinder = null
        }
    }

    private val notifications = registerForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) { /* The Session works either way; the notification is just less visible. */ }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        requestNotificationPermission()
        val initialHost = HostSettings.load(this)
        val initialAddress = initialHost.text
        val initialFingerprint = HostSettings.loadFingerprint(this, initialHost)?.display ?: ""
        setContent {
            MaterialTheme {
                Surface(modifier = Modifier.fillMaxSize()) {
                    SessionScreen(
                        binder = sessionBinder,
                        initialAddress = initialAddress,
                        initialFingerprint = initialFingerprint,
                        fingerprintFor = ::storedFingerprint,
                        onConnect = ::connect,
                    )
                }
            }
        }
    }

    override fun onStart() {
        super.onStart()
        // Also the resume path: if Android destroyed the service while the
        // app was backgrounded, this start request reaches onStartCommand and
        // reconnects instead of leaving a bind-only service on a spinner.
        startSession()
        if (!binding) {
            binding = bindService(
                Intent(this, SessionService::class.java),
                serviceConnection,
                Context.BIND_AUTO_CREATE,
            )
        }
    }

    override fun onStop() {
        if (binding) {
            unbindService(serviceConnection)
            binding = false
        }
        sessionBinder = null
        super.onStop()
    }

    private fun startSession() {
        startForegroundService(Intent(this, SessionService::class.java))
    }

    /** Save a valid address and use the pinned identity, then ask the service to connect. */
    private fun connect(address: String, fingerprint: String): Boolean {
        val parsedAddress = HostAddress.parse(address) ?: return false
        val parsedFingerprint = Fingerprint.parse(fingerprint) ?: return false
        HostSettings.save(this, parsedAddress)
        // A first pin or an explicitly changed field is a user action; the
        // prefilled value for an unchanged address only verifies the stored pin.
        HostSettings.saveFingerprintIfChanged(this, parsedAddress, parsedFingerprint)
        startSession()
        return true
    }

    /** The stored pin for [address], shown when the address field changes. */
    private fun storedFingerprint(address: String): String =
        HostAddress.parse(address)
            ?.let { HostSettings.loadFingerprint(this, it) }
            ?.display
            ?: ""

    private fun requestNotificationPermission() {
        if (
            Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
            checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) !=
            PackageManager.PERMISSION_GRANTED
        ) {
            notifications.launch(Manifest.permission.POST_NOTIFICATIONS)
        }
    }
}

private enum class SessionMode {
    PAD,
    KEYBOARD,
}

@Composable
private fun SessionModeToggle(
    mode: SessionMode,
    onModeChange: (SessionMode) -> Unit,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        for ((value, label) in listOf(
            SessionMode.PAD to R.string.keyboard_tab_pad,
            SessionMode.KEYBOARD to R.string.keyboard_tab_keyboard,
        )) {
            TextButton(onClick = { onModeChange(value) }) {
                Text(
                    text = stringResource(label),
                    fontWeight = if (mode == value) FontWeight.Bold else FontWeight.Normal,
                )
            }
        }
    }
}

@Composable
fun SessionScreen(
    binder: SessionService.LocalBinder?,
    initialAddress: String,
    initialFingerprint: String,
    fingerprintFor: (String) -> String,
    onConnect: (String, String) -> Boolean,
    modifier: Modifier = Modifier,
) {
    val state = if (binder == null) {
        SessionState.Connecting
    } else {
        binder.sessionState.collectAsState().value
    }
    var address by rememberSaveable { mutableStateOf(initialAddress) }
    var fingerprint by rememberSaveable { mutableStateOf(initialFingerprint) }
    var invalidAddress by rememberSaveable { mutableStateOf(false) }
    var invalidFingerprint by rememberSaveable { mutableStateOf(false) }
    var mode by rememberSaveable { mutableStateOf(SessionMode.PAD) }
    val context = LocalContext.current
    val padSettings = remember(context) { PadSettings.from(context) }
    var padPreferences by remember { mutableStateOf(padSettings.load()) }
    val keyboardSettings = remember(context) { KeyboardSettings.from(context) }
    var keyboardLocale by remember { mutableStateOf(keyboardSettings.loadLocale()) }

    // The callback reads the latest binder so a reconnection does not leave the
    // controller attached to a dead service.
    val currentBinder by rememberUpdatedState(binder)
    val keyboardController = remember {
        KeyboardController { transitions ->
            val target = currentBinder
            transitions.forEach { target?.send(PadCommand.Key(it.code.value, it.down)) }
        }
    }

    // Backgrounding, rotation and a lost Session all release every key. The
    // Host also releases on disconnect; this is the defensive Client half.
    val lifecycleOwner = LocalLifecycleOwner.current
    DisposableEffect(lifecycleOwner) {
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_STOP) {
                keyboardController.releaseAll()
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose {
            lifecycleOwner.lifecycle.removeObserver(observer)
            keyboardController.releaseAll()
        }
    }
    LaunchedEffect(state) {
        if (state !is SessionState.Connected) {
            keyboardController.releaseAll()
        }
    }

    val attemptConnect = {
        invalidAddress = HostAddress.parse(address) == null
        invalidFingerprint = Fingerprint.parse(fingerprint) == null
        if (!invalidAddress && !invalidFingerprint) {
            onConnect(address, fingerprint)
        }
    }

    Column(
        modifier = modifier
            .fillMaxSize()
            .systemBarsPadding(),
    ) {
        StatusRow(state)
        when (state) {
            is SessionState.Connected -> {
                val keyboardAvailable = Capability.KEYBOARD in state.capabilities
                if (keyboardAvailable) {
                    SessionModeToggle(
                        mode = mode,
                        onModeChange = { next ->
                            if (next == SessionMode.PAD) {
                                // Keep a locked modifier down for Shift+click,
                                // but do not leave a held letter behind.
                                keyboardController.releaseTemporary()
                            }
                            mode = next
                        },
                    )
                }
                if (keyboardAvailable && mode == SessionMode.KEYBOARD) {
                    KeyboardPanel(
                        locale = keyboardLocale,
                        onLocaleChange = { locale ->
                            keyboardLocale = locale
                            keyboardSettings.saveLocale(locale)
                        },
                        controller = keyboardController,
                        modifier = Modifier
                            .weight(1f)
                            .fillMaxWidth(),
                    )
                } else {
                    // A modifier locked on the keyboard stays down for
                    // Shift+click, so the Pad must show it and let a tap lift
                    // it; otherwise every Pad click is silently modified.
                    LockedModifierBar(controller = keyboardController)
                    PadSurface(
                        preferences = padPreferences,
                        keyboardAvailable = keyboardAvailable,
                        onPreferencesChange = { updated ->
                            padPreferences = updated
                            padSettings.save(updated)
                        },
                        onCommand = { binder?.send(it) },
                        modifier = Modifier
                            .weight(1f)
                            .fillMaxWidth()
                            .padding(start = 12.dp, end = 12.dp, bottom = 12.dp),
                    )
                }
            }

            is SessionState.Connecting -> Centered {
                ConnectionForm(
                    address = address,
                    fingerprint = fingerprint,
                    invalidAddress = invalidAddress,
                    invalidFingerprint = invalidFingerprint,
                    onAddressChange = {
                        address = it
                        fingerprint = fingerprintFor(it)
                        invalidAddress = false
                        invalidFingerprint = false
                    },
                    onFingerprintChange = {
                        fingerprint = it
                        invalidFingerprint = false
                    },
                    onConnect = attemptConnect,
                )
                CircularProgressIndicator()
                Text(
                    text = stringResource(R.string.session_connecting),
                    style = MaterialTheme.typography.bodyLarge,
                )
            }

            is SessionState.Disconnected -> Centered {
                Text(
                    text = state.message,
                    style = MaterialTheme.typography.bodyLarge,
                    textAlign = TextAlign.Center,
                )
                ConnectionForm(
                    address = address,
                    fingerprint = fingerprint,
                    invalidAddress = invalidAddress,
                    invalidFingerprint = invalidFingerprint,
                    onAddressChange = {
                        address = it
                        fingerprint = fingerprintFor(it)
                        invalidAddress = false
                        invalidFingerprint = false
                    },
                    onFingerprintChange = {
                        fingerprint = it
                        invalidFingerprint = false
                    },
                    onConnect = attemptConnect,
                )
            }
        }
    }
}

@Composable
private fun ConnectionForm(
    address: String,
    fingerprint: String,
    invalidAddress: Boolean,
    invalidFingerprint: Boolean,
    onAddressChange: (String) -> Unit,
    onFingerprintChange: (String) -> Unit,
    onConnect: () -> Unit,
) {
    OutlinedTextField(
        value = address,
        onValueChange = onAddressChange,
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
        value = fingerprint,
        onValueChange = onFingerprintChange,
        modifier = Modifier.fillMaxWidth(),
        label = { Text(stringResource(R.string.session_host_fingerprint)) },
        singleLine = true,
        isError = invalidFingerprint,
        supportingText = {
            Text(
                stringResource(
                    if (invalidFingerprint) {
                        R.string.session_host_fingerprint_invalid
                    } else {
                        R.string.session_host_fingerprint_hint
                    },
                ),
            )
        },
    )
    Text(
        text = stringResource(R.string.session_hint),
        style = MaterialTheme.typography.bodySmall,
        textAlign = TextAlign.Center,
    )
    Button(onClick = onConnect) {
        Text(stringResource(R.string.session_connect))
    }
}

@Composable
private fun StatusRow(state: SessionState) {
    val color = when (state) {
        is SessionState.Connected -> Color(0xFF3DDC84)
        is SessionState.Connecting -> Color(0xFFFFB300)
        is SessionState.Disconnected -> Color(0xFFFF5252)
    }
    val text = when (state) {
        is SessionState.Connected -> {
            val connected = stringResource(R.string.session_connected, state.hostName)
            val rtt = state.rttMs?.let { stringResource(R.string.session_rtt, it) }
            if (rtt == null) connected else "$connected · $rtt"
        }

        is SessionState.Connecting -> stringResource(R.string.session_connecting)
        is SessionState.Disconnected -> stringResource(R.string.session_disconnected)
    }

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Box(
            modifier = Modifier
                .size(10.dp)
                .clip(CircleShape)
                .background(color),
        )
        Text(text = text, style = MaterialTheme.typography.bodyMedium)
    }
}

@Composable
private fun PadSurface(
    preferences: PadPreferences,
    keyboardAvailable: Boolean,
    onPreferencesChange: (PadPreferences) -> Unit,
    onCommand: (PadCommand) -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(modifier = modifier) {
        PadControls(preferences = preferences, onPreferencesChange = onPreferencesChange)
        Box(
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth()
                .clip(RoundedCornerShape(24.dp))
                .background(MaterialTheme.colorScheme.surfaceVariant),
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
        }
    }
}

@Composable
private fun PadControls(
    preferences: PadPreferences,
    onPreferencesChange: (PadPreferences) -> Unit,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        TextButton(
            onClick = { onPreferencesChange(preferences.withSensitivityDelta(-1)) },
            contentPadding = PaddingValues(horizontal = 4.dp),
        ) {
            Text(stringResource(R.string.pad_sensitivity_decrease))
        }
        Text(
            text = stringResource(
                R.string.pad_sensitivity,
                (preferences.sensitivity * 100).roundToInt(),
            ),
            style = MaterialTheme.typography.bodySmall,
        )
        TextButton(
            onClick = { onPreferencesChange(preferences.withSensitivityDelta(1)) },
            contentPadding = PaddingValues(horizontal = 4.dp),
        ) {
            Text(stringResource(R.string.pad_sensitivity_increase))
        }
        Spacer(Modifier.weight(1f))
        TextButton(
            onClick = {
                onPreferencesChange(
                    preferences.copy(hapticsEnabled = !preferences.hapticsEnabled),
                )
            },
            contentPadding = PaddingValues(horizontal = 4.dp),
        ) {
            Text(
                stringResource(
                    if (preferences.hapticsEnabled) {
                        R.string.pad_haptics_on
                    } else {
                        R.string.pad_haptics_off
                    },
                ),
                style = MaterialTheme.typography.bodySmall,
            )
        }
        TextButton(
            onClick = {
                onPreferencesChange(
                    preferences.copy(inertiaEnabled = !preferences.inertiaEnabled),
                )
            },
            contentPadding = PaddingValues(horizontal = 4.dp),
        ) {
            Text(
                stringResource(
                    if (preferences.inertiaEnabled) {
                        R.string.pad_inertia_on
                    } else {
                        R.string.pad_inertia_off
                    },
                ),
                style = MaterialTheme.typography.bodySmall,
            )
        }
    }
}

@Composable
private fun Centered(content: @Composable () -> Unit) {
    Column(
        modifier = Modifier
            .fillMaxSize()
            .padding(32.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(16.dp, Alignment.CenterVertically),
    ) {
        content()
    }
}

@Preview(showBackground = true)
@Composable
private fun SessionScreenPreview() {
    MaterialTheme {
        SessionScreen(
            binder = null,
            initialAddress = HostAddress.DEFAULT.text,
            initialFingerprint = "",
            fingerprintFor = { "" },
            onConnect = { _, _ -> true },
        )
    }
}
