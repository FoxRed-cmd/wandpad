# Pairing: QR token plus 6-digit code, HMAC reconnect, Keystore secrets

The Host creates a 120-second offer with a 128-bit one-time token and a
6-digit code bound to it. The QR carries the Host address, port, SPKI
fingerprint, token and name. The Client verifies the pinned fingerprint before
sending `pair`; only after `pair_result{ok}` does it store the fingerprint pin
and the 32-byte secret. The window shows the Client name and requires
Allow/Deny. Nothing is trusted on first use by the normal QR path.

Reconnect is `HMAC-SHA256(secret, nonce)` over a fresh per-connection nonce.
The Host verifies with the `hmac` crate's constant-time comparison, rejects
unknown pairings, and rate-limits failed proofs per client address with
exponential backoff. The counter resets on a correct proof or after ten quiet
minutes, so an attacker cannot permanently lock out the owner. A Session starts
only after `auth_ok`; a second authenticated Client gets `busy` until #9 adds
takeover.

The Host stores pairings in `pairings.toml` beside the identity with `0600`
permissions on Unix, using the same atomic/private write pattern as the identity
store. Secrets are only written to that owner-only file. The Client stores
`pairing_id`, name and capabilities in normal SharedPreferences but wraps the
secret with AES-256-GCM under a non-exportable Android Keystore key; the raw
secret never appears in preferences. Revocation removes both the file record
and the Client's copy and broadcasts to the live Session so it disconnects.

**Manual path (no camera).** The user types the Host address and 6-digit code.
Without a fingerprint there is no pre-connection identity check, so this is
deliberately TOFU: the Client accepts the first certificate only to record its
fingerprint, the Host still requires Allow, and the pin is saved only after a
successful `pair_result`. The UI states this lower assurance explicitly. There
is still no plaintext fallback.

**Considered options**: a shared password (weaker, reused); trusting any
certificate on every connection (silent MITM); deriving the secret from the
6-digit code (only 20 bits and brute-forceable); a permanent lockout (turns a
LAN attacker into a denial of service). The chosen flow keeps the secret
128-bit, binds approval to the physical Host window, and keeps failed-auth
handling recoverable.

**Consequences**: an attacker who sees the QR can race the legitimate Client to
submit the token, but still needs the user to click Allow while seeing the
attacker's Client name. Revocation is per persisted Pairing; #9 will add the
saved-Hosts UI and takeover policy.
