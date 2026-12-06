#!/bin/sh
# Install lianctld as a boot-time system service. Run: sudo ./packaging/install-system.sh
# Expects binaries already built: cargo build --release
set -eu
if pacman -Qq lianctl >/dev/null 2>&1; then
    echo "lianctl is installed as a pacman package — update it with makepkg/pacman instead"
    exit 1
fi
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
NEW_MEMBER=0
if ! id -nG "$USER_NAME" | tr ' ' '\n' | grep -qx lianctl; then
    usermod -aG lianctl "$USER_NAME"
    NEW_MEMBER=1
fi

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

echo "→ screen images dir /var/lib/lianctl/images (group lianctl can add files)"
install -d -o lianctl -g lianctl -m 0770 /var/lib/lianctl
install -d -o lianctl -g lianctl -m 2775 /var/lib/lianctl/images

echo "→ stopping the per-user service (only one daemon may own the devices)"
systemctl --user --machine="$USER_NAME@" disable --now lianctld.service 2>/dev/null || true

echo "→ system service"
install -m644 "$HERE/packaging/system/lianctld.service" /etc/systemd/system/lianctld.service
systemctl daemon-reload
systemctl enable lianctld.service
# restart, not `enable --now`: an already-running daemon must pick up the new binary.
systemctl restart lianctld.service

echo
if [ "$NEW_MEMBER" = 1 ]; then
    echo "Done. Log in again (or run 'newgrp lianctl') so '$USER_NAME' gets the lianctl group, then:"
else
    echo "Done (daemon restarted on the new binary; it needs ~15 s to re-init the AIO)."
fi
echo "  lianctl status"
echo "  journalctl -u lianctld -f"
echo "Edit /etc/lianctl/config.toml with sudo, then: lianctl reload"
