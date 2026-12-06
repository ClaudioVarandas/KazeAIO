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
    HOME_DIR="$(getent passwd "$SUDO_USER" | cut -d: -f6)"
    if [ -x "$HOME_DIR/.cargo/bin/lianctld" ]; then
        systemctl --user --machine="$SUDO_USER@" enable --now lianctld.service 2>/dev/null \
            && echo "Re-enabled the per-user service for $SUDO_USER." || true
    else
        echo "To go back to the per-user service:"
        echo "  cargo install --path crates/lianctld --path crates/lianctl"
        echo "  systemctl --user enable --now lianctld"
        echo "(and re-add TAG+=\"uaccess\" to the udev rule, or stay in group lianctl)"
    fi
fi
