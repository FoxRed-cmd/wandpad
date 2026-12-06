package dev.wandpad.client

import android.Manifest
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.IBinder
import android.util.Log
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
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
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
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.journeyapps.barcodescanner.ScanContract
import com.journeyapps.barcodescanner.ScanOptions
import dev.wandpad.client.keyboard.KeyboardController
import dev.wandpad.client.keyboard.KeyboardLocale
import dev.wandpad.client.keyboard.KeyboardPanel
import dev.wandpad.client.keyboard.KeyboardSettings
import dev.wandpad.client.keyboard.LockedModifierBar
import dev.wandpad.client.keyboard.TextFieldState
import dev.wandpad.client.keyboard.TextSend
import dev.wandpad.client.media.MediaPanel
import dev.wandpad.client.media.MediaScreenState
import dev.wandpad.client.pad.PadCommand
import dev.wandpad.client.pad.PadPreferences
import dev.wandpad.client.pad.PadSettings
import dev.wandpad.client.pad.PadView
import dev.wandpad.client.protocol.Capability
import dev.wandpad.client.session.AndroidKeystoreSecretStore
import dev.wandpad.client.session.DataStorePairingStorage
import dev.wandpad.client.session.HostAddress
import dev.wandpad.client.session.HostAgeBucket
import dev.wandpad.client.session.PairingCode
import dev.wandpad.client.session.PairingLink
import dev.wandpad.client.session.PairingMetadata
import dev.wandpad.client.session.hostAge
import dev.wandpad.client.session.PairingLinkResult
import dev.wandpad.client.session.PairingRequest
import dev.wandpad.client.session.PairingStore
import dev.wandpad.client.session.SessionEnd
import dev.wandpad.client.session.SessionService
import dev.wandpad.client.session.SessionState
import dev.wandpad.client.session.TakeoverPhase
import dev.wandpad.client.update.Release
import dev.wandpad.client.update.ReleaseUrl
import dev.wandpad.client.update.UpdateDecision
import dev.wandpad.client.update.UpdateDismissal
import dev.wandpad.client.update.UpdateOutcome
import kotlin.math.roundToInt

class MainActivity : ComponentActivity() {
    private var sessionBinder by mutableStateOf<SessionService.LocalBinder?>(null)
    private var pairingMessage by mutableStateOf<String?>(null)
    private var binding = false

    private val serviceConnection = object : ServiceConnection {
        override fun onServiceConnected(name: ComponentName?, service: IBinder?) {
            val binder = service as? SessionService.LocalBinder ?: return
            sessionBinder = binder
            // A bind-only service must decide for itself whether a stored
            // Pairing needs a foreground Session. No Pairing means the form.
            binder.resume()
        }

        override fun onServiceDisconnected(name: ComponentName?) {
            sessionBinder = null
        }
    }

    private val notifications = registerForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) { /* The Session works either way; the notification is just less visible. */ }

    private val cameraPermission = registerForActivityResult(
        ActivityResultContracts.RequestPermission(),
    ) { granted ->
        if (granted) {
            launchScanner()
        } else {
            pairingMessage = getString(R.string.pair_camera_denied)
        }
    }

    private val scanner = registerForActivityResult(ScanContract()) { result ->
        val contents = result.contents
        if (contents.isNullOrBlank()) {
            // The user backed out of the scanner; the manual path stays.
            return@registerForActivityResult
        }
        when (val parsed = PairingLink.parse(contents)) {
            is PairingLinkResult.Ok -> startPairing(parsed.offer.toRequest())
            is PairingLinkResult.Invalid -> pairingMessage = parsed.reason
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        requestNotificationPermission()
        setContent {
            val store = remember {
                PairingStore(
                    DataStorePairingStorage(applicationContext),
                    AndroidKeystoreSecretStore(applicationContext),
                )
            }
            var hosts by remember { mutableStateOf<List<PairingMetadata>>(emptyList()) }
            var currentId by remember { mutableStateOf<String?>(null) }
            val binder = sessionBinder
            val revisionFlow = remember(binder) {
                binder?.savedHostsRevision ?: kotlinx.coroutines.flow.MutableStateFlow(0)
            }
            val revision by revisionFlow.collectAsState()
            LaunchedEffect(binder, revision) {
                hosts = runCatching { store.list() }.getOrDefault(emptyList())
                currentId = runCatching { store.currentId() }.getOrNull()
            }
            MaterialTheme {
                Surface(modifier = Modifier.fillMaxSize()) {
                    SessionScreen(
                        binder = binder,
                        hosts = hosts,
                        currentId = currentId,
                        pairingMessage = pairingMessage,
                        onScan = ::scan,
                        onManualPair = ::manualPair,
                        onReconnect = ::startSession,
                        onSelectHost = { id -> binder?.switchHost(id) },
                        onForgetHost = { id -> binder?.forgetHost(id) },
                    )
                }
            }
        }
    }

    override fun onStart() {
        super.onStart()
        // Bind only. [SessionService.resume] goes foreground only when a
        // stored Pairing exists; a cold start without one must never start
        // and immediately stop a foreground service (the CP2 ANR).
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
        // The button is only shown once a Pairing exists; resume starts the
        // foreground Session and connects. The bound service already owns the
        // saved credential.
        sessionBinder?.resume()
    }

    private fun scan() {
        if (checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) {
            launchScanner()
        } else {
            cameraPermission.launch(Manifest.permission.CAMERA)
        }
    }

    private fun launchScanner() {
        val options = ScanOptions()
            .setDesiredBarcodeFormats(ScanOptions.QR_CODE)
            .setPrompt(getString(R.string.pair_scan_prompt))
            .setBeepEnabled(false)
            .setOrientationLocked(true)
        scanner.launch(options)
    }

    /**
     * The manual path has no fingerprint yet: it is TOFU plus Host approval.
     * The UI shows that warning and the Client pins the identity only after a
     * successful pair_result.
     */
    private fun manualPair(address: String, code: String): Boolean {
        val parsedAddress = HostAddress.parse(address)
        if (parsedAddress == null) {
            return false
        }
        val normalisedCode = PairingCode.normalize(code) ?: return false
        startPairing(
            PairingRequest(
                address = parsedAddress,
                token = normalisedCode,
                fingerprint = null,
                hostName = parsedAddress.host,
            ),
        )
        return true
    }

    private fun startPairing(request: PairingRequest) {
        pairingMessage = null
        startForegroundService(SessionService.pairIntent(this, request))
    }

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
    MEDIA,
}

@Composable
private fun SessionModeToggle(
    mode: SessionMode,
    keyboardAvailable: Boolean,
    onModeChange: (SessionMode) -> Unit,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        val tabs = buildList {
            add(SessionMode.PAD to R.string.keyboard_tab_pad)
            if (keyboardAvailable) {
                add(SessionMode.KEYBOARD to R.string.keyboard_tab_keyboard)
            }
            // The Media tab stays visible without the Capability: its screen
            // explains why the controls are disabled.
            add(SessionMode.MEDIA to R.string.media_tab)
        }
        for ((value, label) in tabs) {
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
    hosts: List<PairingMetadata>,
    currentId: String?,
    pairingMessage: String?,
    onScan: () -> Unit,
    onManualPair: (String, String) -> Boolean,
    onReconnect: () -> Unit,
    onSelectHost: (String) -> Unit,
    onForgetHost: (String) -> Unit,
    modifier: Modifier = Modifier,
) {
    val state = if (binder == null) {
        SessionState.Connecting
    } else {
        binder.sessionState.collectAsState().value
    }
    var showHosts by rememberSaveable { mutableStateOf(false) }
    val hasPaired = hosts.isNotEmpty() || currentId != null
    var mode by rememberSaveable { mutableStateOf(SessionMode.PAD) }
    val context = LocalContext.current
    val padSettings = remember(context) { PadSettings.from(context) }
    var padPreferences by remember { mutableStateOf(padSettings.load()) }
    val keyboardSettings = remember(context) { KeyboardSettings.from(context) }
    var keyboardLocale by remember { mutableStateOf(keyboardSettings.loadLocale()) }
    // The draft survives Pad/Keyboard switches and live text_full flips. Send
    // is the only place a `text` Command is produced: one per click.
    var textField by remember { mutableStateOf(TextFieldState()) }
    val connected = state as? SessionState.Connected
    LaunchedEffect(connected?.textFull) {
        if (connected != null) {
            textField = textField.capabilityChanged(connected.textFull)
        }
    }
    LaunchedEffect(connected?.textError) {
        if (connected != null) {
            val error = connected.textError
            textField = if (error.isNullOrBlank()) {
                textField.errorResolved()
            } else {
                textField.hostFailed(error)
            }
        }
    }

    // The checker belongs to the Application, not to this screen: rotating or
    // recreating the Activity reuses the same cache and OkHttp client. The app
    // never downloads or installs an APK; the banner only opens the GitHub
    // release page in the user's browser.
    val app = context.applicationContext as? WandpadApplication
    val updateChecker = remember(app) { app?.updateCheckerProvider?.checker }
    val dismissal = remember(context) { UpdateDismissal.from(context) }
    var dismissedVersion by remember { mutableStateOf(dismissal.dismissedVersion()) }
    var updateNotice by remember { mutableStateOf<Release?>(null) }
    LaunchedEffect(updateChecker) {
        val outcome = updateChecker?.check(BuildConfig.VERSION_NAME) ?: return@LaunchedEffect
        if (outcome is UpdateOutcome.Failed) {
            Log.w("WandpadUpdate", "Update check failed: ${outcome.reason}")
        }
        updateNotice = UpdateDecision.notice(outcome, dismissedVersion)
    }

    // One description of the saved-Hosts surface, shared by the Connected,
    // Busy and Disconnected states instead of three near-identical calls.
    val hostsActions = HostsScreenActions(
        onScan = onScan,
        onManualPair = onManualPair,
        onSelect = { id ->
            showHosts = false
            onSelectHost(id)
        },
        onForget = onForgetHost,
        onReconnect = onReconnect,
    )
    val hostsView: @Composable (
        isConnected: Boolean,
        message: String?,
        canReconnect: Boolean,
        onBack: (() -> Unit)?,
    ) -> Unit = { isConnected, message, canReconnect, onBack ->
        HostsScreen(
            state = HostsScreenState(
                hosts = hosts,
                currentId = currentId,
                isConnected = isConnected,
                pairingMessage = pairingMessage,
                message = message,
                canReconnect = canReconnect,
            ),
            actions = hostsActions.copy(onBack = onBack),
        )
    }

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
            textField = textField.errorResolved()
        }
    }

    Column(
        modifier = modifier
            .fillMaxSize()
            .systemBarsPadding(),
    ) {
        StatusRow(
            state,
            onHosts = if (state is SessionState.Connected || state is SessionState.Busy) {
                { showHosts = true }
            } else {
                null
            },
        )
        updateNotice?.let { notice ->
            UpdateBanner(
                notice = notice,
                onOpen = {
                    // Defence in depth: the checker already rejected anything
                    // but the Wandpad GitHub releases page.
                    if (ReleaseUrl.isAllowed(notice.url)) {
                        runCatching {
                            context.startActivity(
                                Intent(Intent.ACTION_VIEW, Uri.parse(notice.url)),
                            )
                        }
                    }
                },
                onDismiss = {
                    val version = notice.version.toString()
                    dismissal.dismiss(version)
                    dismissedVersion = version
                    updateNotice = null
                },
            )
        }
        // A key/button/scroll/media failure is not a text problem: show it
        // beside the Session, not in the text field.
        val sessionNotice = (state as? SessionState.Connected)?.notice
        if (!sessionNotice.isNullOrBlank()) {
            Text(
                text = stringResource(R.string.session_input_error, sessionNotice),
                color = MaterialTheme.colorScheme.error,
                style = MaterialTheme.typography.bodySmall,
                modifier = Modifier.padding(horizontal = 16.dp, vertical = 4.dp),
            )
        }
        when (state) {
            is SessionState.Connected -> if (showHosts) {
                hostsView(true, null, false, { showHosts = false })
            } else {
                val keyboardAvailable = Capability.KEYBOARD in state.capabilities
                val mediaState = MediaScreenState.from(state.capabilities)
                val effectiveMode = if (mode == SessionMode.KEYBOARD && !keyboardAvailable) {
                    SessionMode.PAD
                } else {
                    mode
                }
                SessionModeToggle(
                    mode = effectiveMode,
                    keyboardAvailable = keyboardAvailable,
                    onModeChange = { next ->
                        if (effectiveMode == SessionMode.KEYBOARD && next != SessionMode.KEYBOARD) {
                            // Keep a locked modifier down for Shift+click,
                            // but do not leave a held letter behind.
                            keyboardController.releaseTemporary()
                        }
                        mode = next
                    },
                )
                when {
                    effectiveMode == SessionMode.KEYBOARD -> KeyboardPanel(
                        locale = keyboardLocale,
                        onLocaleChange = { locale ->
                            keyboardLocale = locale
                            keyboardSettings.saveLocale(locale)
                        },
                        controller = keyboardController,
                        textField = textField,
                        onTextChange = { textField = textField.edit(it) },
                        onSend = {
                            val (next, result) = textField.submit()
                            textField = next
                            if (result is TextSend.Send) {
                                binder?.sendText(result.text)
                            }
                        },
                        modifier = Modifier
                            .weight(1f)
                            .fillMaxWidth(),
                    )

                    effectiveMode == SessionMode.MEDIA -> {
                        // A modifier locked on the keyboard stays down, so the
                        // Media screen must expose the same bar that lets a tap
                        // lift it; otherwise it is stranded at the Host.
                        LockedModifierBar(controller = keyboardController)
                        MediaPanel(
                            state = mediaState,
                            onAction = { binder?.sendMedia(it) },
                            modifier = Modifier
                                .weight(1f)
                                .fillMaxWidth(),
                        )
                    }

                    else -> {
                        // A modifier locked on the keyboard stays down for
                        // Shift+click, so the Pad must show it and let a tap
                        // lift it; otherwise every Pad click is silently
                        // modified.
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
            }

            is SessionState.Connecting -> Centered {
                CircularProgressIndicator()
                Text(
                    text = stringResource(R.string.session_connecting),
                    style = MaterialTheme.typography.bodyLarge,
                )
            }

            is SessionState.Busy -> if (showHosts) {
                hostsView(false, null, false, { showHosts = false })
            } else {
                Centered {
                    Text(
                        text = stringResource(R.string.session_busy_title, state.hostName),
                        style = MaterialTheme.typography.titleMedium,
                        textAlign = TextAlign.Center,
                    )
                    Text(
                        text = stringResource(R.string.session_busy_reason, state.reason),
                        style = MaterialTheme.typography.bodyMedium,
                        textAlign = TextAlign.Center,
                    )
                    if (state.phase == TakeoverPhase.DENIED) {
                        Text(
                            text = stringResource(R.string.session_busy_denied),
                            color = MaterialTheme.colorScheme.error,
                            style = MaterialTheme.typography.bodySmall,
                            textAlign = TextAlign.Center,
                        )
                    }
                    if (state.phase == TakeoverPhase.REQUESTING) {
                        CircularProgressIndicator()
                        Text(
                            text = stringResource(R.string.session_busy_requesting),
                            style = MaterialTheme.typography.bodySmall,
                        )
                    } else {
                        // IN_USE and DENIED both allow another attempt.
                        Button(onClick = { binder?.requestTakeover() }) {
                            Text(stringResource(R.string.session_busy_request))
                        }
                    }
                    TextButton(onClick = { showHosts = true }) {
                        Text(stringResource(R.string.session_hosts_button))
                    }
                }
            }

            is SessionState.Disconnected -> hostsView(
                false,
                state.message,
                hasPaired && state.end != SessionEnd.REJECTED,
                null,
            )

            is SessionState.ConfirmIdentity -> Centered {
                Text(
                    text = stringResource(R.string.pair_identity_title, state.hostName),
                    style = MaterialTheme.typography.titleMedium,
                    textAlign = TextAlign.Center,
                )
                Text(
                    text = state.fingerprint.display,
                    style = MaterialTheme.typography.bodyMedium,
                    fontFamily = FontFamily.Monospace,
                    textAlign = TextAlign.Center,
                )
                Text(
                    text = stringResource(R.string.pair_identity_warning),
                    style = MaterialTheme.typography.bodySmall,
                    textAlign = TextAlign.Center,
                )
                Button(
                    onClick = { binder?.confirmPairing() },
                    modifier = Modifier.fillMaxWidth(),
                ) {
                    Text(stringResource(R.string.pair_identity_confirm))
                }
                TextButton(onClick = { binder?.cancelPairing() }) {
                    Text(stringResource(R.string.pair_identity_cancel))
                }
            }
        }
    }
}

/** Everything the Hosts screen displays. */
private data class HostsScreenState(
    val hosts: List<PairingMetadata>,
    val currentId: String?,
    val isConnected: Boolean,
    val pairingMessage: String?,
    val message: String? = null,
    val canReconnect: Boolean = false,
)

/** Everything the Hosts screen can ask the Activity to do. */
private data class HostsScreenActions(
    val onScan: () -> Unit,
    val onManualPair: (String, String) -> Boolean,
    val onSelect: (String) -> Unit,
    val onForget: (String) -> Unit,
    val onReconnect: () -> Unit = {},
    val onBack: (() -> Unit)? = null,
)

/**
 * The Hosts screen: saved Pairings, last-seen state, capabilities, switch and
 * forget. Adding a Host is the same QR/manual pairing flow as #8; a successful
 * pair writes the new record and the list reloads.
 */
@Composable
private fun HostsScreen(
    state: HostsScreenState,
    actions: HostsScreenActions,
) {
    val hosts = state.hosts
    val currentId = state.currentId
    val isConnected = state.isConnected
    val pairingMessage = state.pairingMessage
    val message = state.message
    val canReconnect = state.canReconnect
    val onScan = actions.onScan
    val onManualPair = actions.onManualPair
    val onSelect = actions.onSelect
    val onForget = actions.onForget
    val onReconnect = actions.onReconnect
    val onBack = actions.onBack

    val now = System.currentTimeMillis()
    Column(
        modifier = Modifier
            .fillMaxSize()
            .verticalScroll(rememberScrollState())
            .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = stringResource(R.string.hosts_title),
                style = MaterialTheme.typography.titleLarge,
            )
            Spacer(Modifier.weight(1f))
            if (onBack != null) {
                TextButton(onClick = onBack) {
                    Text(stringResource(R.string.pair_identity_cancel))
                }
            }
        }
        if (message != null) {
            Text(
                text = message,
                style = MaterialTheme.typography.bodyMedium,
                textAlign = TextAlign.Center,
                modifier = Modifier.fillMaxWidth(),
            )
        }
        if (canReconnect) {
            Button(onClick = onReconnect, modifier = Modifier.fillMaxWidth()) {
                Text(stringResource(R.string.session_reconnect))
            }
        }
        if (hosts.isEmpty()) {
            Text(
                text = stringResource(R.string.hosts_empty),
                style = MaterialTheme.typography.bodyMedium,
            )
        }
        for (host in hosts) {
            val connected = isConnected && host.pairingId == currentId
            Column(
                modifier = Modifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        text = host.hostName,
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.Bold,
                    )
                    Spacer(Modifier.weight(1f))
                    when {
                        connected -> Text(
                            text = stringResource(R.string.hosts_connected),
                            color = Color(0xFF3DDC84),
                            style = MaterialTheme.typography.bodySmall,
                        )
                        host.pairingId == currentId -> Text(
                            text = stringResource(R.string.hosts_current),
                            style = MaterialTheme.typography.bodySmall,
                        )
                    }
                }
                Text(
                    text = "${host.host}:${host.port}",
                    style = MaterialTheme.typography.bodySmall,
                    fontFamily = FontFamily.Monospace,
                )
                Text(
                    text = lastSeenText(host.lastSeenAt, now),
                    style = MaterialTheme.typography.bodySmall,
                )
                Text(
                    text = stringResource(
                        R.string.hosts_capabilities,
                        host.capabilities.joinToString(", ") { it.name.lowercase() },
                    ),
                    style = MaterialTheme.typography.bodySmall,
                )
                Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    Button(
                        onClick = { onSelect(host.pairingId) },
                        enabled = !connected,
                    ) {
                        Text(
                            stringResource(
                                if (connected) R.string.hosts_connected else R.string.hosts_connect,
                            ),
                        )
                    }
                    TextButton(onClick = { onForget(host.pairingId) }) {
                        Text(stringResource(R.string.hosts_forget))
                    }
                }
            }
        }
        Text(
            text = stringResource(R.string.hosts_add),
            style = MaterialTheme.typography.titleMedium,
            modifier = Modifier.padding(top = 8.dp),
        )
        PairingForm(
            message = pairingMessage,
            onScan = onScan,
            onManualPair = onManualPair,
        )
    }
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
    message: String?,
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

    if (message != null) {
        Text(
            text = message,
            color = MaterialTheme.colorScheme.error,
            style = MaterialTheme.typography.bodyMedium,
            textAlign = TextAlign.Center,
        )
    }
    Button(onClick = onScan, modifier = Modifier.fillMaxWidth()) {
        Text(stringResource(R.string.pair_scan))
    }
    Text(
        text = stringResource(R.string.pair_or_manual),
        style = MaterialTheme.typography.bodySmall,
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
            // Group exactly six digits for reading; partial input is untouched.
            code = PairingCode.format(it)
            invalidCode = false
        },
        modifier = Modifier.fillMaxWidth(),
        label = { Text(stringResource(R.string.pair_code)) },
        singleLine = true,
        isError = invalidCode,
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
        textAlign = TextAlign.Center,
    )
    Button(onClick = attemptPair, modifier = Modifier.fillMaxWidth()) {
        Text(stringResource(R.string.pair_pair))
    }
}

/**
 * A non-blocking "newer release exists" row; it only opens the release page.
 * Dismissing remembers this version so the outdated build stops nagging.
 */
@Composable
private fun UpdateBanner(
    notice: Release,
    onOpen: () -> Unit,
    onDismiss: () -> Unit,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .background(MaterialTheme.colorScheme.secondaryContainer)
            .padding(horizontal = 16.dp, vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            text = stringResource(R.string.update_available, notice.version.toString()),
            style = MaterialTheme.typography.bodySmall,
            modifier = Modifier.weight(1f),
        )
        TextButton(onClick = onOpen) {
            Text(stringResource(R.string.update_open_release))
        }
        TextButton(onClick = onDismiss) {
            Text(stringResource(R.string.update_dismiss))
        }
    }
}

@Composable
private fun StatusRow(state: SessionState, onHosts: (() -> Unit)? = null) {
    val color = when (state) {
        is SessionState.Connected -> Color(0xFF3DDC84)
        is SessionState.Connecting -> Color(0xFFFFB300)
        is SessionState.Busy -> Color(0xFFFFB300)
        is SessionState.ConfirmIdentity -> Color(0xFFFFB300)
        is SessionState.Disconnected -> Color(0xFFFF5252)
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
        if (onHosts != null) {
            Spacer(Modifier.weight(1f))
            TextButton(onClick = onHosts) {
                Text(stringResource(R.string.session_hosts_button))
            }
        }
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
            hosts = emptyList(),
            currentId = null,
            pairingMessage = null,
            onScan = {},
            onManualPair = { _, _ -> true },
            onReconnect = {},
            onSelectHost = {},
            onForgetHost = {},
        )
    }
}
