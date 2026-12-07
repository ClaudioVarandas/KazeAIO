#!/bin/sh
# Install the OpenRGB lighting profile (RAM + motherboard) as a system service.
# (Installed as kaze-openrgb-setup by the Arch package.)
# Run with sudo from your user account: it copies YOUR ~/.config/OpenRGB
# settings (detector list, zone sizes, the kaze-red profile).
set -eu
[ "$(id -u)" -eq 0 ] || { echo "run with sudo"; exit 1; }
USER_HOME=$(getent passwd "${SUDO_USER:?run via sudo from your user}" | cut -d: -f6)
SRC="$USER_HOME/.config/OpenRGB"
PROFILE=kaze-red
HERE=$(dirname "$(readlink -f "$0")")

command -v openrgb >/dev/null || { echo "openrgb is not installed (pacman -S openrgb)"; exit 1; }
[ -f "$SRC/profiles/$PROFILE.json" ] || { echo "no profile $SRC/profiles/$PROFILE.json"; exit 1; }
python3 - "$SRC/OpenRGB.json" <<'PY'
import json, sys
d = json.load(open(sys.argv[1])).get("Detectors", {}).get("detectors", {})
on = [k for k, v in d.items() if k.startswith("Lian Li") and v]
if not any(k.startswith("Lian Li") for k in d) or on:
    sys.exit("refusing: Lian Li detectors are not all disabled in OpenRGB.json")
PY

echo "→ /etc/kaze/openrgb (copy of $SRC)"
install -d -m 0755 /etc/kaze/openrgb/profiles
install -m 0644 "$SRC/OpenRGB.json" /etc/kaze/openrgb/OpenRGB.json
install -m 0644 "$SRC/profiles/$PROFILE.json" "/etc/kaze/openrgb/profiles/$PROFILE.json"

echo "→ kaze-openrgb.service"
# The Arch package ships the unit in /usr/lib; a script install puts it in /etc.
if [ ! -f /usr/lib/systemd/system/kaze-openrgb.service ]; then
    install -m 0644 "$HERE/kaze-openrgb.service" /etc/systemd/system/
fi
systemctl daemon-reload
systemctl enable kaze-openrgb.service
systemctl restart kaze-openrgb.service
systemctl --no-pager --lines=3 status kaze-openrgb.service || true
echo "Done. To change colours: set them with openrgb, save as '$PROFILE', re-run this script."
