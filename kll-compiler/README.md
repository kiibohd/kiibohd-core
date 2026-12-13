# kll-compiler

[![Rust](https://github.com/kiibohd/kiibohd-core/actions/workflows/rust.yml/badge.svg)](https://github.com/kiibohd/kiibohd-core/actions/workflows/rust.yml)
[![docs.rs](https://docs.rs/kll-compiler/badge.svg)](https://docs.rs/kll-compiler)
[![Crates.io](https://img.shields.io/crates/v/kll-compiler.svg)](https://crates.io/crates/kll-compiler)
[![Crates.io](https://img.shields.io/crates/l/kll-compiler.svg)](https://crates.io/crates/kll-compiler)
[![Crates.io](https://img.shields.io/crates/d/kll-compiler.svg)](https://crates.io/crates/kll-compiler)

Rust implementation of the KLL compiler.
Designed to be integrated into build.rs as a library or as a stand-alone utility.


## Usage

See [kiibohd-firmware](https://github.com/kiibohd/kiibohd-firmware/blob/main/common/build.rs) for the primary use-case.


## Pixel maps

The native Rust emitter includes a `PIXEL_MAP` table for layer zero.
Each entry identifies a pixel, its optional scancode, and the hardware
channel indices and bit widths in declaration order. A declaration such as
`P[9](40:8, 3:12, 22:8) : None;` describes a pixel without a switch. The
table describes the hardware mapping for application code to consume.

## Testing

```bash
cargo test

# To see verbose test output when debugging
RUST_LOG=trace cargo test emitters::kllcore::test::layer_lookup_simple -- --nocapture
```

## Native layout output

```sh
kll-compiler --base board.kll --default default.kll kiibohd-core \
  --partial function.kll --layouts ./layouts \
  --rs-output generated_kll.rs --bin-output layout.bin
```

Either output is sufficient. The C keymap emitter has its own subcommand,
`kiibohd --map-output generatedKeymap.h`. Use `json --json-output layout.json`
to export the same native tables in a versioned JSON object. The legacy
C configurator has its own JSON format. Use `kll --kll-output-dir generated`
to collect configuration and base sources into `base.kll`, default overlays
into `default.kll`, and partial layers into `layer-N.kll` in input order.

KLLB version 1 begins with the four bytes `KLLB` and a little-endian 32-bit
version. The next five little-endian 32-bit offset and byte-length pairs
describe the trigger guides, result guides, 16-bit trigger/result map, layer
lookup, and 32-bit loop-condition table. Offsets are relative to the beginning
of the image and each section starts at a four-byte boundary. Guide records
use the current kll-core layout for little-endian targets.

Set `KLLScanTickUs` in the board's basemap to the time for one complete
matrix scan in microseconds. For a scan rate of 1 kHz, use
`KLLScanTickUs = 1000;`. Use `us`, `ms`, or `s` in a state schedule to
convert a duration to ticks, rounding up. Bare integers are already ticks.
Supply the generated `LOOP_CONDITION_LOOKUP` to `LayerLookup::new`.

Scalar KLL variables can refer to other scalars. For example,
`Threshold = FactoryThreshold;` and `FactoryThreshold = 80;` let a mapping
use `S42(Threshold)` as an 80% analog distance condition. Distance events
are assumed to range from 0 to 100 unless `KLLAnalogFullScale` specifies
a different full-travel value in the board's event units. Variables also
work in state durations such as `S42(H:HoldDelay)`.

## Analog travel and intent

`S42(DepthPress:30)` fires when a calibrated sample crosses 30% on the
downstroke. `S42(DepthRelease:30)` fires on the return across the same
threshold. To choose an action on release based on the peak depth, use
non-overlapping bands:

```
S42(DepthIntentAtLeast:30) + S42(DepthIntentBelow:75) : U"F13";
S42(DepthIntentAtLeast:75) : U"F14";
```

Each named depth state takes a percentage in 1–100 or a variable that
resolves to one. The compiler rounds against `KLLAnalogFullScale`. It emits
the sorted `ANALOG_DISTANCE_KEYS` table so firmware can enable and route
analog events for the relevant scancodes. Depth crossings use consecutive
calibrated samples. Completed-press intent uses the peak reported when the
scanner releases the switch. Implicit HID results are balanced taps.

Use a switch-off qualifier such as `S42 + S43(O) : U"F13";` when a binding
requires another switch to be unpressed. The firmware supplies a current
switch snapshot through the KLL scan callback.

## HID LED and animation triggers

`I2(A)`, `I"CapsLock"(A)`, and `I["CapsLock"](A)` match the same host LED
activation. Omitting the state selects activation. Use `(D)` for deactivation,
or combine `(On)` or `(Off)` with another trigger to qualify it against the
last LED state reported by the host. Maintained LED qualifiers have no duration.

`A[Wave](D)` responds when the animation finishes. `A[Wave](R)` responds after
a completed loop. Without a state, either notification matches. Emit animation
events with the zero-based index in the generated `ANIMATION_NAMES` table (or
`animation_names` in the JSON output). A firmware animation engine supplies
these events. A time on an edge trigger compares with the event's `last_state`
in scan ticks.

Implicit HID key, consumer, and system outputs from these triggers send a
press followed by a release. Explicit result states keep their declared
behavior.

## License

Licensed under either of
 * Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or http://www.apache.org/licenses/LICENSE-2.0)
 * MIT license ([LICENSE-MIT](LICENSE-MIT) or http://opensource.org/licenses/MIT)
at your option.

### Contribution

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in the work by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any
additional terms or conditions.
