#!/bin/sh
# Remove the system service; optionally re-enable the per-user one.
# Run: sudo ./packaging/uninstall-system.sh
set -eu
[ "$(id -u)" = 0 ] || { echo "run with sudo" >&2; exit 1; }
systemctl disable --now lianctld.service 2>/dev/null || true
rm -f /etc/systemd/system/lianctld.service
systemctl daemon-reload
rm -f /usr/local/bin/lianctld /usr/local/bin/lianctl
echo "Removed the system service and binaries."
echo "Kept: /etc/lianctl, the udev rule, user/group lianctl (remove by hand if wanted)."
if [ -n "${SUDO_USER:-}" ]; then
    systemctl --user --machine="$SUDO_USER@" enable --now lianctld.service 2>/dev/null \
        && echo "Re-enabled the per-user service for $SUDO_USER." || true
fi
