package dev.wandpad.client.session

/** The Host endpoint the M0 Client connects to. */
data class HostAddress(val host: String, val port: Int) {
    /** The plaintext WebSocket URL for this endpoint. */
    val url: String get() = "ws://$host:$port/"

    /** The durable `host:port` form shown in the connect field. */
    val text: String get() = "$host:$port"

    companion object {
        /** Loopback through `adb reverse tcp:17321 tcp:17321`. */
        const val DEFAULT_TEXT = "127.0.0.1:17321"

        val DEFAULT = HostAddress(host = "127.0.0.1", port = 17321)

        /**
         * Parse `host:port`, returning null for anything that cannot safely
         * become a WebSocket URL.
         *
         * M0 intentionally accepts only a DNS name or IPv4 literal; the full
         * saved-Hosts feature (#9) can grow IPv6 and discovery later.
         */
        fun parse(text: String): HostAddress? {
            val trimmed = text.trim()
            val colon = trimmed.lastIndexOf(':')
            if (colon <= 0 || colon == trimmed.lastIndex) {
                return null
            }
            val host = trimmed.substring(0, colon)
            val port = trimmed.substring(colon + 1).toIntOrNull() ?: return null
            if (!HOST.matches(host)) {
                return null
            }
            if (port !in 1..65535) {
                return null
            }
            return HostAddress(host = host, port = port)
        }

        private val HOST = Regex("^[A-Za-z0-9](?:[A-Za-z0-9.-]*[A-Za-z0-9])?$")
    }
}
