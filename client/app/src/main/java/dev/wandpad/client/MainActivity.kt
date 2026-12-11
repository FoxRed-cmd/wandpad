package dev.wandpad.client

import android.Manifest
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.IBinder
import android.util.Log
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.annotation.StringRes
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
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
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.DarkMode
import androidx.compose.material.icons.filled.Keyboard
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowLeft
import androidx.compose.material.icons.filled.KeyboardArrowRight
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.filled.LightMode
import androidx.compose.material.icons.filled.SwapVert
import androidx.compose.material.icons.filled.Swipe
import androidx.compose.material.icons.filled.TouchApp
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material.icons.filled.Vibration
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.IconToggleButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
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
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.journeyapps.barcodescanner.ScanContract
import com.journeyapps.barcodescanner.ScanOptions
import dev.wandpad.client.keyboard.KeyCap
import dev.wandpad.client.keyboard.KeyboardController
import dev.wandpad.client.keyboard.KeyboardLayouts
import dev.wandpad.client.keyboard.KeyboardLocale
import dev.wandpad.client.keyboard.KeyboardPanel
import dev.wandpad.client.keyboard.KeyboardSettings
import dev.wandpad.client.keyboard.LockedModifierBar
import dev.wandpad.client.keyboard.TextFieldState
import dev.wandpad.client.keyboard.TextSend
import dev.wandpad.client.media.CompactMediaControls
import dev.wandpad.client.media.MediaScreenState
import dev.wandpad.client.pad.PadCommand
import dev.wandpad.client.pad.PadPreferences
import dev.wandpad.client.pad.PadSettings
import dev.wandpad.client.pad.PadView
import dev.wandpad.client.protocol.Capability
import dev.wandpad.client.protocol.MediaAction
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
import dev.wandpad.client.ui.LocalWandpadAccents
import dev.wandpad.client.ui.LocalWandpadDark
import dev.wandpad.client.ui.ThemeMode
import dev.wandpad.client.ui.ThemeSettings
import dev.wandpad.client.ui.WandpadTheme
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
            val themeSettings = remember { ThemeSettings.from(applicationContext) }
            var themeMode by remember { mutableStateOf(themeSettings.load()) }
            WandpadTheme(mode = themeMode) {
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
                        onRenameHost = { id, name -> binder?.renameHost(id, name) },
                        onEditHostEndpoint = { id, host, port ->
                            binder?.updateHostEndpoint(id, host, port) ?: false
                        },
                        onThemeChange = { mode ->
                            themeMode = mode
                            themeSettings.save(mode)
                        },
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
        // The button is only shown once a Pairing exists; reconnect starts the
        // foreground Session with a fresh attempt budget. The bound service
        // already owns the saved credential.
        sessionBinder?.reconnect()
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
}

/** A compact bottom navigation: Pad and Keyboard, nothing else. */
@Composable
private fun SessionBottomBar(
    mode: SessionMode,
    keyboardAvailable: Boolean,
    onModeChange: (SessionMode) -> Unit,
    compact: Boolean = false,
) {
    val barHeight = if (compact) 50.dp else 60.dp
    val sidePadding = if (compact) 12.dp else 16.dp
    val verticalPadding = if (compact) 4.dp else 6.dp
    Surface(
        color = MaterialTheme.colorScheme.surfaceContainer,
        tonalElevation = 3.dp,
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(barHeight)
                .padding(horizontal = sidePadding, vertical = verticalPadding),
            horizontalArrangement = Arrangement.spacedBy(if (compact) 6.dp else 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            SessionBarItem(
                selected = mode == SessionMode.PAD,
                icon = Icons.Filled.TouchApp,
                label = stringResource(R.string.keyboard_tab_pad),
                onClick = { onModeChange(SessionMode.PAD) },
                compact = compact,
                modifier = Modifier.weight(1f),
            )
            if (keyboardAvailable) {
                SessionBarItem(
                    selected = mode == SessionMode.KEYBOARD,
                    icon = Icons.Filled.Keyboard,
                    label = stringResource(R.string.keyboard_tab_keyboard),
                    onClick = { onModeChange(SessionMode.KEYBOARD) },
                    compact = compact,
                    modifier = Modifier.weight(1f),
                )
            }
        }
    }
}

@Composable
private fun SessionBarItem(
    selected: Boolean,
    icon: ImageVector,
    label: String,
    onClick: () -> Unit,
    compact: Boolean = false,
    modifier: Modifier = Modifier,
) {
    val container = if (selected) {
        MaterialTheme.colorScheme.primaryContainer
    } else {
        Color.Transparent
    }
    val content = if (selected) {
        MaterialTheme.colorScheme.onPrimaryContainer
    } else {
        MaterialTheme.colorScheme.onSurfaceVariant
    }
    val itemHeight = if (compact) 42.dp else 48.dp
    val pillHeight = if (compact) 24.dp else 28.dp
    val pillWidth = if (compact) 40.dp else 44.dp
    Column(
        modifier = modifier
            .height(itemHeight)
            .selectable(selected = selected, onClick = onClick, role = Role.Tab)
            .padding(vertical = 2.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        Box(
            modifier = Modifier
                .width(pillWidth)
                .height(pillHeight)
                .clip(RoundedCornerShape(pillHeight / 2))
                .background(container),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                tint = content,
                modifier = Modifier.size(if (compact) 19.dp else 22.dp),
            )
        }
        Spacer(Modifier.height(1.dp))
        Text(
            text = label,
            color = content,
            style = MaterialTheme.typography.labelSmall,
            fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
            maxLines = 1,
        )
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
    onRenameHost: (String, String) -> Unit = { _, _ -> },
    onEditHostEndpoint: (String, String, String) -> Boolean = { _, _, _ -> false },
    onThemeChange: (ThemeMode) -> Unit,
    modifier: Modifier = Modifier,
) {
    val state = if (binder == null) {
        SessionState.Connecting
    } else {
        binder.sessionState.collectAsState().value
    }
    // The app opens on the saved-Hosts list while the current Host connects in
    // the background. Tapping a Host or "Open controls" enters the Session.
    var showHosts by rememberSaveable { mutableStateOf(true) }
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
        onRename = onRenameHost,
        onEditEndpoint = onEditHostEndpoint,
        onReconnect = onReconnect,
        onOpenControls = { showHosts = false },
    )
    val hostsView: @Composable (
        isConnected: Boolean,
        isConnecting: Boolean,
        message: String?,
        canReconnect: Boolean,
        onBack: (() -> Unit)?,
    ) -> Unit = { isConnected, isConnecting, message, canReconnect, onBack ->
        HostsScreen(
            state = HostsScreenState(
                hosts = hosts,
                currentId = currentId,
                isConnected = isConnected,
                isConnecting = isConnecting,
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
    // A busy Host needs a decision, so it takes over the content once; the
    // status line still lets the user go back deliberately.
    LaunchedEffect(state is SessionState.Busy) {
        if (state is SessionState.Busy) {
            showHosts = false
        }
    }

    val configuration = LocalConfiguration.current
    val landscape = configuration.orientation == Configuration.ORIENTATION_LANDSCAPE
    val wideLandscape = landscape && configuration.screenWidthDp >= 600
    val sessionActive = state is SessionState.Connected && !showHosts
    val keyboardAvailable = connected?.let { Capability.KEYBOARD in it.capabilities } == true
    val effectiveMode = if (mode == SessionMode.KEYBOARD && !keyboardAvailable) {
        SessionMode.PAD
    } else {
        mode
    }
    val changeMode: (SessionMode) -> Unit = { next ->
        if (mode == SessionMode.KEYBOARD && next != SessionMode.KEYBOARD) {
            // Keep a locked modifier down for Shift+click, but do not leave a
            // held letter behind.
            keyboardController.releaseTemporary()
        }
        mode = next
    }

    val landscapePadStatus = sessionActive && wideLandscape && effectiveMode == SessionMode.PAD

    Column(
        modifier = modifier
            .fillMaxSize()
            .systemBarsPadding(),
    ) {
        if (!landscapePadStatus) {
            StatusRow(
                state,
                onHosts = when {
                    state is SessionState.Connected || state is SessionState.Busy -> {
                        { showHosts = true }
                    }

                    state is SessionState.Connecting && !showHosts -> {
                        { showHosts = true }
                    }

                    else -> null
                },
                onCancel = if (
                    state is SessionState.Connecting ||
                    (state is SessionState.Disconnected && state.retrying)
                ) {
                    { binder?.disconnect() }
                } else {
                    null
                },
                onThemeChange = onThemeChange,
                compact = landscape,
            )
        }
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
        Box(
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth(),
        ) {
            when (state) {
                is SessionState.Connected -> if (showHosts) {
                    hostsView(true, false, null, false, { showHosts = false })
                } else {
                    val mediaState = MediaScreenState.from(state.capabilities)
                    if (effectiveMode == SessionMode.KEYBOARD) {
                        KeyboardPanel(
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
                            modifier = Modifier.fillMaxSize(),
                            landscape = landscape,
                        )
                    } else {
                        PadScreen(
                            state = state,
                            mediaState = mediaState,
                            preferences = padPreferences,
                            keyboardAvailable = keyboardAvailable,
                            onShowHosts = { showHosts = true },
                            onPreferencesChange = { updated ->
                                padPreferences = updated
                                padSettings.save(updated)
                            },
                            onMedia = { binder?.sendMedia(it) },
                            onCommand = { binder?.send(it) },
                            controller = keyboardController,
                            landscape = wideLandscape,
                            onThemeChange = onThemeChange,
                            modifier = Modifier.fillMaxSize(),
                        )
                    }
                }

                is SessionState.Connecting -> if (showHosts || !hasPaired) {
                    hostsView(false, true, null, false, null)
                } else {
                    // A mid-session reconnect must not throw the user back to
                    // the Hosts list; keep the control surface context and show
                    // progress until the Session is back.
                    Centered {
                        CircularProgressIndicator()
                        Text(
                            text = stringResource(R.string.session_reconnecting),
                            style = MaterialTheme.typography.bodyMedium,
                        )
                    }
                }

                is SessionState.Busy -> if (showHosts) {
                    hostsView(false, false, null, false, { showHosts = false })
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
        if (sessionActive) {
            SessionBottomBar(
                mode = effectiveMode,
                keyboardAvailable = keyboardAvailable,
                onModeChange = changeMode,
                compact = landscape,
            )
        }
    }
}

/** Everything the Hosts screen displays. */
private data class HostsScreenState(
    val hosts: List<PairingMetadata>,
    val currentId: String?,
    val isConnected: Boolean,
    val isConnecting: Boolean = false,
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
    val onRename: (String, String) -> Unit = { _, _ -> },
    val onEditEndpoint: (String, String, String) -> Boolean = { _, _, _ -> false },
    val onReconnect: () -> Unit = {},
    val onOpenControls: () -> Unit = {},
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
    val accents = LocalWandpadAccents.current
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
                    Text(stringResource(R.string.session_back))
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
            val connecting = isConnecting && host.pairingId == currentId
            Column(
                modifier = Modifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(
                        text = host.connectionLabel,
                        style = MaterialTheme.typography.titleMedium,
                        fontWeight = FontWeight.Bold,
                    )
                    Spacer(Modifier.weight(1f))
                    when {
                        connected -> Text(
                            text = stringResource(R.string.hosts_connected),
                            color = accents.success,
                            style = MaterialTheme.typography.bodySmall,
                        )
                        connecting -> Text(
                            text = stringResource(R.string.hosts_connecting),
                            color = accents.warning,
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
                        onClick = {
                            if (connected) {
                                onOpenControls()
                            } else {
                                onSelect(host.pairingId)
                            }
                        },
                        enabled = connected || !connecting,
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
                    TextButton(onClick = { renaming = host }) {
                        Text(stringResource(R.string.hosts_rename))
                    }
                    TextButton(onClick = { editingAddress = host }) {
                        Text(stringResource(R.string.hosts_edit_address))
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

    renaming?.let { target ->
        RenameHostDialog(
            initialName = target.connectionLabel,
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
            onSave = { host, port ->
                onEditEndpoint(target.pairingId, host, port)
                editingAddress = null
            },
        )
    }
}

@Composable
private fun RenameHostDialog(
    initialName: String,
    onDismiss: () -> Unit,
    onSave: (String) -> Unit,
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
            TextButton(onClick = { onSave(name) }) {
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
    onSave: (String, String) -> Unit,
) {
    var host by rememberSaveable(initialHost) { mutableStateOf(initialHost) }
    var port by rememberSaveable(initialPort) { mutableStateOf(initialPort) }
    var invalid by rememberSaveable { mutableStateOf(false) }
    val save = {
        val address = HostAddress.parse("$host:$port")
        invalid = address == null
        if (address != null) {
            onSave(address.host, address.port.toString())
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
private fun StatusRow(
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
private fun PadScreen(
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
                    verticalArrangement = Arrangement.spacedBy(6.dp),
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
                        columns = 3,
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
        Column(modifier = modifier.padding(horizontal = 8.dp)) {
            PadControlsHeader(
                mediaState = mediaState,
                preferences = preferences,
                onPreferencesChange = onPreferencesChange,
                onMedia = onMedia,
                controller = controller,
                columns = 6,
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(top = 4.dp, bottom = 2.dp),
            )
            PadSurface(
                preferences = preferences,
                keyboardAvailable = keyboardAvailable,
                onCommand = onCommand,
                modifier = Modifier
                    .weight(1f)
                    .fillMaxWidth()
                    .padding(vertical = 4.dp),
            )
            if (keyboardAvailable) {
                PadArrowRow(
                    controller = controller,
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(bottom = 4.dp),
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
    columns: Int,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier = modifier,
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        CompactMediaControls(
            state = mediaState,
            onAction = onMedia,
            modifier = Modifier.fillMaxWidth(),
            columns = columns,
        )
        // A modifier locked on the keyboard stays down for Shift+click, so the
        // Pad must show it and let a tap lift it; otherwise every Pad click is
        // silently modified.
        LockedModifierBar(controller = controller)
        PadSettingsBar(
            preferences = preferences,
            onPreferencesChange = onPreferencesChange,
            modifier = Modifier.fillMaxWidth(),
        )
    }
}

/** The large touch surface, with only the corner radius and background around it. */
@Composable
private fun PadSurface(
    preferences: PadPreferences,
    keyboardAvailable: Boolean,
    onCommand: (PadCommand) -> Unit,
    modifier: Modifier = Modifier,
) {
    Box(
        modifier = modifier
            .clip(RoundedCornerShape(20.dp))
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
        modifier = modifier.padding(horizontal = 2.dp),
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
    Row(
        modifier = modifier,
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
    WandpadTheme(mode = ThemeMode.LIGHT) {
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
            onThemeChange = {},
        )
    }
}
