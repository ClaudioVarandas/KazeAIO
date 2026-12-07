#!/bin/sh
# One-time rename lianctl → kaze (package, paths, system user, units).
# Build first (as your user): cd packaging/arch && makepkg -f --nodeps
# Then: sudo ./migrate-from-lianctl.sh
# Old /etc/lianctl and /var/lib/lianctl are kept as *.old.
set -eu
[ "$(id -u)" -eq 0 ] || { echo "run with sudo"; exit 1; }
: "${SUDO_USER:?run via sudo from your user}"
HERE=$(dirname "$(readlink -f "$0")")
PKG=$(ls -t "$HERE"/kaze-cooling-*.pkg.tar.zst 2>/dev/null | grep -v debug | head -1 || true)
[ -n "$PKG" ] || { echo "no kaze package in $HERE — run makepkg -f --nodeps there first"; exit 1; }

echo "→ installing $(basename "$PKG") (no files shared with lianctl)"
pacman -U --noconfirm "$PKG"

echo "→ stopping lianctld"
systemctl disable --now lianctld.service lianctl-openrgb.service 2>/dev/null || true

echo "→ config → /etc/kaze"
install -d -m 0755 /etc/kaze
if [ -f /etc/lianctl/config.toml ]; then
    sed -e 's#lianctld#kazed#g' -e 's#lianctl#kaze#g' /etc/lianctl/config.toml > /etc/kaze/config.toml
    chmod 0644 /etc/kaze/config.toml
fi
if [ -d /etc/lianctl/openrgb ]; then
    rm -rf /etc/kaze/openrgb
    cp -a /etc/lianctl/openrgb /etc/kaze/openrgb
    if [ -f /etc/kaze/openrgb/profiles/lianctl-red.json ]; then
        mv /etc/kaze/openrgb/profiles/lianctl-red.json /etc/kaze/openrgb/profiles/kaze-red.json
    fi
fi

echo "→ images, originals, profile → /var/lib/kaze"
install -d -o kaze -g kaze -m 0770 /var/lib/kaze
for d in images originals; do
    install -d -o kaze -g kaze -m 2775 "/var/lib/kaze/$d"
    if [ -d "/var/lib/lianctl/$d" ]; then
        cp -a "/var/lib/lianctl/$d/." "/var/lib/kaze/$d/"
    fi
done
[ -f /var/lib/lianctl/state.json ] && cp /var/lib/lianctl/state.json /var/lib/kaze/state.json
chown -R kaze:kaze /var/lib/kaze
chmod 0770 /var/lib/kaze
chmod 2775 /var/lib/kaze/images /var/lib/kaze/originals

echo "→ $SUDO_USER joins group kaze"
usermod -aG kaze "$SUDO_USER"

echo "→ removing lianctl"
if pacman -Qq lianctl >/dev/null 2>&1; then
    pacman -R --noconfirm lianctl
fi
userdel lianctl 2>/dev/null || true
groupdel lianctl 2>/dev/null || true
[ -d /etc/lianctl ] && mv /etc/lianctl /etc/lianctl.old
[ -d /var/lib/lianctl ] && mv /var/lib/lianctl /var/lib/lianctl.old

echo "→ starting kazed"
udevadm control --reload
udevadm trigger --subsystem-match=usb --subsystem-match=hidraw
sleep 1
systemctl enable --now kazed.service
if [ -d /etc/kaze/openrgb ]; then
    systemctl enable --now kaze-openrgb.service
fi
echo
echo "Done: $(pacman -Q kaze-cooling). The AIO needs ~15 s to re-init."
echo "Log out and back in (group kaze), then: kaze status"
echo "Old files: /etc/lianctl.old /var/lib/lianctl.old (delete when happy)."
