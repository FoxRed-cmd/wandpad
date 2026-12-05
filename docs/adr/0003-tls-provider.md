# TLS provider: rustls with a pure-Rust provider and an SPKI fingerprint pin

The Host speaks TLS 1.3 through `rustls` and `tokio-rustls`. The default
`rustls` crypto provider is ring/aws-lc-rs, which compiles C and assembly for
the target. This slice must keep `cargo check --target
x86_64-pc-windows-msvc` working from a Linux machine without the MSVC C
toolchain, so the Host uses
[`rustls-pure`](https://crates.io/crates/rustls-pure) instead: a RustCrypto
provider with no C or assembly, TLS 1.3 only, supporting ECDSA P-256
certificates. The certificate generator is `rcgen` with a small local
`SigningKey` adapter over RustCrypto `p256`, so no C crypto library enters the
Host build.

The Host identity is the SHA-256 of the certificate's SubjectPublicKeyInfo
(SPKI), not its issuer or CN. That is the value OkHttp calls a `sha256/` pin,
and it is stable when the certificate is re-encoded. The Client trusts exactly
that digest through a pin-checking `X509TrustManager` plus a pin-checking
hostname verifier; it never installs a trust-all manager and never falls back
to plaintext. The certificate is self-signed, so the platform CA store cannot
validate it — the pin is the trust anchor.

**Considered Options**: ring or aws-lc-rs (audited, but needs a C toolchain and
breaks the Linux-to-Windows cross-check); a trust-all `TrustManager` filtered by
OkHttp `CertificatePinner` (pinning and chain validation become one check, and
a misconfigured pinner silently trusts everything); fingerprinting the whole
certificate DER (works, but does not map to OkHttp pins and changes if the
certificate is re-encoded); mDNS/TOFU discovery (weaker than the pin; deferred
to #8/#9).

**Consequences**: the provider has no outside security audit, so this is a
deliberate trade-off for a self-hosted LAN tool; it is checked against
Wycheproof vectors and interoperates with OpenSSL/GnuTLS/curl per its upstream
notes. TLS is limited to 1.3 and ECDSA/Ed25519 certificates, which matches the
spec. The manual fingerprint entry is temporary until QR/manual pairing (#8)
delivers it automatically; saved Hosts (#9) will extend the per-address pin
store.

## Identity storage permissions

On Unix the certificate and PKCS#8 key are published with mode `0600`; a
pre-existing permissive file is tightened to `0600` when it is loaded. On
Windows there is no POSIX mode: protection relies on the per-user ACL that
`%APPDATA%\Wandpad` inherits from the signed-in user's profile. The files are
still create-only on both platforms (complete sibling temporary files, then a
create-exclusive `hard_link`), so a race cannot replace an existing identity and
a partial pair is an error rather than a silent regeneration.

## Android TLS 1.3 below API 29

`minSdk` stays 26 as the spec requires. Android's platform Conscrypt only
enables TLS 1.3 from Android 10 (API 29); API 26–28 stop at TLS 1.2. The Client
therefore bundles `org.conscrypt:conscrypt-android:2.10.0` (Apache-2.0) and
installs its provider at the top of the JCA list in `WandpadApplication` when
`Build.VERSION.SDK_INT < Q`, before any TLS use. The provider is registered
under the distinct name `ConscryptWandpad` so it does not collide with the
older platform Conscrypt. Conscrypt's published capabilities state that it
supports Android API 21+ and TLS 1.0–1.3, and that its `TLS` `SSLContext`
enables TLS 1.0–1.3. OkHttp then selects it as the platform provider.

| Android API | TLS provider | TLS 1.3 |
| --- | --- | --- |
| 26–28 | bundled Conscrypt 2.10.0 | yes (Conscrypt CAPABILITIES: TLS1.0–1.3, API 21+) |
| 29+ | platform Conscrypt | yes |

This keeps the Host TLS 1.3-only without raising `minSdk` or reintroducing TLS
1.2. If a platform ever refuses the bundled provider, the Client fails the
handshake and reports a connection error; it never falls back to TLS 1.2.

