# lianctl

Lian Li cooling, RGB and LCD control for Linux.

The device protocol comes from [sgtaziz/lian-li-linux](https://github.com/sgtaziz/lian-li-linux)
(MIT), used as a library and pinned to a release commit. Everything above it, such as the daemon,
fan curves, LCD rendering and UI, is ours.

## Layout

| Path | Purpose |
|---|---|
| `crates/lianctl-core` | Adapter: the only code that touches upstream crates |
| `crates/lianctl` | CLI (`list`, `probe`) |
| `packaging/udev` | Rules for non-root access |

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
RUST_LOG=debug cargo run -p lianctl -- probe
```

Only one program can drive the devices at a time. Stop L-Connect or the lian-li-linux daemon first.

## Updating upstream

Bump `rev` in the root `Cargo.toml`, then `cargo update -p lianli-devices` and re-run `probe`.
