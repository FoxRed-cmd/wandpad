# Protocol fixtures

JSON examples of every wire message in the v1 protocol (`docs/spec.md`, section 5).

The fixtures are the shared contract between the Host and the Client. Both test
suites load them, check that each file is named after its `t` value, and check
that their types match `protocol/messages.json` exactly — so a fixture cannot
be silently dropped or renamed without one side going red. Field-level
serialisation tests arrive with the protocol types themselves.

One fixture per `t` value. These are examples, not test vectors for every field;
the Rust types and the Kotlin serializers will grow to match them as the slices
land. `hello.json` is the source of truth for the protocol version.
