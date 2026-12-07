#!/bin/sh
# One-time switch from packaging/install-system.sh to the pacman package.
# Build first (as your user): cd packaging/arch && makepkg -f
# Then: sudo ./migrate-from-script.sh
# Keeps /etc/kaze (config, OpenRGB copy) and /var/lib/kaze (images, profile).
set -eu
[ "$(id -u)" -eq 0 ] || { echo "run with sudo"; exit 1; }
HERE=$(dirname "$(readlink -f "$0")")
PKG=$(ls -t "$HERE"/kaze-cooling-*.pkg.tar.zst 2>/dev/null | grep -v debug | head -1 || true)
[ -n "$PKG" ] || { echo "no package in $HERE — run makepkg -f there first (as your user)"; exit 1; }

echo "→ installing $(basename "$PKG")"
# The script install left this unowned file at the package's path.
pacman -U --noconfirm --overwrite /usr/lib/sysusers.d/kaze.conf "$PKG"

# Only after a successful install: drop the script-install copies, which
# would shadow the packaged ones (/etc units override /usr/lib units).
OPENRGB_WAS_ENABLED=no
if [ -f /etc/systemd/system/kaze-openrgb.service ]; then
    systemctl is-enabled --quiet kaze-openrgb.service && OPENRGB_WAS_ENABLED=yes
    systemctl disable kaze-openrgb.service 2>/dev/null || true
    rm -f /etc/systemd/system/kaze-openrgb.service
fi
if [ -f /etc/systemd/system/kazed.service ]; then
    systemctl disable kazed.service 2>/dev/null || true
    rm -f /etc/systemd/system/kazed.service
fi
rm -f /usr/local/bin/kazed /usr/local/bin/kaze /etc/udev/rules.d/60-kaze.rules
echo "→ removed the script-install copies"

systemctl daemon-reload
udevadm control --reload
udevadm trigger --subsystem-match=usb --subsystem-match=hidraw
systemd-tmpfiles --create /usr/lib/tmpfiles.d/kaze.conf

echo "→ kazed from the package"
systemctl enable kazed.service
systemctl restart kazed.service
if [ "$OPENRGB_WAS_ENABLED" = yes ]; then
    systemctl enable --now kaze-openrgb.service
fi
echo
echo "Done: $(pacman -Q kaze-cooling). The AIO needs ~15 s to re-init."
echo "  kaze status"
echo "Updates from now on: commit, then cd packaging/arch && makepkg -f (--nodeps if cargo comes from rustup) && sudo pacman -U kaze-cooling-*.pkg.tar.zst"
