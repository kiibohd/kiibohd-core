// Copyright 2026 Input Club / Kiibohd Contributors
//
// Licensed under the Apache License, Version 2.0, <LICENSE-APACHE or
// http://apache.org/licenses/LICENSE-2.0> or the MIT license <LICENSE-MIT or
// http://opensource.org/licenses/MIT>, at your option. This file may not be
// copied, modified, or distributed except according to those terms.

//! Opt-in local adaptive actuation estimator (WP 5).
//!
//! Ships **disabled by default**. Collects bounded per-key completed-stroke
//! peak-travel statistics without storing raw text or requiring any cloud
//! service. Supports propose-only and opt-in auto-apply with strict threshold
//! bounds, hysteresis floor, and per-update rate limits.

use crate::pipeline::{ActuationThresholds, KLL_ANALOG_FULL_SCALE};

/// Adaptive typing operating mode (factory default is `Off`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum AdaptiveMode {
    /// Disabled (factory default). Statistics are not applied.
    #[default]
    Off,
    /// Collect stats and compute proposed thresholds for user review only.
    ProposeOnly,
    /// Opt-in automatic bounded updates when confidence and stability gates pass.
    AutoApply,
}

/// Configuration bounds for the local adaptive estimator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct AdaptivePolicy {
    pub mode: AdaptiveMode,
    /// Minimum valid completed strokes before proposing/applying any update.
    pub min_observations: u16,
    /// Minimum allowed press threshold (calibrated travel units `0..=4000`).
    pub min_press: u16,
    /// Maximum allowed press threshold (calibrated travel units `0..=4000`).
    pub max_press: u16,
    /// Minimum hysteresis gap preserved between press and release thresholds.
    pub min_hysteresis: u16,
    /// Maximum change in threshold per adjustment step (rate limit).
    pub max_step_delta: u16,
    /// Maximum allowed peak-travel spread (MAD / stddev proxy) for high confidence.
    pub max_spread: u16,
    /// Target actuation as a percentage of typical peak stroke (`30..=75`, default `55`).
    pub target_peak_percent: u8,
}

impl Default for AdaptivePolicy {
    fn default() -> Self {
        Self {
            mode: AdaptiveMode::Off,
            min_observations: 40,
            min_press: 400,  // 10%
            max_press: 3000, // 75%
            min_hysteresis: 120,
            max_step_delta: 80,
            max_spread: 600,
            target_peak_percent: 55,
        }
    }
}

/// Reason a completed stroke was excluded from adaptive statistics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum StrokeExclusion {
    ModeOff,
    GamingOrAnalogProfile,
    SensorUnhealthy,
    HeldOrAmbiguous,
    OutOfBoundsPeak,
}

/// Bounded per-key aggregate typing statistics (serializable/exportable, zero raw text).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct KeyStrokeStats {
    /// Total valid completed strokes observed (saturates at `u16::MAX`).
    pub observations: u16,
    /// Exponentially weighted mean peak travel (`0..=4000`).
    pub mean_peak: u16,
    /// Exponentially weighted mean absolute deviation (`0..=4000`).
    pub mean_abs_dev: u16,
    /// Minimum observed valid peak.
    pub min_peak: u16,
    /// Maximum observed valid peak.
    pub max_peak: u16,
}

impl KeyStrokeStats {
    pub const fn new() -> Self {
        Self {
            observations: 0,
            mean_peak: 0,
            mean_abs_dev: 0,
            min_peak: 0,
            max_peak: 0,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }
}

/// Result of evaluating the adaptive estimator for a single key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct AdaptiveRecommendation {
    pub proposed: ActuationThresholds,
    pub confident: bool,
    pub apply_automatically: bool,
}

/// Per-key local adaptive estimator.
#[derive(Clone, Copy, Debug, Default)]
pub struct AdaptiveKeyEstimator {
    stats: KeyStrokeStats,
}

impl AdaptiveKeyEstimator {
    pub const fn new() -> Self {
        Self {
            stats: KeyStrokeStats::new(),
        }
    }

    pub const fn stats(&self) -> KeyStrokeStats {
        self.stats
    }

    pub fn load_stats(&mut self, stats: KeyStrokeStats) {
        self.stats = stats;
    }

    pub fn reset(&mut self) {
        self.stats.reset();
    }

    /// Record a completed physical stroke if eligible under the policy.
    pub fn record_stroke(
        &mut self,
        policy: &AdaptivePolicy,
        peak_travel: u16,
        hold_duration_ms: u32,
        sensor_healthy: bool,
        gaming_or_calibration: bool,
    ) -> Result<(), StrokeExclusion> {
        if policy.mode == AdaptiveMode::Off {
            return Err(StrokeExclusion::ModeOff);
        }
        if gaming_or_calibration {
            return Err(StrokeExclusion::GamingOrAnalogProfile);
        }
        if !sensor_healthy {
            return Err(StrokeExclusion::SensorUnhealthy);
        }
        // Exclude long holds (> 450 ms) or ambiguous zero-duration glitches (< 5 ms).
        if !(5..=450).contains(&hold_duration_ms) {
            return Err(StrokeExclusion::HeldOrAmbiguous);
        }
        if peak_travel < policy.min_press || peak_travel > KLL_ANALOG_FULL_SCALE {
            return Err(StrokeExclusion::OutOfBoundsPeak);
        }

        if self.stats.observations == 0 {
            self.stats.mean_peak = peak_travel;
            self.stats.mean_abs_dev = 0;
            self.stats.min_peak = peak_travel;
            self.stats.max_peak = peak_travel;
        } else {
            let abs_err = peak_travel.abs_diff(self.stats.mean_peak);
            // Fixed-point EWMA with alpha = 1/16 for smooth, bounded adaptation.
            let delta = peak_travel as i32 - self.stats.mean_peak as i32;
            self.stats.mean_peak = (self.stats.mean_peak as i32 + delta / 16)
                .clamp(0, KLL_ANALOG_FULL_SCALE as i32) as u16;
            let dev_delta = abs_err as i32 - self.stats.mean_abs_dev as i32;
            self.stats.mean_abs_dev = (self.stats.mean_abs_dev as i32 + dev_delta / 16)
                .clamp(0, KLL_ANALOG_FULL_SCALE as i32)
                as u16;
            if peak_travel < self.stats.min_peak {
                self.stats.min_peak = peak_travel;
            }
            if peak_travel > self.stats.max_peak {
                self.stats.max_peak = peak_travel;
            }
        }
        self.stats.observations = self.stats.observations.saturating_add(1);
        Ok(())
    }

    /// Compute a bounded, explainable threshold proposal from current aggregate stats.
    pub fn evaluate(
        &self,
        policy: &AdaptivePolicy,
        current: ActuationThresholds,
    ) -> Option<AdaptiveRecommendation> {
        if policy.mode == AdaptiveMode::Off {
            return None;
        }
        let confident = self.stats.observations >= policy.min_observations
            && self.stats.mean_abs_dev <= policy.max_spread;
        if !confident {
            return None;
        }

        let pct = policy.target_peak_percent.clamp(30, 75) as u32;
        let raw_target = ((self.stats.mean_peak as u32) * pct / 100) as u16;
        let clamped_target = raw_target.clamp(policy.min_press, policy.max_press);

        // Rate-limit step size relative to current press threshold.
        let bounded_press = if clamped_target > current.press {
            current
                .press
                .saturating_add(policy.max_step_delta)
                .min(clamped_target)
        } else {
            current
                .press
                .saturating_sub(policy.max_step_delta)
                .max(clamped_target)
        }
        .clamp(policy.min_press, policy.max_press);

        let gap = current
            .press
            .saturating_sub(current.release)
            .max(policy.min_hysteresis);
        let bounded_release = bounded_press.saturating_sub(gap);
        let proposed =
            ActuationThresholds::new(bounded_press, bounded_release, policy.min_hysteresis).ok()?;

        Some(AdaptiveRecommendation {
            proposed,
            confident,
            apply_automatically: policy.mode == AdaptiveMode::AutoApply,
        })
    }
}
