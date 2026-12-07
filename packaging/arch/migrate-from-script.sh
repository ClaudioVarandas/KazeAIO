#!/bin/sh
# One-time switch from packaging/install-system.sh to the pacman package.
# Build first (as your user): cd packaging/arch && makepkg -f
# Then: sudo ./migrate-from-script.sh
# Keeps /etc/lianctl (config, OpenRGB copy) and /var/lib/lianctl (images, profile).
set -eu
[ "$(id -u)" -eq 0 ] || { echo "run with sudo"; exit 1; }
HERE=$(dirname "$(readlink -f "$0")")
PKG=$(ls -t "$HERE"/lianctl-*.pkg.tar.zst 2>/dev/null | grep -v debug | head -1 || true)
[ -n "$PKG" ] || { echo "no package in $HERE — run makepkg -f there first (as your user)"; exit 1; }

echo "→ installing $(basename "$PKG")"
# The script install left this unowned file at the package's path.
pacman -U --noconfirm --overwrite /usr/lib/sysusers.d/lianctl.conf "$PKG"

# Only after a successful install: drop the script-install copies, which
# would shadow the packaged ones (/etc units override /usr/lib units).
OPENRGB_WAS_ENABLED=no
if [ -f /etc/systemd/system/lianctl-openrgb.service ]; then
    systemctl is-enabled --quiet lianctl-openrgb.service && OPENRGB_WAS_ENABLED=yes
    systemctl disable lianctl-openrgb.service 2>/dev/null || true
    rm -f /etc/systemd/system/lianctl-openrgb.service
fi
if [ -f /etc/systemd/system/lianctld.service ]; then
    systemctl disable lianctld.service 2>/dev/null || true
    rm -f /etc/systemd/system/lianctld.service
fi
rm -f /usr/local/bin/lianctld /usr/local/bin/lianctl /etc/udev/rules.d/60-lianctl.rules
echo "→ removed the script-install copies"

systemctl daemon-reload
udevadm control --reload
udevadm trigger --subsystem-match=usb --subsystem-match=hidraw
systemd-tmpfiles --create /usr/lib/tmpfiles.d/lianctl.conf

echo "→ lianctld from the package"
systemctl enable lianctld.service
systemctl restart lianctld.service
if [ "$OPENRGB_WAS_ENABLED" = yes ]; then
    systemctl enable --now lianctl-openrgb.service
fi
echo
echo "Done: $(pacman -Q lianctl). The AIO needs ~15 s to re-init."
echo "  lianctl status"
echo "Updates from now on: commit, then cd packaging/arch && makepkg -f (--nodeps if cargo comes from rustup) && sudo pacman -U lianctl-*.pkg.tar.zst"
