# Protocol fixtures

JSON examples of every message in the v1 wire protocol (`docs/spec.md`, section 5).

The fixtures are the shared contract between the Host and the Client: both test
suites load them and assert they are well-formed envelopes, so a fixture can
never drift into something one side cannot read.

One message per file, named after its `t` value. These are examples, not test
vectors for every field; the Rust types and the Kotlin serializers will grow to
match them as the slices land.
