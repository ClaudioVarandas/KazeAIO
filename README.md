# lianctl

Lian Li cooling, RGB and LCD control for Linux.

The device protocol comes from [sgtaziz/lian-li-linux](https://github.com/sgtaziz/lian-li-linux)
(MIT), used as a library and pinned to a release commit. Everything above it, such as the daemon,
fan curves, LCD rendering and UI, is ours.

## Layout

| Path | Purpose |
|---|---|
| `crates/lianctl-core` | Adapter: the only code that touches upstream crates |
| `crates/lianctl` | CLI (`status`, `reload`, `list`, `probe`, `identify`) |
| `crates/lianctld` | Curve daemon: sensors → curves → fans/pump |
| `packaging/udev` | Rules for non-root access |
| `packaging/systemd` | User service for `lianctld` |

## Hardware this targets

| Device | USB ID |
|---|---|
| Galahad II LCD / Vision AIO | `0416:7395` |
| UNI FAN TL controller | `0416:7372` |
| UNI FAN TL LCD (×6) | `04fc:7393` |

## Setup

```sh
sudo install -m644 packaging/udev/60-lianctl.rules /etc/udev/rules.d/
sudo udevadm control --reload && sudo udevadm trigger
```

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
cargo run -p lianctld                  # drive the hardware (Ctrl-C → on_exit_percent)
```

- **Sensors:** hwmon by chip and label (`k10temp`/`Tctl`), NVIDIA via NVML, AIO coolant.
- **Curves:** `[temp, percent]` points with linear interpolation. An output follows the
  **highest** of its curves.
- **Smoothing:** a per-sensor EMA (`smoothing_s`), plus per-output `hysteresis_c`,
  `ramp_up`/`ramp_down` (%/s) and `min_percent`/`max_percent`.
- **Failsafe:** if a sensor fails 3 reads in a row, every curve using it outputs 100%. On
  exit, all outputs go to `on_exit_percent`.
- **Pump:** percent of the pump's RPM range (Galahad II Vision: 800–3600 RPM).

Run as a user service:

```sh
cargo install --path crates/lianctld
install -Dm644 packaging/systemd/lianctld.service ~/.config/systemd/user/lianctld.service
systemctl --user enable --now lianctld
journalctl --user -u lianctld -f
```

### Talking to the daemon

```sh
lianctl status          # temperatures, percent, RPM, and which curve is in control
lianctl status --json
lianctl reload          # re-read config.toml; invalid configs are rejected, speeds don't jump
```

The daemon listens on `$XDG_RUNTIME_DIR/lianctl.sock` (mode 0600) and speaks one JSON line per
request (`{"cmd":"status"}`, `{"cmd":"reload"}`). While it runs, `probe` and `identify` refuse to
start because the daemon owns the devices. A second `lianctld` also refuses to start.

It logs at startup, on reload, when an output moves 5 points or more, on sensor or write
failures, and every 10 minutes otherwise. Use `RUST_LOG=debug` to log every tick.

## Updating upstream

Bump `rev` in the root `Cargo.toml`, then `cargo update -p lianli-devices` and re-run `probe`.
