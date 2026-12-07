# Protocol fixtures

JSON examples of every wire message in the v1 protocol (`docs/spec.md`, section 5).

The fixtures are the shared contract between the Host and the Client. Both test
suites load them, check that each file is named after its `t` value, check that
their types match `protocol/messages.json` exactly, and decode then re-encode
every fixture through the typed models — so a fixture cannot be silently
dropped, renamed or given a field one side cannot parse.

Both sides ignore unknown fields, so adding a field is backward compatible.
`hello.json` is the source of truth for the protocol major: `proto: 1`.

`hello` is answered by `hello_ok` and then `challenge`, never by silent trust.
`hello_ok` is informational: the Host name, version, `text_full` and the
capabilities of the actual input backend. The following `challenge` carries the
Host name, version, `text_full` and the fresh `nonce` that the proof is bound
to. The Client then sends either `pair{token, client_name}` (first pairing,
answered by `pair_result`) or `auth{pairing_id, mac}` with
`HMAC-SHA256(secret, nonce)` (answered by `auth_ok` or `auth_fail`). Neither
`hello_ok` nor `challenge` authenticates anything; only `auth_ok` starts a
Session. `auth_ok` and `pair_result` carry the stored `capabilities` intersected
with the backend, so a Client that does not see `keyboard` keeps pinch disabled
rather than sending keys a mouse-only backend will reject.

One Session owns a Host at a time. A second Client that completes the HMAC
proof receives `busy{reason, reason_code}` naming the active Client and the
socket stays open; `takeover{request:true}` asks the person at the Host window
to confirm. `reason` is display text; `reason_code` is the stable contract:
`in_use` (another Session owns the Host), `waiting` (a request is waiting for
the window) or `denied` (the window, the rate limit or the deadline refused
it). A reconnect from the same Pairing supersedes its own stale Session instead
of being treated as a second Client.

An Allow ends the old Session with `evicted{reason, reason_code}` (for example
`taken over by Pixel`) and only then sends `auth_ok` to the requester; a Deny
leaves the old Session untouched and answers the requester with
`busy{reason, reason_code: "denied"}` before closing. `reason_code` is
`takeover` for a confirmed takeover and `reconnected` when the same Pairing
came back and replaced its stale Session. Requests are rate-limited per
Pairing, and the HMAC proof is still required before any of this: takeover
cannot bypass it.

`text_full` is the Host's live full-text capability. `hello_ok` reads it when
the frame is sent; while a Session is attached the Host also pushes
`{"t":"text_full","v":bool}` whenever it flips (a grant is made, denied, lost
or suspended by the lock screen), so the Client never keeps a stale
handshake copy. It is a protocol 1 addition: the Host and Client ship it in
the same release, and both sides list it in `messages.json` because unknown
message types are an error by design (unknown *fields* stay ignored).

A rejected frame is handled at the protocol boundary, not by the parser. An
unknown message type or malformed envelope yields a typed decode error; a
different major yields a version mismatch. The protocol layer turns either into
the wire `error` message plus an explicit "close the connection" decision. The
transport (ticket #4) sends the error and performs the close. Nothing panics.

One fixture per `t` value. These are examples, not test vectors for every field.

## The Host window's local channel is a separate contract

`protocol/ipc/` holds the local JSON-lines contract between the Rust Host core
and the WinUI 3 Host window: version handshake, snapshot, typed deltas and
field-level `set` commands. It is not the phone protocol above and shares no
message types with it. See `protocol/ipc/README.md`.
