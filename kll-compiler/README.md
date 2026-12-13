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

## License

Licensed under either of
 * Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or http://www.apache.org/licenses/LICENSE-2.0)
 * MIT license ([LICENSE-MIT](LICENSE-MIT) or http://opensource.org/licenses/MIT)
at your option.

### Contribution

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in the work by you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any
additional terms or conditions.
