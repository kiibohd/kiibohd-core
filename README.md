# kiibohd-core

[![Rust](https://github.com/kiibohd/kiibohd-core/actions/workflows/rust.yml/badge.svg)](https://github.com/kiibohd/kiibohd-core/actions/workflows/rust.yml)

kiibohd-core is a re-implementation of the kiibohd firmware as a collection of rust modules.
It has been re-thought from the ground up as a set of input device crate modules which should make it easy to integrate individual pieces into other projects.

It is even possible to integrate pieces into other languages using the -ffi crates (generally look at [kiibohd-core-ffi](kiibohd-core-ffi)).

**NOTE**: Do not import the -ffi crates if working with rust. They are intended for use with C firmwares.

**NOTE**: Crates in this repo generally use nightly due to requirements of hid-io-protocol

**NOTE**: kll-compiler crate is special and is excluded from the main cargo due to no_std conflicts.


## Testing

Can be used as a quick sanity for all the modules.

```bash
cargo build --all
cargo clippy --all
cargo fmt --all
cargo test --all
cargo doc --all
```

## Reusing components

- KLL keymaps use `kll-core` at runtime and `kll-compiler` at build time. Both
  build on stable Rust. Legacy `kiibohd-usb` and the default HID-IO command
  stack still require nightly through their protocol dependency.
- RMK boards can use `kiibohd-hid-io` with `default-features = false`. The
  `single_report` module handles the USB descriptor and packet framing.
  Board commands, the keymap, and the USB transport stay in the firmware.
- The C FFI crate keeps the published 0.1 hall-effect API for ABI compatibility.
  New Rust users can use the 0.2 hall-effect crate in this workspace.

## C controller comparison

The C controller places scan drivers under `Scan`, KLL execution under
`Macro/PartialMap`, pixel processing under `Macro/PixelMap`, and USB
and HID-IO under `Output`. The Rust workspace has reusable switch and
hall-effect scanning, KLL tables and action dispatch, USB reports, HID-IO, and
an IS31FL3743B driver. [C controller source](https://github.com/kiibohd/controller)

The KLL compiler still lacks complete action lowering and timing support.
KLL mouse and joystick actions, the C pixel animation engine, several trigger
voting rules, and board-specific scan and output drivers also need follow-up.
The lightweight HID-IO API covers only commands that fit in a single report.
The default HID-IO API handles multi-report commands.

Run `cargo +nightly llvm-cov --locked --workspace --lib` for workspace unit
coverage. CI enforces a 76% minimum for workspace unit tests and for the
standalone HID-IO framing API. The separate compiler and C FFI crates run
their own test and build checks.
