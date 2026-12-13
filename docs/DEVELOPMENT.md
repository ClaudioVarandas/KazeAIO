# Development

How the code is organised and how to work on it. User documentation is in the
[README](../README.md).

## Layout

| Path | What it is |
|---|---|
| `crates/kaze-core` | Shared library: config, curves, sensors, IPC types, screen rendering (`render.rs`), the overlay model (`hud.rs`), image library. The **only** crate that imports the upstream `lianli-*` crates. |
| `crates/kazed` | The daemon: control loop, screens, lighting, socket server. |
| `crates/kaze` | The CLI. |
| `crates/kaze-app` | The Slint desktop app (`ui/app.slint`, one Rust module per page). |
| `plasmoid/org.kaze.tray` | Plasma 6 tray widget (QML), talks to the CLI. |
| `packaging/` | Arch package, systemd units, udev rules, sysusers, OpenRGB service, install scripts. |

## Build and test

```sh
cargo build --workspace
cargo test --workspace
cargo clippy --workspace --all-targets    # kept free of warnings
```

Build dependencies: see the README's "Other distributions" section. Rust ≥ 1.98
(`rust-toolchain.toml` pins 1.98).

### Package builds

```sh
cd packaging/arch
makepkg -f -p PKGBUILD.local    # the committed HEAD of this checkout, versioned 0.1.0.rN.gHASH
makepkg -f                      # the release tagged v$pkgver on GitHub
sudo pacman -U kaze-aio-*.pkg.tar.zst
```

`PKGBUILD.local` builds from `HEAD`, so commit first. Upgrades restart `kazed` from the package's
`post_upgrade`, and the AIO takes about 15 s to initialise.

## Seeing changes without hardware

- **Screen overlays**: `cargo run --release -p kaze-core --example hudshot -- <image> <outdir>`
  renders the samples defined in `crates/kaze-core/examples/hudshot.rs` to PNG files.
- **Image colours** for the app's palette:
  `cargo run --release -p kaze-core --example vivid -- <image>...`.
- **The daemon without devices**: `kazed --offline --socket /tmp/t.sock` computes everything and
  opens nothing; point the CLI or app at it with `KAZE_SOCKET=/tmp/t.sock`.
- **The app on a given page**: `kaze-app overlay` (also `curves`, `screens`, `text`, `gauge`,
  `lights`). Write `pt` or `en` to `~/.config/kaze/app-lang` to pick the language.

## How the pieces fit

- **Upstream**: `sgtaziz/lian-li-linux` is a pinned git dependency. Bump `rev` in the root
  `Cargo.toml` deliberately, then `cargo update -p lianli-devices` and re-run `kaze probe`. Known
  upstream issue: the TL controller's curve mode stays at 100%
  ([#184](https://github.com/sgtaziz/lian-li-linux/issues/184)), so kazed sets speeds itself.
- **Sandbox**: the system service runs as user `kaze` with `ProtectHome=yes`. Fonts must come
  from `/usr/share/fonts` (resolved with `fc-match`) and images from `/var/lib/kaze/images`.
- **Screens**:
  - The AIO LCD gets frames through upstream's video path (`send_jpeg`), which does not write
    flash, so redrawing often is safe.
  - On firmware V1.01.06 the TL LCD fans only show streamed frames (0x46), so kazed streams
    them about once per second.
  - A fan's startup image is written to flash only when its hash changes.
  - `hud::Overlay` derives `PartialEq`, and a screen is redrawn only when its overlay changes.
- **App ↔ daemon**: one JSON line per request over a Unix socket (`kaze_core::ipc`). Edits are
  sent as `SetScreen`, `SetCurve` or `SetRgb`. kazed validates them, rewrites only those lines of
  `config.toml` (comments stay), keeps `config.toml.bak` and applies them live.
- **Preview**: the app draws screen previews with the daemon's own renderer
  (`render::draw_overlay`) on a worker thread. The same thread extracts the image's vivid colours.

## Conventions

- **Translations**: the app's strings are English. Every `@tr("…")` in `app.slint` and every
  `tr(…)` / `trf(…)` in `kaze-app/src` needs an entry in
  `crates/kaze-app/ui/translations/pt_PT/LC_MESSAGES/kaze-app.po`. Use European Portuguese.
- **Slint**: a `Path` needs `fit: fill`. Widths computed from `parent.width` inside a layout cause
  binding loops, so use stretch instead. Element ids must be unique in a component.
- **Rust**: raw strings that contain `"#` need `r##"…"##`.
- **Hardware safety**: do not write SMBus/I2C directly (RAM and motherboard go through OpenRGB),
  and do not write device flash without an explicit config change by the user.

## Releasing

1. Update `version` in the root `Cargo.toml`, `pkgver` in `packaging/arch/PKGBUILD` and
   `CHANGELOG.md`.
2. Commit, tag `vX.Y.Z`, push the tag.
3. `cd packaging/arch && makepkg -f`, then attach the package and its `sha256sum` to a GitHub
   release with the changelog entry.

## Ideas

- Themes for the screens: named sets of font, label / number / glow colours, level colours and
  ring mode, applied in one go.
- A big centre clock layout.
- Better behaviour in small app windows.
