#!/bin/sh
# Install kazed as a boot-time system service. Run: sudo ./packaging/install-system.sh
# Expects binaries already built: cargo build --release
set -eu
if pacman -Qq kaze >/dev/null 2>&1; then
    echo "kaze is installed as a pacman package — update it with makepkg/pacman instead"
    exit 1
fi
[ "$(id -u)" = 0 ] || { echo "run with sudo" >&2; exit 1; }
USER_NAME="${SUDO_USER:?run via sudo from your user account}"
HERE="$(cd "$(dirname "$0")/.." && pwd)"
BIN="$HERE/target/release"
[ -x "$BIN/kazed" ] && [ -x "$BIN/kaze" ] || { echo "build first: cargo build --release" >&2; exit 1; }

echo "→ binaries → /usr/local/bin"
install -m755 "$BIN/kazed" "$BIN/kaze" /usr/local/bin/

echo "→ system user/group kaze"
install -Dm644 "$HERE/packaging/system/kaze.sysusers" /usr/lib/sysusers.d/kaze.conf
systemd-sysusers /usr/lib/sysusers.d/kaze.conf
NEW_MEMBER=0
if ! id -nG "$USER_NAME" | tr ' ' '\n' | grep -qx kaze; then
    usermod -aG kaze "$USER_NAME"
    NEW_MEMBER=1
fi

echo "→ udev rules"
install -m644 "$HERE/packaging/udev/60-kaze.rules" /etc/udev/rules.d/60-kaze.rules
udevadm control --reload
udevadm trigger --subsystem-match=usb --subsystem-match=hidraw

echo "→ config /etc/kaze/config.toml"
if [ -e /etc/kaze/config.toml ]; then
    echo "  exists, keeping it"
else
    USER_CFG="$(getent passwd "$USER_NAME" | cut -d: -f6)/.config/kaze/config.toml"
    if [ -e "$USER_CFG" ]; then
        install -Dm644 "$USER_CFG" /etc/kaze/config.toml
        echo "  copied from $USER_CFG"
    else
        mkdir -p /etc/kaze
        /usr/local/bin/kazed --print-default-config > /etc/kaze/config.toml
        chmod 644 /etc/kaze/config.toml
        echo "  wrote defaults"
    fi
fi

echo "→ screen images dir /var/lib/kaze/images (group kaze can add files)"
install -d -o kaze -g kaze -m 0770 /var/lib/kaze
install -d -o kaze -g kaze -m 2775 /var/lib/kaze/images

echo "→ stopping the per-user service (only one daemon may own the devices)"
systemctl --user --machine="$USER_NAME@" disable --now kazed.service 2>/dev/null || true

echo "→ system service"
install -m644 "$HERE/packaging/system/kazed.service" /etc/systemd/system/kazed.service
systemctl daemon-reload
systemctl enable kazed.service
# restart, not `enable --now`: an already-running daemon must pick up the new binary.
systemctl restart kazed.service

echo
if [ "$NEW_MEMBER" = 1 ]; then
    echo "Done. Log in again (or run 'newgrp kaze') so '$USER_NAME' gets the kaze group, then:"
else
    echo "Done (daemon restarted on the new binary; it needs ~15 s to re-init the AIO)."
fi
echo "  kaze status"
echo "  journalctl -u kazed -f"
echo "Edit /etc/kaze/config.toml with sudo, then: kaze reload"
