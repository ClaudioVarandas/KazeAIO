# Changelog

All notable changes to Kaze. The format follows [Keep a Changelog](https://keepachangelog.com),
and versions follow [Semantic Versioning](https://semver.org).

## [0.1.0] - 2026-12-13

First public release.

### Daemon (`kazed`)
- Fan and pump curves from hwmon, NVIDIA (NVML), AIO coolant and file sensors, with per-sensor
  smoothing, hysteresis, ramps and min / max limits.
- Profiles (silent, balance, performance) and a timed boost; the choice survives restarts.
- Failsafe: every output using a failed sensor goes to 100%.
- Sandboxed system service from boot; recovers after suspend and USB resets.
- Config edits from the app and CLI are validated, applied live and written back without losing
  comments (`config.toml.bak` keeps the previous file).

### Screens
- Image slideshows on the Galahad II Vision pump LCD and the UNI FAN TL LCD fans, per fan or
  shared, with brightness.
- Overlay: a big value with a ring gauge that turns green / orange / red at per-value limits, a
  clock in three sizes, more values in lines, label and number colours, glow, fonts.
- Startup images on the fan LCDs, written only when they change.
- Image library: `kaze images add/list/rm`, reframing from the saved original.

### Lighting
- Hardware effects for the TL fans, the pump-head ring and the AIO's fans.
- `kaze-openrgb.service` applies an OpenRGB profile to RAM and motherboard at boot and resume.

### Desktop app (`kaze-app`)
- Overview, Curves (drag-and-drop editor), Screens (case view, live preview, Images / Overlay /
  Text / Gauge tabs, neon and image-derived colour palette) and Lights.
- English with a European Portuguese translation.

### Other
- CLI `kaze`: `list`, `probe`, `identify`, `status`, `reload`, `profile`, `boost`, `images`,
  `preview`, `history`.
- Plasma 6 tray widget.
- Arch package `kaze-aio`.

[0.1.0]: https://github.com/ClaudioVarandas/KazeAIO/releases/tag/v0.1.0
