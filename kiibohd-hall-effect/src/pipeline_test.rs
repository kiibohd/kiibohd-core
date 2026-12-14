// Copyright 2026 Input Club / Kiibohd Contributors
//
// Licensed under the Apache License, Version 2.0, <LICENSE-APACHE or
// http://apache.org/licenses/LICENSE-2.0> or the MIT license <LICENSE-MIT or
// http://opensource.org/licenses/MIT>, at your option. This file may not be
// copied, modified, or distributed except according to those terms.

use crate::adaptive::{AdaptiveKeyEstimator, AdaptiveMode, AdaptivePolicy, StrokeExclusion};
use crate::lookup::SILO_ATSAM4S_LC605_GAIN_4X;
use crate::pipeline::{
    ActionOwnership, ActuationThresholds, AnalogBinding, KeyPipeline, NormalizedTravel,
    PhysicalTransition, PipelineEvent, SensorHealth, TemperatureTracker, ThresholdError,
    DEFAULT_MIN_HYSTERESIS, KLL_ANALOG_FULL_SCALE,
};
use crate::SensorMode;
use heapless::Vec;

const IDLE_LIMIT: usize = 40_000;

/// Find the raw 10-bit ADC sample that yields at least `target_distance` on the SILO 4x table
/// when calibrated at `idle_raw` (`sensor_zero`).
fn raw_for_distance(target_distance: u16) -> u16 {
    let entry = &SILO_ATSAM4S_LC605_GAIN_4X;
    let idle = entry.sensor_zero;
    for raw in idle..entry.max_ok_value {
        let d = entry.lookup(raw, 0);
        if d >= target_distance as i16 {
            return raw;
        }
    }
    entry.max_ok_value - 1
}

fn calibrated_key(switch_id: u16, press: u16, release: u16) -> KeyPipeline {
    let thresholds = ActuationThresholds::new(press, release, DEFAULT_MIN_HYSTERESIS).unwrap();
    let mut key = KeyPipeline::new(
        switch_id,
        SensorMode::Normal(&SILO_ATSAM4S_LC605_GAIN_4X),
        thresholds,
    );
    let idle = SILO_ATSAM4S_LC605_GAIN_4X.sensor_zero;
    for _ in 0..15 {
        let ev = key.process_sample::<IDLE_LIMIT>(idle);
        assert!(ev.is_empty());
    }
    assert_eq!(key.health(), SensorHealth::OK);
    key
}

#[test]
fn normalized_travel_conversions_match_kll_full_scale() {
    assert_eq!(NormalizedTravel::from_calibrated_distance(-50).raw(), 0);
    assert_eq!(
        NormalizedTravel::from_calibrated_distance(5000).raw(),
        KLL_ANALOG_FULL_SCALE
    );
    assert_eq!(NormalizedTravel::from_percent(0).raw(), 0);
    assert_eq!(NormalizedTravel::from_percent(30).raw(), 1200);
    assert_eq!(NormalizedTravel::from_percent(75).raw(), 3000);
    assert_eq!(NormalizedTravel::from_percent(100).raw(), 4000);
    assert_eq!(NormalizedTravel::from_percent(150).raw(), 4000);
    assert_eq!(NormalizedTravel(1200).to_percent(), 30);
    assert_eq!(NormalizedTravel(3000).to_percent(), 75);
    assert_eq!(NormalizedTravel(2000).to_basis_points(), 5000);
    assert_eq!(NormalizedTravel(4000).to_u16_axis(), 65_535);
    assert_eq!(NormalizedTravel(0).to_u16_axis(), 0);
}

#[test]
fn threshold_validation_enforces_range_and_hysteresis() {
    assert_eq!(
        ActuationThresholds::new(0, 0, 40),
        Err(ThresholdError::OutOfRange)
    );
    assert_eq!(
        ActuationThresholds::new(4001, 100, 40),
        Err(ThresholdError::OutOfRange)
    );
    assert_eq!(
        ActuationThresholds::new(500, 500, 40),
        Err(ThresholdError::OutOfRange)
    );
    assert_eq!(
        ActuationThresholds::new(500, 480, 40),
        Err(ThresholdError::InsufficientHysteresis)
    );
    let ok = ActuationThresholds::new(500, 460, 40).unwrap();
    assert_eq!((ok.press, ok.release), (500, 460));
}

#[test]
fn single_scan_jump_crosses_two_thresholds_in_deterministic_order() {
    let mut key = calibrated_key(13, 400, 200);
    key.set_ownership(ActionOwnership::ConsumeDigital);
    // Register deep binding before shallow to verify engine sorts deterministically.
    key.add_binding(AnalogBinding::DownCrossing {
        threshold: 3000,
        hysteresis: 80,
        action_id: 17,
    })
    .unwrap();
    key.add_binding(AnalogBinding::DownCrossing {
        threshold: 1200,
        hysteresis: 80,
        action_id: 16,
    })
    .unwrap();
    key.add_binding(AnalogBinding::UpCrossing {
        threshold: 3000,
        hysteresis: 80,
        action_id: 18,
    })
    .unwrap();

    // Jump straight from idle to 85% (3400) in a single scan.
    let deep = raw_for_distance(3400);
    let ev = key.process_sample::<IDLE_LIMIT>(deep);
    assert_eq!(
        ev.as_slice(),
        &[
            PipelineEvent::Physical(PhysicalTransition::Pressed { switch_id: 13 }),
            PipelineEvent::AnalogTap {
                switch_id: 13,
                action_id: 16
            },
            PipelineEvent::AnalogTap {
                switch_id: 13,
                action_id: 17
            },
        ]
    );

    // Steady hold does not repeat crossings or emit digital events.
    assert!(key.process_sample::<IDLE_LIMIT>(deep).is_empty());

    // Hover slightly below 3000 (at 2950): triggers UpCrossing(3000) once;
    // DownCrossing(3000) hysteresis=80 prevents re-triggering until <= 2920.
    let just_below = raw_for_distance(2950);
    let ev_up = key.process_sample::<IDLE_LIMIT>(just_below);
    assert_eq!(
        ev_up.as_slice(),
        &[PipelineEvent::AnalogTap {
            switch_id: 13,
            action_id: 18
        }]
    );

    // Release fully back to idle: balanced Physical::Released only (no DigitalRelease since consumed).
    let idle = SILO_ATSAM4S_LC605_GAIN_4X.sensor_zero;
    let ev_rel = key.process_sample::<IDLE_LIMIT>(idle);
    assert_eq!(ev_rel.len(), 1);
    assert!(matches!(
        ev_rel[0],
        PipelineEvent::Physical(PhysicalTransition::Released { switch_id: 13, .. })
    ));
}

#[test]
fn peak_on_release_selects_shallow_or_deep_exclusively() {
    let mut key = calibrated_key(1, 400, 200);
    key.set_ownership(ActionOwnership::ConsumeDigital);
    key.add_binding(AnalogBinding::PeakOnRelease {
        min_peak: 1200,
        max_peak: 3000,
        action_id: 13,
    })
    .unwrap();
    key.add_binding(AnalogBinding::PeakOnRelease {
        min_peak: 3000,
        max_peak: 4001,
        action_id: 14,
    })
    .unwrap();

    let idle = SILO_ATSAM4S_LC605_GAIN_4X.sensor_zero;
    // Shallow stroke (peak ~2000)
    let _ = key.process_sample::<IDLE_LIMIT>(raw_for_distance(2000));
    let rel_shallow = key.process_sample::<IDLE_LIMIT>(idle);
    assert!(rel_shallow.contains(&PipelineEvent::AnalogTap {
        switch_id: 1,
        action_id: 13
    }));
    assert!(!rel_shallow.contains(&PipelineEvent::AnalogTap {
        switch_id: 1,
        action_id: 14
    }));

    // Deep stroke (peak ~3500)
    let _ = key.process_sample::<IDLE_LIMIT>(raw_for_distance(1800));
    let _ = key.process_sample::<IDLE_LIMIT>(raw_for_distance(3500));
    let _ = key.process_sample::<IDLE_LIMIT>(raw_for_distance(1800));
    let rel_deep = key.process_sample::<IDLE_LIMIT>(idle);
    assert!(rel_deep.contains(&PipelineEvent::AnalogTap {
        switch_id: 1,
        action_id: 14
    }));
    assert!(!rel_deep.contains(&PipelineEvent::AnalogTap {
        switch_id: 1,
        action_id: 13
    }));
}

#[test]
fn staged_threshold_change_while_held_guarantees_balanced_release() {
    let mut key = calibrated_key(42, 400, 200);
    let mid = raw_for_distance(1000);
    let press_ev = key.process_sample::<IDLE_LIMIT>(mid);
    assert!(press_ev.contains(&PipelineEvent::DigitalPress { switch_id: 42 }));

    // Raise threshold above current travel while key is still held.
    let higher = ActuationThresholds::new(2000, 1500, DEFAULT_MIN_HYSTERESIS).unwrap();
    key.stage_override(Some(higher));
    let next_ev = key.process_sample::<IDLE_LIMIT>(mid);
    assert!(next_ev.contains(&PipelineEvent::DigitalRelease { switch_id: 42 }));
    assert!(matches!(
        next_ev.last(),
        Some(PipelineEvent::Physical(PhysicalTransition::Released {
            switch_id: 42,
            ..
        }))
    ));
    // Subsequent scans at same level stay released.
    assert!(key.process_sample::<IDLE_LIMIT>(mid).is_empty());
}

#[test]
fn sensor_faults_and_recalibration_suppress_output_with_balanced_release() {
    let mut key = calibrated_key(7, 400, 200);
    key.add_binding(AnalogBinding::DepthHold {
        threshold: 1500,
        hysteresis: 100,
        action_id: 99,
    })
    .unwrap();

    let deep = raw_for_distance(2200);
    let ev = key.process_sample::<IDLE_LIMIT>(deep);
    assert!(ev.contains(&PipelineEvent::DigitalPress { switch_id: 7 }));
    assert!(ev.contains(&PipelineEvent::AnalogHoldStart {
        switch_id: 7,
        action_id: 99
    }));

    // Inject missing sensor fault (raw == 0) while held -> must release both hold and digital!
    let fault_ev = key.process_sample::<IDLE_LIMIT>(0);
    assert!(key.health().has(SensorHealth::MISSING));
    assert!(fault_ev.contains(&PipelineEvent::AnalogHoldEnd {
        switch_id: 7,
        action_id: 99
    }));
    assert!(fault_ev.contains(&PipelineEvent::DigitalRelease { switch_id: 7 }));

    // Inject saturated sensor -> suppressed, no spurious events.
    assert!(key.process_sample::<IDLE_LIMIT>(1023).is_empty());
    assert!(key.health().has(SensorHealth::SATURATED));

    // Recover and recalibrate while pressed.
    let idle = SILO_ATSAM4S_LC605_GAIN_4X.sensor_zero;
    for _ in 0..15 {
        let _ = key.process_sample::<IDLE_LIMIT>(idle);
    }
    let _ = key.process_sample::<IDLE_LIMIT>(deep);
    let recal_ev = key.start_recalibration();
    assert!(recal_ev.contains(&PipelineEvent::DigitalRelease { switch_id: 7 }));
    assert!(key.health().has(SensorHealth::NOT_CALIBRATED));
}

#[test]
fn stuck_sensor_is_detected_and_suppressed() {
    let mut key = calibrated_key(9, 400, 200);
    key.set_fault_limits(10, 250);
    let held = raw_for_distance(1500);
    let ev0 = key.process_sample::<IDLE_LIMIT>(held);
    assert!(ev0.contains(&PipelineEvent::DigitalPress { switch_id: 9 }));

    let mut released_on_stuck = false;
    for _ in 0..12 {
        let ev = key.process_sample::<IDLE_LIMIT>(held);
        if ev.contains(&PipelineEvent::DigitalRelease { switch_id: 9 }) {
            released_on_stuck = true;
            break;
        }
    }
    assert!(released_on_stuck);
    assert!(key.health().has(SensorHealth::STUCK));
}

#[test]
fn temperature_tracker_records_min_max_and_drift() {
    let mut temp = TemperatureTracker::new();
    for s in [1500, 1510, 1520, 1490, 1560] {
        temp.record(s);
    }
    assert_eq!(temp.samples(), 5);
    assert_eq!(temp.min, 1490);
    assert_eq!(temp.max, 1560);
    assert_eq!(temp.current, 1560);
    assert!(temp.drift_from_baseline() > 0);
}

#[test]
fn adaptive_estimator_off_by_default_and_bounded_across_histories() {
    let default_policy = AdaptivePolicy::default();
    assert_eq!(default_policy.mode, AdaptiveMode::Off);
    let current = ActuationThresholds::new(1200, 1000, DEFAULT_MIN_HYSTERESIS).unwrap();
    let mut est = AdaptiveKeyEstimator::new();
    assert_eq!(
        est.record_stroke(&default_policy, 2500, 80, true, false),
        Err(StrokeExclusion::ModeOff)
    );
    assert!(est.evaluate(&default_policy, current).is_none());

    // Exclusions: gaming mode, unhealthy sensor, long hold, out-of-bounds.
    let propose = AdaptivePolicy {
        mode: AdaptiveMode::ProposeOnly,
        min_observations: 10,
        ..Default::default()
    };
    assert_eq!(
        est.record_stroke(&propose, 2500, 80, true, true),
        Err(StrokeExclusion::GamingOrAnalogProfile)
    );
    assert_eq!(
        est.record_stroke(&propose, 2500, 80, false, false),
        Err(StrokeExclusion::SensorUnhealthy)
    );
    assert_eq!(
        est.record_stroke(&propose, 2500, 900, true, false),
        Err(StrokeExclusion::HeldOrAmbiguous)
    );
    assert_eq!(
        est.record_stroke(&propose, 100, 80, true, false),
        Err(StrokeExclusion::OutOfBoundsPeak)
    );

    // Shallow consistent typist (~1600 peak -> target 55% = 880, rate-limited by max_step_delta=80 from 1200 -> 1120).
    for _ in 0..12 {
        est.record_stroke(&propose, 1600, 70, true, false).unwrap();
    }
    let rec = est.evaluate(&propose, current).unwrap();
    assert!(rec.confident);
    assert!(!rec.apply_automatically);
    assert_eq!(rec.proposed.press, 1120);
    assert_eq!(rec.proposed.release, 920);

    // Auto-apply mode on heavy typist (~3600 peak -> target 1980, stepped +80).
    let auto = AdaptivePolicy {
        mode: AdaptiveMode::AutoApply,
        min_observations: 10,
        ..Default::default()
    };
    est.reset();
    for _ in 0..15 {
        est.record_stroke(&auto, 3600, 90, true, false).unwrap();
    }
    let rec_heavy = est.evaluate(&auto, current).unwrap();
    assert!(rec_heavy.apply_automatically);
    assert_eq!(rec_heavy.proposed.press, 1280);
    assert!(rec_heavy.proposed.press - rec_heavy.proposed.release >= auto.min_hysteresis);

    // Noisy / mixed history exceeds max_spread -> suppressed (no recommendation).
    est.reset();
    for i in 0..20 {
        let peak = if i % 2 == 0 { 800 } else { 3800 };
        est.record_stroke(&auto, peak, 80, true, false).unwrap();
    }
    assert!(est.evaluate(&auto, current).is_none());
}

#[test]
fn parity_trace_produces_identical_events_for_repeated_runs() {
    let trace = [
        raw_for_distance(0),
        raw_for_distance(800),
        raw_for_distance(1500),
        raw_for_distance(3200),
        raw_for_distance(1500),
        raw_for_distance(100),
    ];
    let run_once = || {
        let mut k = calibrated_key(1, 400, 200);
        k.set_ownership(ActionOwnership::CoexistWithDigital);
        k.add_binding(AnalogBinding::DownCrossing {
            threshold: 1200,
            hysteresis: 80,
            action_id: 1,
        })
        .unwrap();
        let mut out: Vec<PipelineEvent, 32> = Vec::new();
        for &raw in &trace {
            for e in k.process_sample::<IDLE_LIMIT>(raw) {
                let _ = out.push(e);
            }
        }
        out
    };
    let rtic_sim = run_once();
    let rmk_sim = run_once();
    assert_eq!(rtic_sim, rmk_sim);
    assert!(rtic_sim.contains(&PipelineEvent::DigitalPress { switch_id: 1 }));
    assert!(rtic_sim.contains(&PipelineEvent::DigitalRelease { switch_id: 1 }));
    assert!(rtic_sim.contains(&PipelineEvent::AnalogTap {
        switch_id: 1,
        action_id: 1
    }));
}
