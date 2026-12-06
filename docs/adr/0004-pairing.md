# Pairing: QR token plus 6-digit code, HMAC reconnect, Keystore secrets

The Host creates a 120-second offer with a 128-bit one-time token and a
6-digit code bound to it. The QR carries the Host address, port, SPKI
fingerprint, token and name. The Client verifies the pinned fingerprint before
sending `pair`; only after `pair_result{ok}` does it store the fingerprint pin
and the 32-byte secret. The window shows the Client name and requires
Allow/Deny. Nothing is trusted on first use by the normal QR path. A wrong
6-digit code or token consumes one of five attempts for the offer; the fifth
expires the offer, and a new offer resets the budget.

Reconnect is `HMAC-SHA256(secret, nonce)` over a fresh per-connection nonce.
The Host verifies with the `hmac` crate's constant-time comparison, rejects
unknown pairings, and rate-limits failed proofs per client address with
exponential backoff. The counter resets on a correct proof or after ten quiet
minutes, so an attacker cannot permanently lock out the owner. `hello` is
answered by an informational `hello_ok` carrying the backend capabilities,
followed by the `challenge`; only `auth_ok` starts a Session. `auth_ok` and
`pair_result` carry the stored Capabilities intersected with what the current
backend can inject, so a mouse-only Host never grants keyboard or media. A
second authenticated Client gets `busy` until #9 adds takeover.

The Host stores pairings in `pairings.toml` beside the identity with `0600`
permissions on Unix. Because this file is mutable (approval and revocation), it
is written to a sibling temporary file, fsynced, then atomically replaced
(`rename` on Unix, `MoveFileExW` with replace-existing on Windows); the
identity's create-only hard-link pattern is for immutable files and is not used
here. Secrets are only written to that owner-only file. The Client stores
`pairing_id`, name and capabilities in Jetpack DataStore (androidx
`datastore-preferences`) and wraps the secret with AES-256-GCM under a
non-exportable Android Keystore key; the raw secret never appears in
preferences, so `docs/spec.md` §7's "Saved Pairings in DataStore" is the
implemented shape. On revocation the Host persists the removal first; if that
write fails the Pairing stays blocked in memory and the window reports the
error instead of success. The live Session then ends with the close reason
`pairing revoked`, and the Client drops its stored metadata and secret on that
reason or on `auth_fail{"unknown pairing"}`.

**Manual path (no camera).** The user types the Host address and 6-digit code.
Without a fingerprint there is no pre-connection identity check, so this is
deliberately TOFU: the Client accepts the first certificate, records its SPKI
fingerprint from the actual TLS handshake, and shows that value for the user to
compare with the Host window before it sends `pair`. The Host still requires
Allow, and the pin and secret are saved only after a successful `pair_result`.
The UI states this lower assurance explicitly. There is still no plaintext
fallback.

**Considered options**: a shared password (weaker, reused); trusting any
certificate on every connection (silent MITM); deriving the secret from the
6-digit code (only 20 bits and brute-forceable); a permanent lockout (turns a
LAN attacker into a denial of service). The chosen flow keeps the secret
128-bit, binds approval to the physical Host window, and keeps failed-auth
handling recoverable.

**Consequences**: an attacker who sees the QR can race the legitimate Client to
submit the token, but still needs the user to click Allow while seeing the
attacker's Client name. Revocation is per persisted Pairing; the saved-Hosts
UI and the confirmed-takeover policy live in ADR-0005.
