#!/usr/bin/env bash
# Fail when a Play Services, Firebase, analytics or crash-reporting dependency
# reaches the release runtime classpath. Run from anywhere in the repository.
set -euo pipefail

cd "$(dirname "$0")/.."

report="$(./gradlew --no-daemon -q :app:dependencies --configuration releaseRuntimeClasspath)"
if matches="$(printf '%s\n' "$report" | grep -Ei 'play-services|firebase|analytics|crashlytics')"; then
    printf '%s\n' "$matches"
    echo "::error::Forbidden SDKs on the release runtime classpath" >&2
    exit 1
fi

echo "releaseRuntimeClasspath is free of Play Services, Firebase, analytics and Crashlytics."
