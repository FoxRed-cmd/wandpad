package dev.wandpad.client

import android.Manifest
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.net.Uri
import android.os.Bundle
import android.os.IBinder
import android.util.Log
import android.view.inputmethod.InputMethodManager
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.systemBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Keyboard
import androidx.compose.material.icons.filled.TouchApp
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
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
import androidx.compose.ui.draw.clipToBounds
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.layout
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.journeyapps.barcodescanner.ScanContract
import com.journeyapps.barcodescanner.ScanOptions
import dev.wandpad.client.keyboard.KeyboardController
import dev.wandpad.client.keyboard.KeyboardPanel
import dev.wandpad.client.keyboard.KeyboardSettings
import dev.wandpad.client.keyboard.TextFieldState
import dev.wandpad.client.keyboard.TextSend
import dev.wandpad.client.media.MediaScreenState
import dev.wandpad.client.pad.PadCommand
import dev.wandpad.client.pad.PadSettings
import dev.wandpad.client.protocol.Capability
import dev.wandpad.client.session.AndroidKeystoreSecretStore
import dev.wandpad.client.session.DataStorePairingStorage
import dev.wandpad.client.session.HostAddress
import dev.wandpad.client.session.PairingCode
import dev.wandpad.client.session.PairingLink
import dev.wandpad.client.session.PairingLinkResult
import dev.wandpad.client.session.PairingMetadata
import dev.wandpad.client.session.PairingRequest
import dev.wandpad.client.session.PairingStore
import dev.wandpad.client.session.SessionEnd
import dev.wandpad.client.session.SessionService
import dev.wandpad.client.session.SessionState
import dev.wandpad.client.session.TakeoverPhase
import dev.wandpad.client.ui.HostsScreen
import dev.wandpad.client.ui.HostsScreenActions
import dev.wandpad.client.ui.HostsScreenState
import dev.wandpad.client.ui.LocalPressPreview
import dev.wandpad.client.ui.PadScreen
import dev.wandpad.client.ui.PressPreviewHost
import dev.wandpad.client.ui.StatusRow
import dev.wandpad.client.ui.ThemeMode
import dev.wandpad.client.ui.ThemeSettings
import dev.wandpad.client.ui.WandpadTheme
import dev.wandpad.client.ui.rememberPressPreview
import dev.wandpad.client.update.Release
import dev.wandpad.client.update.ReleaseUrl
import dev.wandpad.client.update.UpdateDecision
import dev.wandpad.client.update.UpdateDismissal
import dev.wandpad.client.update.UpdateOutcome

class MainActivity : ComponentActivity() {
    private var sessionBinder by mutableStateOf<SessionService.LocalBinder?>(null)
    private var pairingMessage by mutableStateOf<String?>(null)
    private var binding = false

    /**
     * A pairing request that arrived while the scanner had the Activity
     * stopped. Starting the scanner pauses and unbinds the Session, so the
     * scan result can beat `onServiceConnected`; keeping the request here
     * delivers it as soon as the binder exists instead of silently dropping
     * the pairing. It holds a one-time token, so it stays in the Activity
     * rather than in saved state.
     */
    private var pendingPairing: PairingRequest? = null

    private val serviceConnection = object : ServiceConnection {
        override fun onServiceConnected(name: ComponentName?, service: IBinder?) {
            val binder = service as? SessionService.LocalBinder ?: return
            sessionBinder = binder
            val pending = pendingPairing
            if (pending != null) {
                // The scanner returned before the binding did: run the queued
                // pairing now. `pair` also puts the service in Connecting.
                pendingPairing = null
                binder.pair(pending)
            } else {
                // The Session exists only while the Activity is bound; ask it
                // to connect the stored Pairing (or show the Pairing form).
                binder.resume()
            }
        }

        override fun onServiceDisconnected(name: ComponentName?) {
            sessionBinder = null
        }
    }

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
                        onEditHostEndpoint = { id, address ->
                            binder?.updateHostEndpoint(id, address)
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
        // Bind only: the Session lives no longer than this binding. A stored
        // Pairing connects from [SessionService.resume].
        if (!binding) {
            binding = bindService(
                Intent(this, SessionService::class.java),
                serviceConnection,
                Context.BIND_AUTO_CREATE,
            )
        }
    }

    override fun onStop() {
        // Stop the Session before the binding goes away: release held keys,
        // cancel pairing/retries and close the socket. Reopening the app
        // reconnects the stored Host.
        sessionBinder?.pause()
        if (binding) {
            unbindService(serviceConnection)
            binding = false
        }
        sessionBinder = null
        super.onStop()
    }

    private fun startSession() {
        // The button is only shown once a Pairing exists; reconnect starts a
        // fresh attempt budget on the bound service.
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
        val binder = sessionBinder
        if (binder != null) {
            binder.pair(request)
            return
        }
        // The scanner (or a rotation during it) leaves no binding behind.
        // Keep the request until the service connects, and make sure a bind is
        // actually on its way.
        pendingPairing = request
        if (!binding) {
            binding = bindService(
                Intent(this, SessionService::class.java),
                serviceConnection,
                Context.BIND_AUTO_CREATE,
            )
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
private fun SessionPane(
    visible: Boolean,
    content: @Composable () -> Unit,
) {
    Box(
        modifier = Modifier
            .fillMaxSize()
            // An inactive pane is measured but placed one full screen below the
            // viewport: it keeps its layout, yet cannot be seen or touched.
            .layout { measurable, constraints ->
                val placeable = measurable.measure(constraints)
                layout(placeable.width, placeable.height) {
                    placeable.place(0, if (visible) 0 else placeable.height)
                }
            }
            // A hidden pane is not drawn at all, so keeping the Keyboard warm
            // costs nothing on Pad frames and cannot leave overlapping ink.
            .drawWithContent { if (visible) drawContent() }
            // The parked pane sits just outside its own bounds; clip so it can
            // never paint over the system bar area on edge-to-edge devices.
            .clipToBounds()
            .then(if (visible) Modifier else Modifier.clearAndSetSemantics {}),
    ) {
        content()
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
    onRenameHost: (String, String?) -> Unit,
    onEditHostEndpoint: (String, HostAddress) -> Unit,
    onThemeChange: (ThemeMode) -> Unit,
    modifier: Modifier = Modifier,
) {
    val state = if (binder == null) {
        SessionState.Connecting
    } else {
        binder.sessionState.collectAsState().value
    }
    // The app opens on the saved-Hosts list while the current Host connects as
    // soon as the app is visible. Tapping a Host or "Open controls" enters the
    // Session.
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
    // The Hosts screen owns its hero, so the App status row is hidden while it
    // is showing; the hero carries the theme control and cancel action.
    val hostsCancel: (() -> Unit)? = when {
        state is SessionState.Connecting -> { { binder?.disconnect() } }
        state is SessionState.Disconnected && state.retrying -> { { binder?.disconnect() } }
        else -> null
    }
    val hostsVisible = when (state) {
        is SessionState.Connected -> showHosts
        is SessionState.Connecting -> showHosts || !hasPaired
        is SessionState.Busy -> showHosts
        is SessionState.Disconnected -> true
        else -> false
    }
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
        onBack = null,
        onThemeChange = onThemeChange,
        onCancelConnection = hostsCancel,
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
    // Keep the Keyboard composed once it has been opened. Building its ~80 caps
    // and laying them out is the expensive part of a tab switch; reusing the
    // existing tree makes every later switch a placement change instead.
    var keyboardKeptAlive by remember { mutableStateOf(mode == SessionMode.KEYBOARD) }
    val focusManager = LocalFocusManager.current
    val rootView = LocalView.current
    val changeMode: (SessionMode) -> Unit = { next ->
        if (next == SessionMode.KEYBOARD) {
            keyboardKeptAlive = true
        }
        if (mode == SessionMode.KEYBOARD && next != SessionMode.KEYBOARD) {
            // Keep a locked modifier down for Shift+click, but do not leave a
            // held letter behind.
            keyboardController.releaseTemporary()
            // The text composer keeps its tree alive across tabs now, so the
            // Pad must not inherit a focused field and an open IME.
            focusManager.clearFocus(force = true)
            val imm = context.getSystemService(InputMethodManager::class.java)
            imm?.hideSoftInputFromWindow(rootView.windowToken, 0)
        }
        mode = next
    }

    val landscapePadStatus = sessionActive && wideLandscape && effectiveMode == SessionMode.PAD
    val pressPreview = rememberPressPreview()

    Column(
        modifier = modifier
            .fillMaxSize()
            .systemBarsPadding(),
    ) {
        if (!landscapePadStatus && !hostsVisible) {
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
        CompositionLocalProvider(LocalPressPreview provides pressPreview) {
            Box(
                modifier = Modifier
                    .weight(1f)
                    .fillMaxWidth(),
            ) {
                when (state) {
                    is SessionState.Connected -> Box(Modifier.fillMaxSize()) {
                        if (showHosts) {
                            hostsView(true, false, null, false, { showHosts = false })
                        } else {
                            val mediaState = MediaScreenState.from(state.capabilities)
                            // The Pad is always composed while the controls are
                            // open; the Keyboard is prepared once and then kept
                            // alongside it. The inactive surface is placed one
                            // screen below the viewport, so it keeps its measured
                            // layout without being seen or touched: switching tabs
                            // only moves an existing tree back into view.
                            SessionPane(visible = effectiveMode == SessionMode.PAD) {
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
                                    visible = effectiveMode == SessionMode.PAD,
                                )
                            }
                        }
                        // The Keyboard joins the composition on its first use and
                        // then stays parked off-screen, so later switches reuse it.
                        if (keyboardAvailable && keyboardKeptAlive) {
                            SessionPane(
                                visible = !showHosts && effectiveMode == SessionMode.KEYBOARD,
                            ) {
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
                            }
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
                PressPreviewHost(pressPreview)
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
            onRenameHost = { _, _ -> },
            onEditHostEndpoint = { _, _ -> },
            onThemeChange = {},
        )
    }
}
