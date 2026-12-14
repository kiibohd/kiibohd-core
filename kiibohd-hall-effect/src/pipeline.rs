// Copyright 2026 Input Club / Kiibohd Contributors
//
// Licensed under the Apache License, Version 2.0, <LICENSE-APACHE or
// http://apache.org/licenses/LICENSE-2.0> or the MIT license <LICENSE-MIT or
// http://opensource.org/licenses/MIT>, at your option. This file may not be
// copied, modified, or distributed except according to those terms.

//! Shared `no_std`, allocation-free Hall-effect calibration, health monitoring,
//! manual actuation, depth-crossing, and peak-on-release intent pipeline.
//!
//! Designed so both RTIC and RMK produce identical calibrated travel, physical
//! transitions, and analog/intent actions from the same sample trace.

use crate::{CalibrationStatus, KeyState, SenseData, SensorMode};
use heapless::Vec;

/// Reference full-scale calibrated travel matching `KLLAnalogFullScale = 4000`.
pub const KLL_ANALOG_FULL_SCALE: u16 = 4000;

/// Default minimum hysteresis separation (in lookup units; 1% of 4000).
pub const DEFAULT_MIN_HYSTERESIS: u16 = 40;

/// Maximum depth/intent bindings supported per key in the shared action engine.
pub const MAX_KEY_ANALOG_BINDINGS: usize = 4;

/// Maximum events emitted by one key on a single scan frame.
pub const MAX_PIPELINE_EVENTS: usize = 8;

/// Normalized fixed-point travel in `[0, KLL_ANALOG_FULL_SCALE]` (`0..=4000`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct NormalizedTravel(pub u16);

impl NormalizedTravel {
    pub const ZERO: Self = Self(0);
    pub const FULL: Self = Self(KLL_ANALOG_FULL_SCALE);

    /// Construct from a calibrated signed lookup distance, clamping to `[0, 4000]`.
    pub const fn from_calibrated_distance(distance: i16) -> Self {
        if distance <= 0 {
            Self(0)
        } else if distance as u16 >= KLL_ANALOG_FULL_SCALE {
            Self(KLL_ANALOG_FULL_SCALE)
        } else {
            Self(distance as u16)
        }
    }

    /// Construct from a KLL percentage (`0..=100`).
    pub const fn from_percent(percent: u8) -> Self {
        let clamped = if percent > 100 { 100 } else { percent } as u32;
        Self(((clamped * KLL_ANALOG_FULL_SCALE as u32) / 100) as u16)
    }

    /// Convert to integer percentage (`0..=100`), rounding to nearest.
    pub const fn to_percent(self) -> u8 {
        (((self.0 as u32) * 100 + (KLL_ANALOG_FULL_SCALE as u32 / 2))
            / KLL_ANALOG_FULL_SCALE as u32) as u8
    }

    /// Convert to basis points (`0..=10000`, 0.01% resolution).
    pub const fn to_basis_points(self) -> u16 {
        (((self.0 as u32) * 10_000) / KLL_ANALOG_FULL_SCALE as u32) as u16
    }

    /// Convert to full 16-bit unsigned axis (`0..=65535`) for HID-IO / virtual gamepad output.
    pub const fn to_u16_axis(self) -> u16 {
        (((self.0 as u32) * 65_535) / KLL_ANALOG_FULL_SCALE as u32) as u16
    }

    /// Raw fixed-point lookup units (`0..=4000`).
    pub const fn raw(self) -> u16 {
        self.0
    }
}

/// Per-key sensor health bitmask. Any non-zero fault flag suppresses output
/// until the sensor recovers and settles coherently.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct SensorHealth(pub u8);

impl SensorHealth {
    pub const OK: Self = Self(0);
    pub const NOT_CALIBRATED: u8 = 1 << 0;
    pub const MISSING: u8 = 1 << 1;
    pub const SATURATED: u8 = 1 << 2;
    pub const STUCK: u8 = 1 << 3;
    pub const UNSTABLE: u8 = 1 << 4;
    pub const WRONG_POLE: u8 = 1 << 5;

    pub const fn is_healthy(self) -> bool {
        self.0 == 0
    }

    pub const fn has(self, flag: u8) -> bool {
        (self.0 & flag) != 0
    }

    pub fn set(&mut self, flag: u8) {
        self.0 |= flag;
    }

    pub fn clear(&mut self, flag: u8) {
        self.0 &= !flag;
    }
}

/// Validated press/release thresholds in calibrated travel units (`0..=4000`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct ActuationThresholds {
    pub press: u16,
    pub release: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum ThresholdError {
    OutOfRange,
    InsufficientHysteresis,
}

impl ActuationThresholds {
    pub const fn new(
        press: u16,
        release: u16,
        min_hysteresis: u16,
    ) -> Result<Self, ThresholdError> {
        if press == 0 || press > KLL_ANALOG_FULL_SCALE || release >= press {
            return Err(ThresholdError::OutOfRange);
        }
        if press - release < min_hysteresis {
            return Err(ThresholdError::InsufficientHysteresis);
        }
        Ok(Self { press, release })
    }
}

/// Policy for whether a key's analog depth/intent binding consumes its ordinary
/// digital switch binding (ensures one press has one clear owner on both RTIC and RMK).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum ActionOwnership {
    /// Emit ordinary digital Press/Release alongside analog crossings.
    CoexistWithDigital,
    /// Suppress ordinary digital Press/Release when analog bindings are configured on this key.
    ConsumeDigital,
}

/// Shared analog action binding (usable by both KLL/RTIC and RMK side paths).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum AnalogBinding {
    /// Fires when travel crosses `threshold` moving downward (`prev < threshold && curr >= threshold`).
    DownCrossing {
        threshold: u16,
        hysteresis: u16,
        action_id: u16,
    },
    /// Fires when travel crosses `threshold` moving upward (`prev >= threshold && curr < threshold`).
    UpCrossing {
        threshold: u16,
        hysteresis: u16,
        action_id: u16,
    },
    /// Fires once on release if the stroke's peak travel landed in `[min_peak, max_peak)`.
    PeakOnRelease {
        min_peak: u16,
        max_peak: u16,
        action_id: u16,
    },
    /// Active while travel is at or above `threshold` (with `hysteresis` release margin).
    DepthHold {
        threshold: u16,
        hysteresis: u16,
        action_id: u16,
    },
}

/// Physical transition emitted once per confirmed actuation/release (used for key sounds and stats).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum PhysicalTransition {
    Pressed {
        switch_id: u16,
    },
    Released {
        switch_id: u16,
        peak: NormalizedTravel,
    },
}

/// Unified pipeline event emitted for a single key scan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum PipelineEvent {
    /// Digital key press (respects `ActionOwnership`).
    DigitalPress { switch_id: u16 },
    /// Digital key release (guaranteed balanced with every `DigitalPress`).
    DigitalRelease { switch_id: u16 },
    /// One-shot tap triggered by a downward/upward depth crossing or peak-on-release intent.
    AnalogTap { switch_id: u16, action_id: u16 },
    /// Depth-hold binding became active.
    AnalogHoldStart { switch_id: u16, action_id: u16 },
    /// Depth-hold binding released (guaranteed balanced with `AnalogHoldStart`).
    AnalogHoldEnd { switch_id: u16, action_id: u16 },
    /// Physical switch transition (always emitted once per mechanical stroke, even if digital is consumed).
    Physical(PhysicalTransition),
}

/// Snapshot of a key's raw and calibrated state for telemetry and diagnostics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct KeyTelemetry {
    pub switch_id: u16,
    pub raw_sample: u16,
    pub raw_offset: i16,
    pub travel: NormalizedTravel,
    pub pressed: bool,
    pub health: SensorHealth,
}

/// MCU internal temperature tracker (SAM4S ADC channel 15).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct TemperatureTracker {
    pub current: u16,
    pub min: u16,
    pub max: u16,
    pub baseline: u16,
    samples: u32,
}

impl Default for TemperatureTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl TemperatureTracker {
    pub const fn new() -> Self {
        Self {
            current: 0,
            min: u16::MAX,
            max: 0,
            baseline: 0,
            samples: 0,
        }
    }

    pub fn record(&mut self, adc_raw: u16) {
        self.current = adc_raw;
        if adc_raw < self.min {
            self.min = adc_raw;
        }
        if adc_raw > self.max {
            self.max = adc_raw;
        }
        if self.samples == 0 {
            self.baseline = adc_raw;
        } else {
            // Simple fixed-point EMA (alpha = 1/16)
            let diff = adc_raw as i32 - self.baseline as i32;
            self.baseline = (self.baseline as i32 + diff / 16) as u16;
        }
        self.samples = self.samples.saturating_add(1);
    }

    pub const fn drift_from_baseline(&self) -> i16 {
        self.current as i16 - self.baseline as i16
    }

    pub const fn samples(&self) -> u32 {
        self.samples
    }
}

/// Per-key runtime state combining `SenseData`, health monitoring, staged thresholds,
/// and balanced analog action tracking.
#[derive(Clone, Debug)]
pub struct KeyPipeline {
    switch_id: u16,
    sense: SenseData,
    health: SensorHealth,
    default_thresholds: ActuationThresholds,
    override_thresholds: Option<ActuationThresholds>,
    staged_thresholds: Option<Option<ActuationThresholds>>,
    ownership: ActionOwnership,
    bindings: Vec<AnalogBinding, MAX_KEY_ANALOG_BINDINGS>,
    /// Tracks whether each binding is currently latched/armed (for hysteresis & balanced hold release).
    binding_active: [bool; MAX_KEY_ANALOG_BINDINGS],
    digital_emitted: bool,
    physical_pressed: bool,
    stroke_peak: u16,
    prev_travel: u16,
    prev_raw: u16,
    stuck_counter: u16,
    unstable_counter: u8,
    stuck_limit: u16,
    jitter_limit: u16,
}

impl KeyPipeline {
    pub fn new(switch_id: u16, mode: SensorMode, default_thresholds: ActuationThresholds) -> Self {
        Self {
            switch_id,
            sense: SenseData::new(
                mode,
                default_thresholds.press as i16,
                default_thresholds.release as i16,
            ),
            health: SensorHealth(SensorHealth::NOT_CALIBRATED),
            default_thresholds,
            override_thresholds: None,
            staged_thresholds: None,
            ownership: ActionOwnership::CoexistWithDigital,
            bindings: Vec::new(),
            binding_active: [false; MAX_KEY_ANALOG_BINDINGS],
            digital_emitted: false,
            physical_pressed: false,
            stroke_peak: 0,
            prev_travel: 0,
            prev_raw: 0,
            stuck_counter: 0,
            unstable_counter: 0,
            stuck_limit: 5_000,
            jitter_limit: 250,
        }
    }

    pub const fn switch_id(&self) -> u16 {
        self.switch_id
    }

    pub const fn health(&self) -> SensorHealth {
        self.health
    }

    pub const fn effective_thresholds(&self) -> ActuationThresholds {
        match self.override_thresholds {
            Some(t) => t,
            None => self.default_thresholds,
        }
    }

    pub fn set_ownership(&mut self, ownership: ActionOwnership) {
        self.ownership = ownership;
    }

    pub fn set_fault_limits(&mut self, stuck_limit: u16, jitter_limit: u16) {
        self.stuck_limit = stuck_limit;
        self.jitter_limit = jitter_limit;
    }

    pub fn clear_bindings(&mut self) {
        self.bindings.clear();
        self.binding_active = [false; MAX_KEY_ANALOG_BINDINGS];
    }

    pub fn add_binding(&mut self, binding: AnalogBinding) -> Result<(), AnalogBinding> {
        self.bindings.push(binding)
    }

    /// Stage a per-key override (or `None` to revert to profile default) to apply
    /// cleanly at the next scan boundary.
    pub fn stage_override(&mut self, override_thresholds: Option<ActuationThresholds>) {
        self.staged_thresholds = Some(override_thresholds);
    }

    /// Update profile default thresholds (takes effect on next scan boundary if no override).
    pub fn set_default_thresholds(&mut self, defaults: ActuationThresholds) {
        self.default_thresholds = defaults;
        if self.override_thresholds.is_none() {
            self.staged_thresholds = Some(None);
        }
    }

    /// Apply any staged threshold update at a scan boundary, guaranteeing balanced release
    /// if a held key is now below the new release threshold.
    pub fn apply_staged_at_scan_boundary(&mut self) -> Vec<PipelineEvent, MAX_PIPELINE_EVENTS> {
        let mut events = Vec::new();
        if let Some(next_override) = self.staged_thresholds.take() {
            self.override_thresholds = next_override;
            let eff = self.effective_thresholds();
            self.sense
                .update_activation(eff.press as i16, eff.release as i16);
            if self.physical_pressed && self.prev_travel <= eff.release {
                self.emit_balanced_release(&mut events, false);
            }
        }
        events
    }

    /// Begin recalibration on this key, cleanly releasing any active outputs first.
    pub fn start_recalibration(&mut self) -> Vec<PipelineEvent, MAX_PIPELINE_EVENTS> {
        let mut events = Vec::new();
        self.emit_balanced_release(&mut events, false);
        let eff = self.effective_thresholds();
        self.sense = SenseData::new(self.sense.mode(), eff.press as i16, eff.release as i16);
        self.health = SensorHealth(SensorHealth::NOT_CALIBRATED);
        self.prev_travel = 0;
        self.stuck_counter = 0;
        self.unstable_counter = 0;
        events
    }

    /// Current telemetry snapshot.
    pub fn telemetry(&self) -> KeyTelemetry {
        let travel = self
            .sense
            .analysis()
            .map(|a| NormalizedTravel::from_calibrated_distance(a.distance))
            .unwrap_or(NormalizedTravel::ZERO);
        KeyTelemetry {
            switch_id: self.switch_id,
            raw_sample: self.sense.data().value(),
            raw_offset: self.sense.raw_offset(),
            travel,
            pressed: self.physical_pressed,
            health: self.health,
        }
    }

    /// Feed one raw 10-bit ADC sample into the shared pipeline and collect ordered,
    /// balanced events.
    pub fn process_sample<const IDLE_LIMIT: usize>(
        &mut self,
        raw_sample: u16,
    ) -> Vec<PipelineEvent, MAX_PIPELINE_EVENTS> {
        let mut events = self.apply_staged_at_scan_boundary();
        let mode = self.sense.mode();
        let entry = mode.entry();

        // 1. Electrical health checks before trusting sample.
        let mut fault = SensorHealth::OK;
        if raw_sample == 0 {
            fault.set(SensorHealth::MISSING);
        } else if raw_sample >= entry.max_ok_value {
            fault.set(SensorHealth::SATURATED);
        } else if raw_sample < entry.min_ok_value {
            fault.set(SensorHealth::WRONG_POLE);
        }

        // Detect sudden impossible spikes (unstable sensor) once previously seen.
        if self.prev_raw != 0 {
            let delta = raw_sample.abs_diff(self.prev_raw);
            if delta > self.jitter_limit {
                self.unstable_counter = self.unstable_counter.saturating_add(1);
            } else {
                self.unstable_counter = self.unstable_counter.saturating_sub(1);
            }
            if self.unstable_counter >= 4 {
                fault.set(SensorHealth::UNSTABLE);
            }
        }
        self.prev_raw = raw_sample;

        if !fault.is_healthy() {
            self.health = fault;
            self.emit_balanced_release(&mut events, false);
            return events;
        }

        // 2. Feed into core calibration/lookup engine.
        let _ = self.sense.add::<IDLE_LIMIT>(raw_sample);
        if self.sense.calibration() != CalibrationStatus::MagnetDetected {
            self.health = SensorHealth(SensorHealth::NOT_CALIBRATED);
            self.emit_balanced_release(&mut events, false);
            return events;
        }

        let Some(analysis) = self.sense.analysis() else {
            self.health = SensorHealth(SensorHealth::NOT_CALIBRATED);
            self.emit_balanced_release(&mut events, false);
            return events;
        };

        let travel = NormalizedTravel::from_calibrated_distance(analysis.distance);

        // Stuck-high detection: held identically at non-idle level for `stuck_limit` scans.
        if travel.raw() > 0 && travel.raw() == self.prev_travel {
            self.stuck_counter = self.stuck_counter.saturating_add(1);
            if self.stuck_counter >= self.stuck_limit {
                self.health = SensorHealth(SensorHealth::STUCK);
                self.emit_balanced_release(&mut events, false);
                return events;
            }
        } else {
            self.stuck_counter = 0;
        }

        self.health = SensorHealth::OK;

        // 3. Determine physical press/release state using effective thresholds.
        let eff = self.effective_thresholds();
        let next_pressed = if self.physical_pressed {
            travel.raw() > eff.release
        } else {
            travel.raw() >= eff.press
        };

        let consume_digital =
            self.ownership == ActionOwnership::ConsumeDigital && !self.bindings.is_empty();

        if next_pressed && !self.physical_pressed {
            self.physical_pressed = true;
            self.stroke_peak = travel.raw();
            let _ = events.push(PipelineEvent::Physical(PhysicalTransition::Pressed {
                switch_id: self.switch_id,
            }));
            if !consume_digital && !self.digital_emitted {
                self.digital_emitted = true;
                let _ = events.push(PipelineEvent::DigitalPress {
                    switch_id: self.switch_id,
                });
            }
        } else if next_pressed && self.physical_pressed {
            if travel.raw() > self.stroke_peak {
                self.stroke_peak = travel.raw();
            }
        }

        // 4. Process analog depth crossings & depth holds in deterministic order.
        //    For downward motion, emit shallow -> deep.
        //    For upward motion, emit deep -> shallow.
        self.process_analog_bindings(self.prev_travel, travel.raw(), &mut events);

        // 5. Handle physical release + peak-on-release intent selection.
        if !next_pressed && self.physical_pressed {
            self.emit_balanced_release(&mut events, true);
        }

        self.prev_travel = travel.raw();
        events
    }

    fn process_analog_bindings(
        &mut self,
        prev: u16,
        curr: u16,
        events: &mut Vec<PipelineEvent, MAX_PIPELINE_EVENTS>,
    ) {
        let len = self.bindings.len();
        if len == 0 {
            return;
        }
        // Build index order sorted by threshold (ascending on press, descending on release).
        let mut order: [usize; MAX_KEY_ANALOG_BINDINGS] = [0, 1, 2, 3];
        let threshold_of = |b: AnalogBinding| -> u16 {
            match b {
                AnalogBinding::DownCrossing { threshold, .. }
                | AnalogBinding::UpCrossing { threshold, .. }
                | AnalogBinding::DepthHold { threshold, .. } => threshold,
                AnalogBinding::PeakOnRelease { min_peak, .. } => min_peak,
            }
        };
        let moving_down = curr >= prev;
        for i in 0..len {
            for j in (i + 1)..len {
                let ti = threshold_of(self.bindings[order[i]]);
                let tj = threshold_of(self.bindings[order[j]]);
                let swap = if moving_down { tj < ti } else { tj > ti };
                if swap {
                    order.swap(i, j);
                }
            }
        }

        for &idx in &order[..len] {
            match self.bindings[idx] {
                AnalogBinding::DownCrossing {
                    threshold,
                    hysteresis,
                    action_id,
                } => {
                    let reset_level = threshold.saturating_sub(hysteresis);
                    if !self.binding_active[idx] && curr >= threshold {
                        self.binding_active[idx] = true;
                        let _ = events.push(PipelineEvent::AnalogTap {
                            switch_id: self.switch_id,
                            action_id,
                        });
                    } else if self.binding_active[idx] && curr <= reset_level {
                        self.binding_active[idx] = false;
                    }
                }
                AnalogBinding::UpCrossing {
                    threshold,
                    hysteresis,
                    action_id,
                } => {
                    let arm_level = threshold.saturating_add(hysteresis);
                    if !self.binding_active[idx] && curr >= arm_level {
                        self.binding_active[idx] = true;
                    } else if self.binding_active[idx] && curr < threshold {
                        self.binding_active[idx] = false;
                        let _ = events.push(PipelineEvent::AnalogTap {
                            switch_id: self.switch_id,
                            action_id,
                        });
                    }
                }
                AnalogBinding::DepthHold {
                    threshold,
                    hysteresis,
                    action_id,
                } => {
                    let release_level = threshold.saturating_sub(hysteresis);
                    if !self.binding_active[idx] && curr >= threshold {
                        self.binding_active[idx] = true;
                        let _ = events.push(PipelineEvent::AnalogHoldStart {
                            switch_id: self.switch_id,
                            action_id,
                        });
                    } else if self.binding_active[idx] && curr <= release_level {
                        self.binding_active[idx] = false;
                        let _ = events.push(PipelineEvent::AnalogHoldEnd {
                            switch_id: self.switch_id,
                            action_id,
                        });
                    }
                }
                AnalogBinding::PeakOnRelease { .. } => {}
            }
        }
    }

    fn emit_balanced_release(
        &mut self,
        events: &mut Vec<PipelineEvent, MAX_PIPELINE_EVENTS>,
        evaluate_intent: bool,
    ) {
        // Release any active depth holds first to guarantee balanced output.
        for idx in 0..self.bindings.len() {
            if self.binding_active[idx] {
                if let AnalogBinding::DepthHold { action_id, .. } = self.bindings[idx] {
                    let _ = events.push(PipelineEvent::AnalogHoldEnd {
                        switch_id: self.switch_id,
                        action_id,
                    });
                }
                self.binding_active[idx] = false;
            }
        }

        if evaluate_intent && self.physical_pressed && self.stroke_peak > 0 {
            // Select the single matching exclusive PeakOnRelease band.
            for &binding in &self.bindings {
                if let AnalogBinding::PeakOnRelease {
                    min_peak,
                    max_peak,
                    action_id,
                } = binding
                {
                    if self.stroke_peak >= min_peak && self.stroke_peak < max_peak {
                        let _ = events.push(PipelineEvent::AnalogTap {
                            switch_id: self.switch_id,
                            action_id,
                        });
                        break;
                    }
                }
            }
        }

        if self.digital_emitted {
            self.digital_emitted = false;
            let _ = events.push(PipelineEvent::DigitalRelease {
                switch_id: self.switch_id,
            });
        }

        if self.physical_pressed {
            let peak = NormalizedTravel(self.stroke_peak.min(KLL_ANALOG_FULL_SCALE));
            self.physical_pressed = false;
            self.stroke_peak = 0;
            let _ = events.push(PipelineEvent::Physical(PhysicalTransition::Released {
                switch_id: self.switch_id,
                peak,
            }));
        }
    }

    /// Expose underlying `KeyState` for diagnostics.
    pub fn key_state(&self) -> KeyState {
        self.sense
            .analysis()
            .map(|a| a.state)
            .unwrap_or(KeyState::Off {
                cycles_since_state_change: u32::MAX,
            })
    }
}
