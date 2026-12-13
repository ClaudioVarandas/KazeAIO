# Third-party software

Kaze is MIT-licensed (see [LICENSE](LICENSE)). Its binaries include the software below.

## lian-li-linux

The device protocol crates `lianli-devices`, `lianli-transport` and `lianli-shared` come from
[sgtaziz/lian-li-linux](https://github.com/sgtaziz/lian-li-linux), pinned to commit
`ea66cd21ab4dd95dfec556a562b9a9d4dc1a1109` (v1.3.3), under this licence:

```
MIT License

Copyright (c) 2026 sgtaziz

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Slint

The desktop app `kaze-app` is built with [Slint](https://slint.dev), which is offered under
GPL-3.0-only, the Slint Royalty-free Desktop, Mobile, and Web Applications License 2.0, or the
Slint Software License 3.0. Kaze uses it under the **Royalty-free License 2.0**
(<https://slint.dev/terms-and-conditions#royalty-free>). As that licence asks, the app shows
"Made with Slint" and the README carries the Slint badge.

## Rust crates

Every other crate compiled into the binaries, grouped by the licence it declares in its
`Cargo.toml`. Where a crate offers a choice ("A OR B"), Kaze uses it under the MIT licence if
MIT is among the options. Each crate's full licence text and copyright notice are in its source,
available from crates.io or with `cargo vendor`.

### MIT OR Apache-2.0

`accesskit v0.25.2`, `accesskit_atspi_common v0.21.2`, `accesskit_consumer v0.39.3`, `accesskit_unix v0.24.2`, `ahash v0.8.16`, `aligned v0.4.3`, `allocator-api2 v0.2.22`, `annotate-snippets v0.12.18`, `anstream v1.0.1`, `anstyle v1.0.15`, `anstyle-parse v1.0.1`, `anstyle-query v1.1.6`, `anyhow v1.0.105`, `arboard v3.7.0`, `arc-swap v1.9.5`, `arrayvec v0.7.9`, `as-raw-xcb-connection v1.0.1`, `as-slice v0.2.1`, `async-broadcast v0.7.2`, `async-recursion v1.2.0`, `async-trait v0.1.92`, `base64 v0.22.1`, `base64 v0.23.1`, `bit_field v0.10.4`, `bitflags v2.13.2`, `bitstream-io v4.10.0`, `block-buffer v0.10.4`, `block-padding v0.3.3`, `by_address v1.2.1`, `cbc v0.1.2`, `cfg-if v1.0.5`, `chrono v0.4.45`, `cipher v0.4.4`, `clap v4.6.10`, `clap_builder v4.6.10`, `clap_derive v4.6.9`, `clap_lex v1.1.2`, `colorchoice v1.0.6`, `const-field-offset v0.2.1`, `const-field-offset-macro v0.2.1`, `countme v3.0.1`, `cpufeatures v0.2.17`, `crc32fast v1.5.6`, `critical-section v1.2.0`, `crossbeam-deque v0.8.8`, `crossbeam-epoch v0.9.21`, `crossbeam-queue v0.3.14`, `crossbeam-utils v0.8.23`, `crypto-common v0.1.7`, `data-url v0.3.2`, `deranged v0.5.9`, `des v0.8.1`, `digest v0.10.7`, `displaydoc v0.2.7`, `downcast-rs v1.2.1`, `either v1.19.0`, `enumflags2 v0.7.12`, `enumflags2_derive v0.7.12`, `errno v0.3.15`, `euclid v0.22.14`, `fdeflate v0.3.7`, `femtovg v0.28.0`, `field-offset v0.3.6`, `flate2 v1.1.11`, `font-types v0.12.7`, `form_urlencoded v1.2.3`, `futures v0.3.34`, `futures-channel v0.3.34`, `futures-core v0.3.34`, `futures-executor v0.3.34`, `futures-io v0.3.34`, `futures-macro v0.3.34`, `futures-sink v0.3.34`, `futures-task v0.3.34`, `futures-util v0.3.34`, `gcd v2.3.0`, `getrandom v0.2.17`, `getrandom v0.3.4`, `getrandom v0.4.3`, `gif v0.14.2`, `half v2.7.1`, `hashbrown v0.14.5`, `hashbrown v0.16.1`, `hashbrown v0.17.2`, `heck v0.5.0`, `hex v0.4.3`, `htmlparser v0.2.1`, `http v1.6.0`, `httparse v1.10.1`, `iana-time-zone v0.1.65`, `ident_case v1.0.1`, `idna v1.1.0`, `image v0.25.10`, `image-webp v0.2.5`, `inout v0.1.4`, `ipnet v2.12.3`, `is_terminal_polyfill v1.70.2`, `itertools v0.14.0`, `itertools v0.15.0`, `itoa v1.0.19`, `lazy_static v1.5.1`, `libc v0.2.191`, `lock_api v0.4.14`, `log v0.4.35`, `lyon_algorithms v1.0.22`, `lyon_extra v1.1.0`, `lyon_geom v1.0.20`, `lyon_path v1.0.19`, `matrixmultiply v0.3.11`, `memmap2 v0.9.12`, `multiversion v0.8.1`, `multiversion-macros v0.8.1`, `num v0.4.3`, `num-bigint v0.4.8`, `num-complex v0.4.6`, `num-conv v0.2.2`, `num-derive v0.4.2`, `num-integer v0.1.47`, `num-iter v0.1.46`, `num-rational v0.4.2`, `num-traits v0.2.19`, `num_threads v0.1.8`, `nvml-wrapper v0.13.0`, `nvml-wrapper-sys v0.10.0`, `once_cell v1.21.4`, `ordered-stream v0.2.0`, `parking_lot v0.12.5`, `parking_lot_core v0.9.12`, `paste v1.0.15`, `pastey v0.1.1`, `pastey v0.2.3`, `percent-encoding v2.3.2`, `pin-utils v0.1.1`, `piper v0.2.5`, `png v0.18.1`, `polycool v0.4.0`, `powerfmt v0.2.1`, `ppv-lite86 v0.2.21`, `proc-macro-crate v3.5.0`, `proc-macro2 v1.0.107`, `profiling v1.0.18`, `profiling-procmacros v1.0.18`, `qoi v0.4.1`, `quick-error v2.0.1`, `quote v1.0.47`, `rand v0.9.5`, `rand_chacha v0.9.0`, `rand_core v0.9.5`, `rand_distr v0.5.1`, `rawpointer v0.2.1`, `rayon v1.12.0`, `rayon-core v1.13.0`, `read-fonts v0.41.0`, `regex-automata v0.4.19`, `regex-syntax v0.8.12`, `reqwest v0.12.28`, `rowan v0.17.0`, `roxmltree v0.21.2`, `rustls-pki-types v1.16.0`, `rustversion v1.0.23`, `scoped-tls v1.0.1`, `scoped-tls-hkt v0.1.5`, `scopeguard v1.2.0`, `serde v1.0.229`, `serde_core v1.0.229`, `serde_derive v1.0.229`, `serde_json v1.0.155`, `serde_repr v0.1.21`, `serde_spanned v1.1.3`, `serde_urlencoded v0.7.1`, `sha2 v0.10.9`, `signal-hook-registry v1.4.9`, `siphasher v1.0.4`, `skrifa v0.44.0`, `smallvec v1.16.6`, `smol_str v0.2.2`, `smol_str v0.3.7`, `snafu v0.8.9`, `snafu-derive v0.8.9`, `socket2 v0.6.5`, `softbuffer v0.4.8`, `stable_deref_trait v1.2.1`, `static_assertions v1.1.0`, `syn v2.0.119`, `syn v3.0.10`, `sys-locale v0.3.2`, `target-features v0.1.6`, `task-local v0.1.1`, `tempfile v3.27.0`, `text-size v1.1.1`, `thiserror v1.0.69`, `thiserror v2.0.21`, `thiserror-impl v1.0.69`, `thiserror-impl v2.0.21`, `thread_local v1.1.10`, `time v0.3.55`, `time-core v0.1.9`, `tokio-rustls v0.26.6`, `toml v1.2.3+spec-1.1.0`, `toml_datetime v1.1.3+spec-1.1.0`, `toml_edit v0.25.21+spec-1.1.0`, `toml_parser v1.1.7+spec-1.1.0`, `toml_writer v1.2.0+spec-1.1.0`, `ttf-parser v0.25.1`, `typed-index-collections v3.5.0`, `typenum v1.20.1`, `unicase v2.10.0`, `unicode-bidi v0.3.18`, `unicode-script v0.5.9`, `unicode-segmentation v1.13.3`, `unicode-vo v0.1.0`, `unicode-width v0.2.3`, `unicode-xid v0.2.6`, `url v2.5.9`, `vtable v0.5.1`, `vtable-macro v0.5.1`, `webbrowser v1.2.8`, `weezl v0.1.12`, `wrapcenum-derive v0.4.1`, `x11rb v0.13.2`, `x11rb-protocol v0.13.2`

### MIT

`aligned-vec v0.6.4`, `arg_enum_proc_macro v0.3.4`, `av-scenechange v0.14.1`, `bytes v1.12.2`, `calloop v0.13.0`, `calloop v0.14.5`, `calloop-wayland-source v0.3.0`, `calloop-wayland-source v0.4.1`, `clru v0.6.3`, `color_quant v1.1.0`, `convert_case v0.10.0`, `darling v0.20.11`, `darling_core v0.20.11`, `darling_macro v0.20.11`, `derive_more v2.1.1`, `derive_more-impl v2.1.1`, `dlib v0.5.3`, `endi v1.1.1`, `equator v0.4.2`, `equator-macro v0.4.2`, `fax v0.2.7`, `float-cmp v0.9.0`, `fontdb v0.24.0`, `generic-array v0.14.7`, `glutin-winit v0.5.0`, `harfrust v0.12.0`, `hidapi v2.6.7`, `http-body v1.1.0`, `http-body-util v0.1.5`, `hyper v1.13.0`, `hyper-util v0.1.21`, `imageproc v0.26.2`, `imagesize v0.15.0`, `libm v0.2.16`, `libusb1-sys v0.7.0`, `loop9 v0.1.5`, `matchers v0.2.0`, `maybe-rayon v0.1.1`, `memoffset v0.9.1`, `mio v1.2.5`, `natord v1.0.9`, `new_debug_unreachable v1.0.6`, `nom v8.0.0`, `noop_proc_macro v0.3.0`, `nu-ansi-term v0.50.3`, `parley_emoji v0.12.0`, `phf v0.14.0`, `phf_generator v0.14.0`, `phf_macros v0.14.0`, `phf_shared v0.14.0`, `pico-args v0.5.0`, `pin-weak v1.1.0`, `pulldown-cmark v0.13.6`, `quick-xml v0.41.0`, `rgb v0.8.53`, `rspolib v0.1.2`, `rusb v0.9.4`, `sctk-adwaita v0.10.1`, `sharded-slab v0.1.7`, `simd-adler32 v0.3.10`, `simd_helpers v0.1.1`, `slab v0.4.12`, `smithay-client-toolkit v0.19.2`, `smithay-client-toolkit v0.20.0`, `smithay-clipboard v0.7.3`, `strict-num v0.1.1`, `strsim v0.11.1`, `strum v0.28.0`, `strum_macros v0.28.0`, `synstructure v0.14.0`, `taffy v0.15.1`, `tiff v0.11.3`, `tokio v1.54.1`, `tower v0.5.3`, `tower-http v0.6.11`, `tower-layer v0.3.3`, `tower-service v0.3.3`, `tracing v0.1.44`, `tracing-attributes v0.1.31`, `tracing-core v0.1.36`, `tracing-log v0.2.0`, `tracing-subscriber v0.3.23`, `try-lock v0.2.5`, `want v0.3.2`, `wayland-backend v0.3.17`, `wayland-client v0.31.15`, `wayland-csd-frame v0.3.0`, `wayland-cursor v0.31.14`, `wayland-protocols v0.32.13`, `wayland-protocols-experimental v20250721.0.1`, `wayland-protocols-misc v0.3.12`, `wayland-protocols-plasma v0.3.12`, `wayland-protocols-wlr v0.3.12`, `wayland-scanner v0.31.11`, `wayland-sys v0.31.11`, `winnow v1.0.5`, `x11-dl v2.21.0`, `xcursor v0.3.12`, `xkbcommon-dl v0.4.2`, `xmlwriter v0.1.0`, `y4m v0.8.0`, `yeslogic-fontconfig-sys v6.0.2`, `zbus v5.19.0`, `zbus-lockstep v0.5.2`, `zbus-lockstep-macros v0.5.2`, `zbus_macros v5.19.0`, `zbus_names v4.3.5`, `zbus_xml v5.2.1`, `zcheapstr v1.4.0`, `zmij v1.0.23`, `zvariant v5.15.1`, `zvariant_derive v5.15.1`, `zvariant_utils v4.2.0`

### Apache-2.0 OR MIT

`async-channel v2.5.0`, `async-executor v1.14.1`, `async-io v2.6.0`, `async-lock v3.5.0`, `async-process v2.6.0`, `async-signal v0.2.15`, `async-task v4.8.0`, `atomic-waker v1.1.2`, `atspi v0.29.0`, `atspi-common v0.13.0`, `atspi-proxies v0.13.0`, `blocking v1.7.0`, `concurrent-queue v2.5.0`, `ctor v0.10.1`, `equivalent v1.0.3`, `event-listener v5.4.2`, `event-listener-strategy v0.5.4`, `fastrand v2.5.0`, `fnv v1.0.7`, `fontique v0.12.0`, `futures-lite v2.7.0`, `idna_adapter v1.2.2`, `indexmap v2.14.2`, `kurbo v0.13.1`, `linebender_resource_handle v0.1.1`, `no_std_io2 v0.9.4`, `parking v2.2.1`, `parlance v0.1.2`, `parley v0.12.0`, `parley_data v0.12.0`, `parley_engine v0.12.0`, `pin-project v1.2.0`, `pin-project-internal v1.2.0`, `pin-project-lite v0.2.19`, `polling v3.12.0`, `portable-atomic v1.15.0`, `resvg v0.49.0`, `rustc-hash v1.1.0`, `simplecss v0.2.2`, `spin_on v0.1.1`, `svgtypes v0.16.2`, `swash v0.2.10`, `usvg v0.49.0`, `utf8_iter v1.1.0`, `utf8parse v0.2.2`, `utf_types v1.0.0`, `uuid v1.29.3`, `yazi v0.2.2`, `zeno v0.3.3`, `zeroize v1.9.2`

### Unicode-3.0

`fixed_decimal v0.7.3`, `icu_collections v2.4.0`, `icu_decimal v2.4.0`, `icu_decimal_data v2.4.0`, `icu_locale_core v2.4.0`, `icu_locale_fallback v2.4.0`, `icu_locale_fallback_data v2.4.0`, `icu_normalizer v2.4.0`, `icu_normalizer_data v2.4.0`, `icu_properties v2.4.0`, `icu_properties_data v2.4.0`, `icu_provider v2.4.0`, `icu_segmenter v2.4.0`, `icu_segmenter_data v2.4.0`, `litemap v0.8.3`, `potential_utf v0.1.6`, `tinystr v0.8.5`, `writeable v0.6.4`, `yoke v0.8.4`, `yoke-derive v0.8.4`, `zerofrom v0.1.8`, `zerofrom-derive v0.1.8`, `zerotrie v0.2.5`, `zerovec v0.11.9`, `zerovec-derive v0.11.7`

### Apache-2.0

`ab_glyph v0.2.32`, `ab_glyph_rasterizer v0.1.10`, `accesskit_winit v0.34.3`, `approx v0.5.1`, `gethostname v1.1.0`, `glutin v0.32.3`, `glutin_egl_sys v0.7.1`, `glutin_glx_sys v0.6.1`, `nalgebra v0.34.2`, `owned_ttf_parser v0.25.1`, `simba v0.9.1`, `sync_wrapper v1.0.3`, `unicode-linebreak v0.1.5`, `winit v0.30.13`

### GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0

`i-slint-backend-selector v1.19.1`, `i-slint-backend-winit v1.19.1`, `i-slint-common v1.19.1`, `i-slint-compiler v1.19.1`, `i-slint-core v1.19.1`, `i-slint-core-macros v1.19.1`, `i-slint-renderer-femtovg v1.19.1`, `i-slint-renderer-software v1.19.1`, `slint v1.19.1`, `slint-macros v1.19.1`

### BSD-3-Clause

`avif-serialize v0.8.9`, `exr v1.74.3`, `lebe v0.5.3`, `ravif v0.13.0`, `subtle v2.6.1`, `tiny-skia v0.11.4`, `tiny-skia v0.12.0`, `tiny-skia-path v0.11.4`, `tiny-skia-path v0.12.0`

### MIT OR Apache-2.0 OR Zlib

`cursor-icon v1.2.0`, `glow v0.18.0`, `raw-window-handle v0.6.2`, `tiny-xlib v0.2.5`, `xkeysym v0.2.1`, `zune-core v0.5.4`, `zune-inflate v0.2.54`, `zune-jpeg v0.5.15`

### Zlib OR Apache-2.0 OR MIT

`bytemuck v1.25.2`, `bytemuck_derive v1.12.1`, `safe_arch v0.7.4`, `tinyvec v1.13.3`, `wide v0.7.33`

### Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT

`linux-raw-sys v0.12.1`, `linux-raw-sys v0.4.15`, `rustix v0.38.44`, `rustix v1.1.6`

### BSD-2-Clause

`arrayref v0.3.9`, `av1-grain v0.2.5`, `rav1e v0.8.1`, `v_frame v0.3.9`

### Unlicense OR MIT

`byteorder-lite v0.1.0`, `memchr v2.8.4`, `turbojpeg v1.5.1`, `turbojpeg-sys v1.2.0`

### ISC

`libloading v0.8.9`, `rustls-webpki v0.103.17`, `untrusted v0.9.0`

### Apache-2.0 OR ISC OR MIT

`hyper-rustls v0.27.10`, `rustls v0.23.48`

### BSD-2-Clause OR Apache-2.0 OR MIT

`zerocopy v0.8.66`, `zerocopy-derive v0.8.66`

### BSD-3-Clause OR Apache-2.0

`moxcms v0.8.1`, `pxfm v0.1.30`

### BSD-3-Clause OR MIT OR Apache-2.0

`num_enum v0.7.6`, `num_enum_derive v0.7.6`

### MIT OR Zlib OR Apache-2.0

`miniz_oxide v0.8.9`, `miniz_oxide v0.9.1`

### Zlib

`foldhash v0.2.0`, `slotmap v1.1.1`

### (MIT OR Apache-2.0) AND Unicode-3.0

`unicode-ident v1.0.27`

### 0BSD OR MIT OR Apache-2.0

`adler2 v2.0.1`

### Apache-2.0 AND ISC

`ring v0.17.14`

### Apache-2.0 AND MIT

`dpi v0.1.2`

### Apache-2.0 OR BSL-1.0

`ryu v1.0.23`

### CC0-1.0 OR Apache-2.0

`imgref v1.12.3`

### CDLA-Permissive-2.0

`webpki-roots v1.0.12`

### Unlicense

`ksni v0.3.8`
