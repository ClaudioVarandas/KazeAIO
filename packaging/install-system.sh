#!/bin/sh
# Install lianctld as a boot-time system service. Run: sudo ./packaging/install-system.sh
# Expects binaries already built: cargo build --release
set -eu
[ "$(id -u)" = 0 ] || { echo "run with sudo" >&2; exit 1; }
USER_NAME="${SUDO_USER:?run via sudo from your user account}"
HERE="$(cd "$(dirname "$0")/.." && pwd)"
BIN="$HERE/target/release"
[ -x "$BIN/lianctld" ] && [ -x "$BIN/lianctl" ] || { echo "build first: cargo build --release" >&2; exit 1; }

echo "→ binaries → /usr/local/bin"
install -m755 "$BIN/lianctld" "$BIN/lianctl" /usr/local/bin/

echo "→ system user/group lianctl"
install -Dm644 "$HERE/packaging/system/lianctl.sysusers" /usr/lib/sysusers.d/lianctl.conf
systemd-sysusers /usr/lib/sysusers.d/lianctl.conf
usermod -aG lianctl "$USER_NAME"

echo "→ udev rules"
install -m644 "$HERE/packaging/udev/60-lianctl.rules" /etc/udev/rules.d/60-lianctl.rules
udevadm control --reload
udevadm trigger --subsystem-match=usb --subsystem-match=hidraw

echo "→ config /etc/lianctl/config.toml"
if [ -e /etc/lianctl/config.toml ]; then
    echo "  exists, keeping it"
else
    USER_CFG="$(getent passwd "$USER_NAME" | cut -d: -f6)/.config/lianctl/config.toml"
    if [ -e "$USER_CFG" ]; then
        install -Dm644 "$USER_CFG" /etc/lianctl/config.toml
        echo "  copied from $USER_CFG"
    else
        mkdir -p /etc/lianctl
        /usr/local/bin/lianctld --print-default-config > /etc/lianctl/config.toml
        chmod 644 /etc/lianctl/config.toml
        echo "  wrote defaults"
    fi
fi

echo "→ stopping the per-user service (only one daemon may own the devices)"
systemctl --user --machine="$USER_NAME@" disable --now lianctld.service 2>/dev/null || true

echo "→ system service"
install -m644 "$HERE/packaging/system/lianctld.service" /etc/systemd/system/lianctld.service
systemctl daemon-reload
systemctl enable --now lianctld.service

echo
echo "Done. Log in again (or run 'newgrp lianctl') so '$USER_NAME' gets the lianctl group, then:"
echo "  lianctl status"
echo "  journalctl -u lianctld -f"
echo "Edit /etc/lianctl/config.toml with sudo, then: lianctl reload"
