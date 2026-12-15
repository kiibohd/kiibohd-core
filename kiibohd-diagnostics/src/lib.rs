// Copyright 2026 Input Club / Kiibohd Contributors
//
// Licensed under the Apache License, Version 2.0, <LICENSE-APACHE or
// http://apache.org/licenses/LICENSE-2.0> or the MIT license <LICENSE-MIT or
// http://opensource.org/licenses/MIT>, at your option. This file may not be
// copied, modified, or distributed except according to those terms.

//! Reusable `no_std` factory diagnostics and board self-test helpers.
//!
//! Validates:
//! - Analog / Hall-effect resting ADC level ranges across any switch matrix
//! - Multi-chip ISSI LED driver (`IS31FL3743B`, `IS31FL3733`, etc.) open/short
//!   register bitmasks mapped back to logical keys or indicator LEDs
//! - Aggregate board pass/fail summary checks for manufacturing stations

#![no_std]

/// Default lower resting 10-bit ADC bound for a healthy Hall-effect sensor.
pub const HALL_FACTORY_MIN_RAW: u16 = 120;
/// Default upper resting 10-bit ADC bound for a healthy Hall-effect sensor.
pub const HALL_FACTORY_MAX_RAW: u16 = 920;

/// Board-agnostic mapping for one multi-channel (e.g. RGB) LED on an ISSI chip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct LedChannelDescriptor {
    pub scancode: u16,
    pub chip: u8,
    pub offset: u16,
    pub width: u16,
}

/// Board-agnostic mapping for a dedicated status / indicator LED.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct IndicatorDescriptor {
    pub id: u8,
    pub chip: u8,
    pub offset: u16,
    pub width: u16,
}

/// Decoded target of an LED open/short hardware fault bit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum LedFaultTarget {
    Key(u16),
    Indicator(u8),
    UnmappedChannel { chip: u8, channel: u16 },
}

/// Aggregate factory-station pass/fail summary for a tested keyboard PCB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct FactoryDiagnosticSummary {
    pub expected_switches: u16,
    pub layout_valid: bool,
    pub hall_checked: u16,
    pub hall_failed: u16,
    pub led_open_faults: u16,
    pub led_short_faults: u16,
}

impl FactoryDiagnosticSummary {
    pub const fn passed(&self) -> bool {
        self.layout_valid
            && self.hall_checked == self.expected_switches
            && self.hall_failed == 0
            && self.led_open_faults == 0
            && self.led_short_faults == 0
    }
}

/// Evaluate resting 10-bit ADC samples (`(scancode, raw_10bit)`) against
/// `[min_raw, max_raw]`, recording failing scancodes into `failed_out` and
/// returning `(checked_count, failed_count)`.
pub fn evaluate_hall_levels_with_bounds(
    samples: &[(u16, u16)],
    min_raw: u16,
    max_raw: u16,
    failed_out: &mut [u16],
) -> (u16, u16) {
    let mut checked = 0u16;
    let mut failed = 0u16;
    for &(scancode, raw) in samples {
        if scancode == 0 {
            continue;
        }
        checked = checked.saturating_add(1);
        if !(min_raw..=max_raw).contains(&raw) {
            if (failed as usize) < failed_out.len() {
                failed_out[failed as usize] = scancode;
            }
            failed = failed.saturating_add(1);
        }
    }
    (checked, failed)
}

/// Evaluate resting 10-bit ADC samples against the default Hall factory window
/// (`HALL_FACTORY_MIN_RAW..=HALL_FACTORY_MAX_RAW`).
pub fn evaluate_hall_factory_levels(samples: &[(u16, u16)], failed_out: &mut [u16]) -> (u16, u16) {
    evaluate_hall_levels_with_bounds(
        samples,
        HALL_FACTORY_MIN_RAW,
        HALL_FACTORY_MAX_RAW,
        failed_out,
    )
}

/// Map an ISSI `(chip, channel)` fault bit back to a logical key or indicator LED.
pub fn identify_led_channel(
    keys: &[LedChannelDescriptor],
    indicators: &[IndicatorDescriptor],
    chip: u8,
    channel: u16,
) -> LedFaultTarget {
    for ind in indicators {
        if ind.chip == chip && (ind.offset..ind.offset + ind.width).contains(&channel) {
            return LedFaultTarget::Indicator(ind.id);
        }
    }
    for led in keys {
        if led.chip == chip && (led.offset..led.offset + led.width).contains(&channel) {
            return LedFaultTarget::Key(led.scancode);
        }
    }
    LedFaultTarget::UnmappedChannel { chip, channel }
}

/// Decode per-chip ISSI open or short bitmaps into failing LED targets,
/// ignoring unpopulated PCB channels.
pub fn decode_issi_fault_bitmaps<const BYTES: usize>(
    keys: &[LedChannelDescriptor],
    indicators: &[IndicatorDescriptor],
    channels_per_chip: u16,
    raw_chips: &[[u8; BYTES]],
    faults_out: &mut [LedFaultTarget],
) -> u16 {
    let max_channels = channels_per_chip.min((BYTES * 8) as u16);
    let mut count = 0u16;
    for (chip_idx, bitmap) in raw_chips.iter().enumerate() {
        for channel in 0..max_channels {
            let byte = bitmap[(channel / 8) as usize];
            if (byte & (1 << (channel % 8))) != 0 {
                let target = identify_led_channel(keys, indicators, chip_idx as u8, channel);
                if matches!(target, LedFaultTarget::UnmappedChannel { .. }) {
                    continue;
                }
                if (count as usize) < faults_out.len() {
                    faults_out[count as usize] = target;
                }
                count = count.saturating_add(1);
            }
        }
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_board_passes_and_injected_hall_and_led_faults_are_pinpointed() {
        let mut samples = [(0u16, 0u16); 95];
        samples[0] = (0, 0); // unpopulated slot ignored
        for (i, slot) in samples.iter_mut().enumerate().skip(1) {
            *slot = (i as u16, 512);
        }
        let mut failed_keys = [0u16; 8];
        let (checked, failed) = evaluate_hall_factory_levels(&samples, &mut failed_keys);
        assert_eq!((checked, failed), (94, 0));

        let keys = [
            LedChannelDescriptor {
                scancode: 1,
                chip: 0,
                offset: 15,
                width: 3,
            },
            LedChannelDescriptor {
                scancode: 2,
                chip: 1,
                offset: 69,
                width: 3,
            },
        ];
        let indicators = [
            IndicatorDescriptor {
                id: 2,
                chip: 0,
                offset: 33,
                width: 3,
            },
            IndicatorDescriptor {
                id: 3,
                chip: 0,
                offset: 51,
                width: 3,
            },
        ];

        let clean = [[0u8; 32]; 2];
        let mut faults = [LedFaultTarget::Indicator(0); 8];
        let open_n = decode_issi_fault_bitmaps(&keys, &indicators, 198, &clean, &mut faults);
        assert_eq!(open_n, 0);

        let summary = FactoryDiagnosticSummary {
            expected_switches: 94,
            layout_valid: true,
            hall_checked: checked,
            hall_failed: failed,
            led_open_faults: open_n,
            led_short_faults: 0,
        };
        assert!(summary.passed());

        // Inject Hall faults
        samples[13].1 = 5;
        samples[42].1 = 1020;
        let (_, bad_n) = evaluate_hall_factory_levels(&samples, &mut failed_keys);
        assert_eq!(bad_n, 2);
        assert_eq!(&failed_keys[..2], &[13, 42]);

        // Inject LED faults: S1 (ch 16), Indicator 2 (ch 33), and an unmapped channel (ch 0)
        let mut faulty = [[0u8; 32]; 2];
        faulty[0][0] |= 1; // unmapped -> ignored
        faulty[0][16 / 8] |= 1 << (16 % 8);
        faulty[0][33 / 8] |= 1 << (33 % 8);
        let n = decode_issi_fault_bitmaps(&keys, &indicators, 198, &faulty, &mut faults);
        assert_eq!(n, 2);
        assert_eq!(faults[0], LedFaultTarget::Key(1));
        assert_eq!(faults[1], LedFaultTarget::Indicator(2));
        assert_eq!(
            identify_led_channel(&keys, &indicators, 0, 0),
            LedFaultTarget::UnmappedChannel {
                chip: 0,
                channel: 0
            }
        );
    }
}
