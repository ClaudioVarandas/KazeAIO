# lianctl

Lian Li cooling, RGB and LCD control for Linux.

The device protocol comes from [sgtaziz/lian-li-linux](https://github.com/sgtaziz/lian-li-linux)
(MIT), used as a library and pinned to a release commit. Everything above it, such as the daemon,
fan curves, LCD rendering and UI, is ours.

## Layout

| Path | Purpose |
|---|---|
| `crates/lianctl-core` | Adapter: the only code that touches upstream crates |
| `crates/lianctl` | CLI (`status`, `reload`, `images`, `preview`, `list`, `probe`, `identify`) |
| `crates/lianctld` | Curve daemon: sensors → curves → fans/pump |
| `packaging/udev` | Device access for group `lianctl` |
| `packaging/systemd` | User service for `lianctld` (starts at login) |
| `packaging/system`, `packaging/install-system.sh` | Boot-time system service |

## Hardware this targets

| Device | USB ID |
|---|---|
| Galahad II LCD / Vision AIO | `0416:7395` |
| UNI FAN TL controller | `0416:7372` |
| UNI FAN TL LCD (×6) | `04fc:7393` |

## Setup

```sh
sudo groupadd -r lianctl && sudo usermod -aG lianctl "$USER"   # log in again afterwards
sudo install -m644 packaging/udev/60-lianctl.rules /etc/udev/rules.d/
sudo udevadm control --reload && sudo udevadm trigger
```

(`install-system.sh` does all of this for you.)

Build dependencies on Arch: `libusb`, `libjpeg-turbo`, `systemd-libs`, `pkgconf`.

## Usage

```sh
cargo run -p lianctl -- list          # bus scan, opens nothing
cargo run -p lianctl -- probe         # open devices, read firmware and telemetry
cargo run -p lianctl -- probe --json
cargo run -p lianctl -- identify      # show "port-fan" on every fan LCD
RUST_LOG=debug cargo run -p lianctl -- probe
```

Only one program can drive the devices at a time. Stop L-Connect or the lian-li-linux daemon first.

## Fan curves (`lianctld`)

```sh
cargo run -p lianctld -- --init        # writes ~/.config/lianctl/config.toml
cargo run -p lianctld -- --dry-run     # read sensors and compute speeds, write nothing
cargo run -p lianctld -- --offline --socket /tmp/t.sock   # same, opens no device (safe next to the daemon)
cargo run -p lianctld                  # drive the hardware (Ctrl-C → on_exit_percent)
```

- **Sensors:** hwmon by chip and label (`k10temp`/`Tctl`), NVIDIA via NVML, AIO coolant, or
  `file`, a file holding °C written by your own script.
- **Curves:** `[temp, percent]` points with linear interpolation. An output follows the
  **highest** of its curves.
- **Smoothing:** a per-sensor EMA (`smoothing_s`), plus per-output `hysteresis_c`,
  `ramp_up`/`ramp_down` (%/s) and `min_percent`/`max_percent`.
- **Failsafe:** if a sensor fails 3 reads in a row, every output using it jumps straight to
  100%, ignoring ramps and `max_percent`. When the sensor recovers, the output resumes from
  inside its range. On exit, all outputs go to `on_exit_percent`.
- **Pump:** percent of the pump's RPM range (Galahad II Vision: 800–3600 RPM).

Run as a user service:

```sh
cargo install --path crates/lianctld
install -Dm644 packaging/systemd/lianctld.service ~/.config/systemd/user/lianctld.service
systemctl --user enable --now lianctld
journalctl --user -u lianctld -f
```

### Run from boot (system service)

The user service starts at login. To control cooling from boot instead:

```sh
cargo build --release
sudo ./packaging/install-system.sh     # undo: sudo ./packaging/uninstall-system.sh
```

The install script:
- installs `/usr/local/bin/lianctld` and `/usr/local/bin/lianctl`;
- creates the unprivileged system user and group `lianctl`, and adds you to the group;
- installs udev rules that give the devices to group `lianctl` (the daemon and you);
- copies your `~/.config/lianctl/config.toml` to `/etc/lianctl/config.toml`;
- disables the per-user service;
- enables a sandboxed `lianctld.service`, socket `/run/lianctl/lianctl.sock`, mode 0660, group `lianctl`.

Log in again for the group to apply. Then edit `/etc/lianctl/config.toml` with sudo and run
`lianctl reload`. Logs: `journalctl -u lianctld -f`.

### Profiles and boost

```sh
lianctl profile                 # list profiles, ● marks the active one
lianctl profile silent          # switch; remembered across restarts and reboots
lianctl boost 10m               # every fan and the pump at 100% for 10 min (also 90s, 1h, off)
```

A profile replaces the points of the curves it lists. Curves it doesn't list stay as written in
`[curves]`. The default config defines `silent`, `balance` (the curves as written) and
`performance`. Speeds ramp to a new profile at the outputs' `ramp_up`/`ramp_down`, and the
outputs' min/max limits still apply. The picked profile is stored in
`/var/lib/lianctl/state.json`; `default_profile` is used until you pick one.

### Screens

The fan LCDs and the AIO screen can show images, as a slideshow with an optional neon
temperature HUD.

1. Add images (jpg, png or webp). Members of group `lianctl` can do this without sudo:
   ```sh
   lianctl images add ~/Downloads/*.jpg        # → 480×480, original copied to ../originals
   lianctl images add photo.jpg --align top    # keep the top of the photo in the square
   lianctl images list
   lianctl images rm photo.jpg                 # also removes its saved original
   ```
   Your source files are never moved or deleted. Plain copies into the folder work too, but
   unprepared photos are slower to rotate.
2. Add `[[screen]]` entries to the config (see the commented examples in the default config):
   ```toml
   [[screen]]
   target = { kind = "aio_lcd" }
   images = "/var/lib/lianctl/images"
   overlay = ["coolant", "cpu"]

   [[screen]]
   target = { kind = "all_fan_lcds" }    # each fan shows a different image
   images = "/var/lib/lianctl/images"
   rotate_s = 300
   ```
3. Run `lianctl reload`.

Images are centre-cropped to a square. The fan screens are round, so the corners are not shown.
Preview a result without touching any device:
`lianctl preview photo.jpg --size 400 --hud "GPU=48°"`.

The daemon re-sends every screen every 30 s, so a screen that resets (resume, USB) gets its
image back.

### Lighting

Hardware effects for the TL fans and the AIO, set once in the config. The daemon re-sends
them after boot, resume and USB resets.

```toml
[[rgb]]                                 # top ring of every TL fan
target = { kind = "all_tl" }
scope = "top"
mode = "static"
colors = ["#ff0028"]

[[rgb]]                                 # bottom ring
target = { kind = "all_tl" }
scope = "bottom"
mode = "static"
colors = ["#8a00ff"]

[[rgb]]
target = { kind = "aio_pump" }          # pump-head ring; scope inner/outer also works
mode = "breathing"
colors = ["#ff0028", "#8a00ff"]
speed = 1
```

- Targets: `tl_port` (with `port = 1..3`), `all_tl` (every port without its own entry for
  that scope), `aio_pump`, and `aio_fans` (fans plugged into the AIO).
- `speed` and `brightness` go from 0 to 4. Each effect takes up to 4 colours.
- AIO modes: `off`, `static`, `rainbow`, `rainbow_morph`, `breathing`, `runway`, `meteor`.
- TL fans support those plus 22 more, such as `color_cycle`, `wave`, `meteor_shower` and
  `electric_current`. The full list is in the default config (`lianctld --print-default-config`).

Lighting errors are only logged; they never affect fan control.

### Motherboard and RAM lighting (OpenRGB)

The MSI Mystic Light headers and the RAM are not Lian Li devices. They are handled by
[OpenRGB](https://openrgb.org) with a saved profile, applied at boot and after every resume by
`lianctl-openrgb.service`:

1. `pacman -S openrgb`, then set the lighting with `openrgb` (GUI or CLI) and save it as
   profile `lianctl-red`. ARGB headers start with 0 LEDs, so give them a size (`-sz`).
2. In `~/.config/OpenRGB/OpenRGB.json`, every `Lian Li …` detector must be `false`, so
   OpenRGB never touches the devices lianctld owns. The installer refuses otherwise.
3. Run `sudo packaging/openrgb/install-openrgb.sh`. It copies the settings to
   `/etc/lianctl/openrgb` and enables the service.

### Arch / CachyOS package

`packaging/arch/PKGBUILD` builds a pacman package from the committed `HEAD` of this checkout:

```sh
cd packaging/arch && makepkg -f
sudo pacman -U lianctl-*.pkg.tar.zst    # first time over a script install: sudo ./migrate-from-script.sh
```

The package puts the binaries in `/usr/bin` and the units, udev rules, sysusers and tmpfiles in
`/usr/lib`. It also adds `lianctl-openrgb-setup`. `/etc/lianctl/config.toml` is created from
`/usr/share/lianctl/config.toml` only if missing, and is never owned or overwritten by pacman.
Upgrades restart `lianctld`. With the package installed, `install-system.sh` refuses to run.

### Talking to the daemon

```sh
lianctl status          # temperatures, percent, RPM, and which curve is in control
lianctl status --json
lianctl reload          # re-read config.toml; invalid configs are rejected, speeds don't jump
```

The daemon listens on `$XDG_RUNTIME_DIR/lianctl.sock` (user service) or `/run/lianctl/lianctl.sock` (system service). Clients try `$LIANCTL_SOCKET`, then the user socket, then the system socket. The protocol is one JSON line per
request (`{"cmd":"status"}`, `{"cmd":"reload"}`). While it runs, `probe` and `identify` refuse to
start because the daemon owns the devices. A second `lianctld` also refuses to start.

It logs at startup, on reload, when an output moves 5 points or more, on sensor or write
failures, and every 10 minutes otherwise. Use `RUST_LOG=debug` to log every tick.

## Updating upstream

Bump `rev` in the root `Cargo.toml`, then `cargo update -p lianli-devices` and re-run `probe`.
