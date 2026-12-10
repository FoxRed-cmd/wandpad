# Host local channel (IPC) contract

This directory is the shared contract between the Rust Host core (`wandpad.exe`)
and the WinUI 3 Host window. It is not the phone protocol (that is `protocol/`
at the root) and it is not an HTTP surface.

## Transport

- One user-scoped local channel: a named pipe on Windows, a unix socket on
  Linux. The name is `wandpad-host-v1-<user>`; `WANDPAD_INSTANCE_NAME` overrides
  it for tests. `channel.json` is shared data for that naming rule (prefix,
  override and identity format), not a message fixture.
- Newline-delimited JSON. One complete message per line.
- Every message repeats `proto`, which is `1`.
- Every connection opens with `hello`.
- A one-shot client (the CLI) sends one command and reads one reply. It is
  never sent a delta, so the first line after the handshake is always its
  reply.
- A live client sends `subscribe` after `hello`. It receives exactly one
  `snapshot`, then deltas until it disconnects; no delta is written before
  that snapshot. A second concurrent subscriber gets the same snapshot and its
  own copy of every delta.
- `quit` stops the Host core. The window's footer Quit sends it, waits for the
  `reply`, and closes the window; the CLI has no `quit` subcommand.
- A live window reports its own presence with `window_visible`; the core uses
  that one value for notifications and for the takeover prompt. A window counts
  as visible only while it is mapped and not minimized; Wayland may not expose
  the minimized state, which is a documented best effort. A window that closes
  without reporting is cleared when its connection ends.
- The core addresses a connected window with `window_show` and
  `window_navigate`. A window that is not connected is started as a sibling
  process instead (see Lifecycle below).
- `text_open` asks the core to restore the stored full-text grant, or to open a
  new one when no token is stored. The core owns the portal dialog; the window
  only sends the command when the snapshot says `canRestore`. The reply is
  `ok`.
- Field names are `camelCase`. `kind` values and enum names are `snake_case`.

## Snapshot

`snapshot.state` is the complete truth the window displays:

| Section | Fields |
| --- | --- |
| `version` | core package version |
| `listener` | `port`, `listening`, `configuredPort`, `portSource` (`config`/`override`), `restartRequired`, `overridePort` |
| `fingerprint` | colon-separated Host identity, or `null` |
| `advertisement` | `host`, `port` the manual pairing path advertises |
| `session` | `count`, `summary`, `activeClient`, `activePairingId` |
| `text` | `state`, `label`, `notice` (`code`/`message`/`params`), `textFull`, `canRestore` |
| `pairings` | `id`, `name`, `capabilities`, `connected` |
| `pairingOffer` | `uri`, `code`, `codeDisplay`, `host`, `port`, `expiresInSecs`, `expiresAtUnixMs`, or `null` |
| `pairingPending` | `id`, `clientName`, `remote`, or `null` |
| `takeoverPending` | `id`, `requester`, `activeClient`, `remote`, `expiresInSecs`, `expiresAtUnixMs`, or `null` |
| `autostart` | `enabled`, `state` (`idle`/`applying`/`settled`/`failed`), `message` |
| `config` | `port`, `sensitivity`, `hostLayout`, `autostart`, `startMinimized` |
| `configWarning` | a notice, or `null` |

A snapshot is also the resync message: a client that receives a newer
`snapshot` must replace its whole state.

No persisted pairing secret is ever present. The `wandpad://pair?...` URI
necessarily carries the short-lived one-time offer token, because that is what
the QR code is for.

## Deltas

Deltas are either section replacements or typed moments. Every delta carries
`revision`; one refresh stamps all of its deltas with the same revision, so a
client must apply every delta whose revision is greater than or equal to the
last applied one and drop only older ones (a resync can overtake an older
delta).

| `kind` | Carries | Meaning |
| --- | --- | --- |
| `listener_changed` | `listener` | port/listener/restart state changed |
| `session_changed` | `session` | Session count or active client changed |
| `session_event` | `event`, `clientName`, `session` | a Session started/reconnected/took over/ended |
| `text_changed` | `text` | full-text state or notice changed |
| `pairings_changed` | `pairings` | saved Pairings or connected flags changed |
| `pairing_offer_changed` | `offer` | offer created, replaced, expired or consumed |
| `pairing_pending_changed` | `pending` | request appeared or cleared |
| `pairing_decided` | `id`, `clientName`, `approved`, `reasonCode`, `reason` | request approved/denied/expired |
| `takeover_pending_changed` | `pending` | request appeared or cleared |
| `takeover_decided` | `id`, `clientName`, `allowed`, `reason` | request allowed/denied/expired |
| `autostart_changed` | `autostart` | applying/settled/failed |
| `config_changed` | `config` | accepted settings changed (for other subscribers) |
| `config_warning_changed` | `warning` | startup warning raised or cleared |
| `set_ack` | `field`, `value`, `config` | this client's `set` was accepted |
| `config_error` | `field`, `code`, `message` | the debounced config write failed |
| `error` with `host_stopping` | `code`, `message` | the core is stopping; the feed is over |
| `window_show` | `focus` | show the window; `false` unminimizes/maps it without activation (the compositor decides the raise) |
| `window_navigate` | `page` (`status`/`pair`/`clients`/`settings`) | bring a page to the front |

`window_show` and `window_navigate` are addressed to a live window, not to a
one-shot CLI client. They are not revisioned: they carry no state, and a
lagging window only needs the next one.

The live feed ends with `error` and the typed code `host_stopping` when the
core is quitting. A window keys off that code, never the English message, and
offers to start the Host again; a rejected command keeps the feed open.

## Lifecycle

The core is the entry point (ADR-0006). Tray Open, a second launch of the core
and `wandpad pair` all go through one window manager:

- a connected window receives `window_show`/`window_navigate`;
- with no window connected, the core starts `Wandpad.HostWindow.exe` beside
  itself, with `--page status|pair|clients|settings` and, for a takeover raise,
  `--no-focus` so the new window does not steal focus;
- a window that finds no core starts the sibling `wandpad.exe` with
  `--minimized --from-window` (so a racing second core does not ask for yet
  another window), then retries this channel with bounded backoff; on failure
  it names the expected executable path;
- `--minimized` at login starts the core and the tray only: no window process
  exists until one is asked for.

Test-only executable overrides: `WANDPAD_WINDOW_EXE` for the core and
`WANDPAD_CORE_EXE` for the window. The `WANDPAD_INSTANCE_NAME` override is
inherited by the launched child, so a test core and test window share one
channel. No secret, token or pairing value is ever passed on a command line.

`add` is not a message: a client sets a field with:

```json
{"proto":1,"kind":"set","field":"port","value":18000}
```

Fields: `port`, `sensitivity`, `hostLayout`, `autostart`,
`startMinimized`. The core applies the value in memory, echoes the accepted
value in `set_ack` (and `config_changed` to other subscribers), and writes the
file after the value has settled. An unknown field gets
`unknown_field`; an invalid value gets `invalid_value`. Field names are
`camelCase` like the rest of the contract; only `kind` values, enum names and
error codes are `snake_case`.

## Pairing commands

The window owns no pairing state; it asks the core and then displays the
resulting deltas.

| `kind` | Carries | Meaning |
| --- | --- | --- |
| `pairing_start` | — | create or replace the 120-second offer |
| `pairing_cancel` | — | end the offer and deny a waiting request |
| `pairing_approve` | `id` | approve the pending request |
| `pairing_deny` | `id`, optional `reason` | deny the pending request |
| `pairing_revoke` | `id` | remove a saved Pairing; its live Session closes |

The reply is a plain `reply` on success (`pairing offer created`,
`pairing offer cancelled`, `pairing approved`, `pairing denied`,
`pairing revoked`). A refusal is an `error` with a stable `code` and the
core's English sentence:

| `code` | Meaning |
| --- | --- |
| `pairing_offer_expired` | the 120-second offer had already expired |
| `pairing_not_waiting` | the request is stale, decided or withdrawn |
| `pairing_store_failed` | the pairing store could not be written |
| `pairing_failed` | any other pairing failure; show `message` |
| `pairing_not_found` | no saved Pairing has that id; it was already revoked |

Approval grants exactly the capabilities the Host's Input backend advertises;
it never grants more, and it can never be granted by the window alone. The
one-time secret goes only to the waiting Client connection, never across this
channel. The core still enforces the HMAC proof, the one-time token, the five
wrong attempts and the 120-second offer expiry.

`pairing_deny.reason` is a stable code such as `denied_by_user` when the person
at the Host pressed Deny; the core turns `denied_by_user`, `cancelled`,
`expired`, `superseded`, `store_failed` and `client_left` into the existing
English sentences the phone shows. Any other non-empty string is sent verbatim.
Omitting it is the same as `denied_by_user`.

`pairing_decided.reasonCode` always names why a request ended:
`approved`, `denied_by_user`, `cancelled`, `expired`, `superseded`,
`store_failed`, `client_left` or `denied` for free-form text. `reason` carries
the sentence the phone received, or `null` on approval.

`pairing_revoke` is the Clients page's removal: it deletes the saved Pairing
and publishes `pairings_changed`; the core's existing revocation notice closes
any live Session using that Pairing through its normal teardown. Disconnect
stays a separate, immediate footer action with no confirmation.

## Takeover commands

| `kind` | Carries | Meaning |
| --- | --- | --- |
| `takeover_allow` | `id` | evict the current Session with a stated reason and admit the requester |
| `takeover_deny` | `id`, optional `reason` | leave the current Session untouched and tell the requester why |

The reply is a plain `reply` (`takeover allowed`, `takeover denied`). A stale
id is an `error` with `code: takeover_not_waiting`. The window never decides by
itself: the core still enforces the 30-second decision deadline, one waiting
request at a time and the per-Pairing rate limit, and the existing `busy` wire
semantics are unchanged. An Allow whose target Session already ended settles
as a denial with the core's reason.

A takeover request raises the window in both states. A connected window gets
`window_show` with `focus: false`; with no window connected the core starts
`Wandpad.HostWindow.exe` with `--no-focus`. A window that reported
`window_visible: true` is already showing the modal dialog and gets no toast;
a closed, hidden or minimized window also gets the `TakeoverRequested`
notification. The window reports `window_visible` whenever that changes.

## Fixtures

`messages.json` indexes every message type. Every `<kind>.json` fixture is a
hand-written example; `host/tests/ipc_fixtures.rs` validates that they parse as
the matching direction, that their `proto` is current, and that they cover the
index exactly. The same files are consumed by the C# bridge tests.
