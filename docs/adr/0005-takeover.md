# Takeover: one Session, explicit confirmation, no retry race

A Host allows exactly one authenticated Session at a time. A second paired
Client that proves its HMAC secret receives `busy{reason}` naming the active
Client; its socket stays open for a short window. It may send
`takeover{request:true}`, which only asks the person at the Host window. The
window shows the requester's name and the Client it would replace, and
requires Allow/Deny. Allow marks the requester as the new Session and
broadcasts a targeted eviction; the old Session receives `evicted{reason}`
(for example `taken over by Pixel`) before its socket closes. Deny sends the
requester another `busy{reason}` and leaves the old Session untouched. No
Session is ever stolen silently, and a takeover never bypasses the HMAC proof:
the request is only accepted after `auth_ok`'s proof stage.

Takeover requests are rate-limited per Pairing (three in a 60-second window),
and only one request can wait in the window at a time. A requester that
disappears clears its own prompt instead of leaving a ghost. When the active
Session ends while a request waits, the request is denied with "the Host is no
longer busy" rather than admitted without a decision.

A reconnect that proves the same Pairing secret is not a second Client: the
Host supersedes its own stale Session (which may still be alive until the
silence timeout) and admits the return. Only a different Pairing reaches
`busy`, so a temporary Wi-Fi loss cannot strand the owner on a takeover prompt.

On the Client, auto-connect has a bounded budget: at most three attempts,
0.5 s and 1 s apart, for transient network failures. After the third failure
it stops and waits for the user; an explicit Reconnect or selecting a Host
starts a fresh budget. User Disconnect, a rejected Pairing, a busy Host and an
eviction also stop automatic retries; an evicted Client shows the reason and
lets the user ask again. This avoids racing the Client that just won the Host.
The `busy` and `evicted` messages carry a typed `reason_code`; the Client never
parses the display text to decide whether a request is waiting or denied.

**Considered options**: evicting the old Session as soon as a second secret
arrives (steals control silently); a Host-side auto-evict after a timeout
(turns a phone left on the couch into a denial of service); letting the second
Client reconnect immediately after eviction (a tight loop against the Host and
the winner). The chosen flow binds every takeover to a human Allow, keeps the
protocol to the existing `busy`/`takeover`/`evicted` messages, and makes both
sides back off.
