package dev.wandpad.client.session

/** One Host address together with the identity pinned for it. */
data class PinnedHost(val address: HostAddress, val fingerprint: Fingerprint)
