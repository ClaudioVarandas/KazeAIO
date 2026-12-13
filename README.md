# Kaze (風)

Lian Li cooling, RGB and LCD control for Linux.

The device protocol comes from [sgtaziz/lian-li-linux](https://github.com/sgtaziz/lian-li-linux)
(MIT), used as a library and pinned to a release commit. Everything above it, such as the daemon,
fan curves, LCD rendering and UI, is ours.

## Layout

| Path | Purpose |
|---|---|
| `crates/kaze-core` | Adapter: the only code that touches upstream crates |
| `crates/kaze` | CLI (`status`, `reload`, `images`, `preview`, `list`, `probe`, `identify`) |
| `crates/kazed` | Daemon: sensors → curves → fans/pump, screens, lighting |
| `crates/kaze-app` | Desktop app (Slint), English with a PT-PT translation |
| `plasmoid/org.kaze.tray` | Plasma tray widget |
| `packaging/udev` | Device access for group `kaze` |
| `packaging/systemd` | User service for `kazed` (starts at login) |
| `packaging/system`, `packaging/install-system.sh` | Boot-time system service |

## Hardware this targets

| Device | USB ID |
|---|---|
| Galahad II LCD / Vision AIO | `0416:7395` |
| UNI FAN TL controller | `0416:7372` |
| UNI FAN TL LCD (×6) | `04fc:7393` |

## Setup

```sh
sudo groupadd -r kaze && sudo usermod -aG kaze "$USER"   # log in again afterwards
sudo install -m644 packaging/udev/60-kaze.rules /etc/udev/rules.d/
sudo udevadm control --reload && sudo udevadm trigger
```

(`install-system.sh` does all of this for you.)

Build dependencies on Arch: `libusb`, `libjpeg-turbo`, `systemd-libs`, `pkgconf`.

## Usage

```sh
cargo run -p kaze -- list          # bus scan, opens nothing
cargo run -p kaze -- probe         # open devices, read firmware and telemetry
cargo run -p kaze -- probe --json
cargo run -p kaze -- identify      # show "port-fan" on every fan LCD
RUST_LOG=debug cargo run -p kaze -- probe
```

Only one program can drive the devices at a time. Stop L-Connect or the lian-li-linux daemon first.

## Fan curves (`kazed`)

```sh
cargo run -p kazed -- --init        # writes ~/.config/kaze/config.toml
cargo run -p kazed -- --dry-run     # read sensors and compute speeds, write nothing
cargo run -p kazed -- --offline --socket /tmp/t.sock   # same, opens no device (safe next to the daemon)
cargo run -p kazed                  # drive the hardware (Ctrl-C → on_exit_percent)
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
cargo install --path crates/kazed
install -Dm644 packaging/systemd/kazed.service ~/.config/systemd/user/kazed.service
systemctl --user enable --now kazed
journalctl --user -u kazed -f
```

### Run from boot (system service)

The user service starts at login. To control cooling from boot instead:

```sh
cargo build --release
sudo ./packaging/install-system.sh     # undo: sudo ./packaging/uninstall-system.sh
```

The install script:
- installs `/usr/local/bin/kazed` and `/usr/local/bin/kaze`;
- creates the unprivileged system user and group `kaze`, and adds you to the group;
- installs udev rules that give the devices to group `kaze` (the daemon and you);
- copies your `~/.config/kaze/config.toml` to `/etc/kaze/config.toml`;
- disables the per-user service;
- enables a sandboxed `kazed.service`, socket `/run/kaze/kaze.sock`, mode 0660, group `kaze`.

Log in again for the group to apply. Then edit `/etc/kaze/config.toml` with sudo and run
`kaze reload`. Logs: `journalctl -u kazed -f`.

### Profiles and boost

```sh
kaze profile                 # list profiles, ● marks the active one
kaze profile silent          # switch; remembered across restarts and reboots
kaze boost 10m               # every fan and the pump at 100% for 10 min (also 90s, 1h, off)
```

A profile replaces the points of the curves it lists. Curves it doesn't list stay as written in
`[curves]`. The default config defines `silent`, `balance` (the curves as written) and
`performance`. Speeds ramp to a new profile at the outputs' `ramp_up`/`ramp_down`, and the
outputs' min/max limits still apply. The picked profile is stored in
`/var/lib/kaze/state.json`; `default_profile` is used until you pick one.

### Screens

The fan LCDs and the AIO screen can show images, as a slideshow with an optional neon
temperature HUD.

1. Add images (jpg, png or webp). Members of group `kaze` can do this without sudo:
   ```sh
   kaze images add ~/Downloads/*.jpg        # → 480×480, original copied to ../originals
   kaze images add photo.jpg --align top    # keep the top of the photo in the square
   kaze images list
   kaze images rm photo.jpg                 # also removes its saved original
   ```
   Your source files are never moved or deleted. Plain copies into the folder work too, but
   unprepared photos are slower to rotate.
2. Add `[[screen]]` entries to the config (see the commented examples in the default config):
   ```toml
   [[screen]]
   target = { kind = "aio_lcd" }
   images = "/var/lib/kaze/images"
   overlay = ["coolant", "cpu"]

   [[screen]]
   target = { kind = "all_fan_lcds" }    # each fan shows a different image
   images = "/var/lib/kaze/images"
   rotate_s = 300
   ```
3. Run `kaze reload`.

Images are centre-cropped to a square. The fan screens are round, so the corners are not shown.

#### What is printed over the image

`overlay` lists the values printed as lines. A value is a sensor name (`coolant`, `cpu`, `gpu`)
or an output followed by `_rpm` or `_pct` (`pump_rpm`, `pump_pct`, `radiator_rpm`).
The optional `hud` table changes the look:

```toml
[[screen]]
target = { kind = "aio_lcd" }
images = "/var/lib/kaze/images"
overlay = ["cpu", "gpu", "pump_rpm"]
hud = { big = "coolant", ring = "coolant", clock = true, size = "medium",
        band = true, labels = { pump_rpm = "PUMP" }, colors = { cpu = "#ff3cc8" } }
```

| key | meaning |
|---|---|
| `big` | value shown in large numbers at the centre; the `overlay` lines go under it, two per row |
| `ring` | value drawn as a ring around the round edge, coloured by `ring_mode` |
| `ring_mode` | `levels` (default: green / orange / red at the value's `levels`, with the track tinted and notched at each level), `gradient` (smooth green → yellow → red) or `accent` (the `accent` colour) |
| `levels` | per value, `[warn, crit]` in its unit, e.g. `{ coolant = [35, 40], cpu = [75, 90] }`. Defaults: coolant 35/40, cpu 70/85, gpu 70/83, other temperatures 60/75, `_pct` 70/90, `_rpm` 70/90 % of the ring scale |
| `level_colors` | the three level colours, ok / warn / crit (default `["#39ff14", "#ff8a00", "#ff073a"]`) |
| `alert_values` | numbers past their warning level take the level colour (default `true`; temperatures and values with explicit `levels`) |
| `ring_min`, `ring_max` | ring scale (defaults: coolant 25–45°, other temperatures 30–90°, `_pct` 0–100) |
| `position` | `top`, `center` or `bottom` (default), for the lines when there is no `big` |
| `size` | `small`, `medium` (default) or `large` |
| `band` | darken behind the text (default `true`) |
| `clock` | show the time at the top |
| `clock_size` | `small` (default), `medium` or `large` |
| `labels`, `colors` | per value: label instead of LIQ, CPU…, and glow colour `#rrggbb` (also the big number's) |
| `font` | a font family from `fc-list : family`, e.g. `"Hack"` (bold unless you add a style: `"Hack:regular"`). It must be installed system-wide (`/usr/share/fonts`): kazed cannot read your home folder. Unknown fonts fall back to the default, with a warning in the log |
| `accent` | one colour for every value's glow, and the ring in `accent` mode (`colors` and `ring_color` still win where set) |
| `text_color` | fill colour of all the text (default white) |
| `label_color`, `value_color` | fill colour of the labels (LIQ, CPU…) and of the numbers; default `text_color` |
| `ring_color` | one fixed colour for the ring, whatever `ring_mode` says |

The clock and the lines share the top of the screen. When a config has both, the lines shrink
to fit under the clock. The desktop app only offers the clock with the gauge layout (`big`).

In the desktop app the same settings are under Screens → Overlay, Text and Gauge, with a live
preview.

Preview a result without touching any device:
`kaze preview photo.jpg --size 400 --hud "GPU=48°"`.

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
  `electric_current`. The full list is in the default config (`kazed --print-default-config`).

Lighting errors are only logged; they never affect fan control.

### Motherboard and RAM lighting (OpenRGB)

The MSI Mystic Light headers and the RAM are not Lian Li devices. They are handled by
[OpenRGB](https://openrgb.org) with a saved profile, applied at boot and after every resume by
`kaze-openrgb.service`:

1. `pacman -S openrgb`, then set the lighting with `openrgb` (GUI or CLI) and save it as
   profile `kaze-red`. ARGB headers start with 0 LEDs, so give them a size (`-sz`).
2. In `~/.config/OpenRGB/OpenRGB.json`, every `Lian Li …` detector must be `false`, so
   OpenRGB never touches the devices kazed owns. The installer refuses otherwise.
3. Run `sudo packaging/openrgb/install-openrgb.sh`. It copies the settings to
   `/etc/kaze/openrgb` and enables the service.

### Desktop app

`kaze-app` (menu: **Kaze**). An optional first argument opens a page or tab:
`curves`, `screens`, `overlay`, `text`, `gauge`, `lights` (Portuguese names such as `curvas`,
`ecras`, `luzes` work too).

The app is in English, with a bundled European Portuguese translation. The EN / PT switch in
the sidebar is remembered in `~/.config/kaze/app-lang`. Curves, Screens and Lights keep their
edits until **Save**. A bar at the bottom shows what is unsaved and offers **Revert**.

- **Overview**: profile switch, temperatures with a 30-minute chart, every fan and the pump
  (percent, rpm), boost.
- **Curves**: one editor per profile. Drag points, double-click to add one, right-click to
  remove one; the marker shows where the curve sits now. Saving sends the edits to kazed, which
  validates them, keeps the previous file as `config.toml.bak`, rewrites only those lines
  (comments stay) and applies them without a restart.
- **Screens**: the case as it stands. The pump is in the middle and each fan screen is a round
  thumbnail where it sits (rear 1-1, side column 2-1…2-3, bottom 3-1/3-2; the radiator fans have
  no screen). Click one to edit it. A fan either uses the shared `all_fan_lcds` entry ("Same as
  the others") or its own `fan_lcd` entry ("This fan only"). **Identify** shows each fan's number
  for 30 s. The round preview is drawn by the daemon's own renderer. Four tabs:
  - **Images**: every image in rotation (1 min to 1 h) or a single one; brightness.
  - **Overlay**: layout (Lines or Gauge); with Gauge, the clock (No / S / M / L) and the value
    shown big with the ring; with Lines, their position; the temperatures and speeds shown.
  - **Text**: size, dark backdrop, font, and the colours of labels, numbers and glow.
  - **Gauge**: ring colouring (Levels / Gradient / One colour), whether numbers change colour
    past their limits, and −/+ steppers for the orange and red limits of each value shown.

  Every colour row ends with **⋯**, which opens a palette: 22 neon colours, up to 6 vivid
  colours taken from the image on screen, and a `#rrggbb` field. The library at the bottom adds
  images (KDE/GNOME file dialog), reframes them from the saved original (◀ ▲ ● ▼ ▶) and removes
  them.
- **Lights**: effect, colours, speed and direction for the TL fans, the pump ring and the
  radiator fans.

## Arch / CachyOS package

`packaging/arch/PKGBUILD` builds a pacman package from the committed `HEAD` of this checkout:

```sh
cd packaging/arch && makepkg -f
sudo pacman -U kaze-aio-*.pkg.tar.zst    # first time over a script install: sudo ./migrate-from-script.sh
```

The package is named `kaze-aio`, because the AUR's `kaze` is an unrelated music player that AUR helpers would otherwise swap in. Coming from the old `lianctl` package: build, then run `sudo ./migrate-from-lianctl.sh` once.

The package puts the binaries in `/usr/bin` and the units, udev rules, sysusers and tmpfiles in
`/usr/lib`. It also adds `kaze-openrgb-setup`. `/etc/kaze/config.toml` is created from
`/usr/share/kaze/config.toml` only if missing, and is never owned or overwritten by pacman.
Upgrades restart `kazed`. With the package installed, `install-system.sh` refuses to run.

### Talking to the daemon

```sh
kaze status          # temperatures, percent, RPM, and which curve is in control
kaze status --json
kaze reload          # re-read config.toml; invalid configs are rejected, speeds don't jump
```

The daemon listens on `$XDG_RUNTIME_DIR/kaze.sock` (user service) or `/run/kaze/kaze.sock` (system service). Clients try `$KAZE_SOCKET`, then the user socket, then the system socket. The protocol is one JSON line per
request (`{"cmd":"status"}`, `{"cmd":"reload"}`). While it runs, `probe` and `identify` refuse to
start because the daemon owns the devices. A second `kazed` also refuses to start.

It logs at startup, on reload, when an output moves 5 points or more, on sensor or write
failures, and every 10 minutes otherwise. Use `RUST_LOG=debug` to log every tick.

## Updating upstream

Bump `rev` in the root `Cargo.toml`, then `cargo update -p lianli-devices` and re-run `probe`.
