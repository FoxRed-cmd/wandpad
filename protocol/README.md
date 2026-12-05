# Protocol fixtures

JSON examples of every wire message in the v1 protocol (`docs/spec.md`, section 5).

The fixtures are the shared contract between the Host and the Client. Both test
suites load them, check that each file is named after its `t` value, check that
their types match `protocol/messages.json` exactly, and decode then re-encode
every fixture through the typed models — so a fixture cannot be silently
dropped, renamed or given a field one side cannot parse.

Both sides ignore unknown fields, so adding a field is backward compatible.
An unknown message type is reported as a typed error and can be answered with
the wire `error` message; it never panics. `hello.json` is the source of truth
for the protocol major: `proto: 1`. A different major is a negotiation failure
whose reason tells the user to update Wandpad.

One fixture per `t` value. These are examples, not test vectors for every field.
