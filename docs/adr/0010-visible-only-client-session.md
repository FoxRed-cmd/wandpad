# Client Session: visible-only, no notification, no retry after a Host disconnect

The Android Client Session exists only while the app is visible. The
`SessionService` is bound-only: `MainActivity` binds in `onStart`, calls
`resume`, and in `onStop` calls `pause` before unbinding, which releases every
held key, cancels pairing and reconnect jobs, closes the WebSocket, releases the
high-performance Wi-Fi lock, and lets the service die with the last binding.
There is no `startService`/`startForegroundService`, no foreground notification,
no notification channel and no notification permission. Pairing is a binder call
on the bound service; because the scanner stops the Activity and the scan result
can arrive before the new binding, the Activity holds a pending request and
sends it as soon as `onServiceConnected` fires. Reopening the app binds a fresh
service and reconnects the stored Host.

`MainActivity` handles the configuration changes Compose can redraw
(`orientation`, `screenSize`, `screenLayout`, `smallestScreenSize`,
`keyboardHidden`) instead of being recreated. The scanner can force a different
orientation, so without this a scan would relaunch the Activity after the
pairing started, `onStop` would cancel the still-waiting request, and the Host
would store a Pairing the phone never received. Handling the change also keeps
a live Session alive across a rotation.

A deliberate Host close is final. The Host's Disconnect button, a `bye`, a
revocation, an eviction, and every normal, going-away, protocol or server close
end the Session without an automatic retry. Only abnormal socket failures
(1006/1015) and a missed heartbeat are `TRANSIENT` and consume the bounded
three-attempt auto-connect budget. The budget counts attempts inside one visible
run: `pause` does not reset it, so backgrounding cannot buy a fresh three
attempts. An explicit Reconnect, selecting a Host, a new pairing or a successful
authentication starts it over.

**Considered options**: letting `MainActivity` recreate on rotation and
restarting the Pairing from saved state (rejected: the scanner can force a
rotation, so the Activity would be relaunched after the Host already asked for
consent, `pause` would cancel the request, and the phone would miss
`pair_result`); keeping a foreground `connectedDevice` service so a
Session survives backgrounding and offers a notification Disconnect action
(rejected: the user asked for the Session to exist only while the app is open,
and it would need a persistent notification); an unbound started service
without a notification (rejected: Android may kill it unpredictably and it
cannot legally keep a background socket alive); retrying every non-1000 close
(rejected: the Host's deliberate Disconnect and a going-away close are not
network faults, so retrying immediately re-opens what the person at the Host
just closed); resetting the retry budget in `pause` (rejected: it turns every
background/foreground cycle into a new three-attempt budget and races the
user's own decision).

**Consequences**: no background control and no notification action; the screen
must stay on (or the app foregrounded) to control the Host; backgrounding stops
input and closes the socket, and reopening reconnects the stored Host. The app
holds the Wi-Fi lock only while visible and connected, and spends no battery on
background retries. Pairing is driven through the binder and must survive the
scanner's `onStop`, so the request is queued in the Activity rather than in
saved state, because it carries a one-time secret-bearing token.
