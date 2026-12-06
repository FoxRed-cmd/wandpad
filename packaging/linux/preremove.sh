#!/bin/sh
# nFPM pre-remove hook shared by the .deb and .rpm packages.
#
# Runs before the binary disappears, so `wandpad setup --remove` can reverse
# exactly the udev rule and group memberships that setup recorded. It runs as
# root here, where `wandpad` takes the direct (no pkexec) path. The hook is
# best-effort: a failure is surfaced but does not block the package removal.

set -u

action=${1:-remove}
case "$action" in
    remove | 0) ;;
    # deb passes "upgrade"; rpm passes "1". An upgrade keeps the setup.
    *) exit 0 ;;
esac

if [ ! -x /usr/bin/wandpad ]; then
    exit 0
fi

if ! /usr/bin/wandpad setup --remove; then
    echo "wandpad: warning: could not fully undo the /dev/uinput setup." >&2
    echo "wandpad: run 'sudo wandpad setup --remove' after the removal to retry." >&2
fi

exit 0
