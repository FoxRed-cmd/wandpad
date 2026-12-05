# Protocol fixtures

JSON examples of every wire message in the v1 protocol (`docs/spec.md`, section 5).

The fixtures are the shared contract between the Host and the Client. Both test
suites load them, check that each file is named after its `t` value, check that
their types match `protocol/messages.json` exactly, and decode then re-encode
every fixture through the typed models — so a fixture cannot be silently
dropped, renamed or given a field one side cannot parse.

Both sides ignore unknown fields, so adding a field is backward compatible.
`hello.json` is the source of truth for the protocol major: `proto: 1`.

`nonce` belongs to `challenge` only. `hello_ok` carries the host name, version,
`text_full` and the chosen input backend's `capabilities`; `challenge` adds the
`nonce` the Client signs. The spec table groups those payloads, but the
fixtures and typed models are the precise shape. `capabilities` is optional for
older Hosts; a Client that does not see `keyboard` keeps pinch disabled rather
than sending keys a mouse-only backend will reject.

A rejected frame is handled at the protocol boundary, not by the parser. An
unknown message type or malformed envelope yields a typed decode error; a
different major yields a version mismatch. The protocol layer turns either into
the wire `error` message plus an explicit "close the connection" decision. The
transport (ticket #4) sends the error and performs the close. Nothing panics.

One fixture per `t` value. These are examples, not test vectors for every field.
