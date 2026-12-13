// Copyright 2021-2022 Jacob Alexander
//
// Licensed under the Apache License, Version 2.0, <LICENSE-APACHE or
// http://apache.org/licenses/LICENSE-2.0> or the MIT license <LICENSE-MIT or
// http://opensource.org/licenses/MIT>, at your option. This file may not be
// copied, modified, or distributed except according to those terms.

#![cfg(test)]

use crate::emitters::kllcore::{KllCoreData, KllCoreValidation};
use crate::types::KllFile;
use flexi_logger::Logger;
use layouts_rs::Layouts;
use log::*;
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

enum LogError {
    CouldNotStartLogger,
}

/// Lite logging setup
fn setup_logging_lite() -> Result<(), LogError> {
    match Logger::try_with_env_or_str("")
        .unwrap()
        .format(flexi_logger::colored_default_format)
        .format_for_files(flexi_logger::colored_detailed_format)
        .duplicate_to_stderr(flexi_logger::Duplicate::All)
        .start()
    {
        Err(_) => Err(LogError::CouldNotStartLogger),
        Ok(_) => Ok(()),
    }
}

#[test]
fn trigger() {
    let test = fs::read_to_string("examples/kllcoretest.kll").unwrap();
    let result = KllFile::from_str(&test);
    let state = result.unwrap().into_struct();

    // Generate trigger guides
    let mut trigger_guides = Vec::new();
    for trigger_list in state.trigger_lists() {
        let mut guide = trigger_list.kll_core_guide();
        trigger_guides.append(&mut guide);
    }

    // TODO Validate
}

#[test]
fn result() {
    let test = fs::read_to_string("examples/kllcoretest.kll").unwrap();
    let result = KllFile::from_str(&test);
    let state = result.unwrap().into_struct();
    let mut layouts = Layouts::from_dir(PathBuf::from("layouts"));

    // Generate result guides
    let mut result_guides = Vec::new();
    for result_list in state.result_lists() {
        let mut guide = result_list.kll_core_guide(&mut layouts);
        result_guides.append(&mut guide);
    }

    // TODO Validate
}

#[test]
fn trigger_result() {
    let test = fs::read_to_string("examples/kllcoretest.kll").unwrap();
    let result = KllFile::from_str(&test);
    let state = result.unwrap().into_struct();
    let mut layouts = Layouts::from_dir(PathBuf::from("layouts"));

    // Trigger and Result deduplication hashmaps
    let mut trigger_hash = HashMap::new();
    let mut result_hash = HashMap::new();

    // Trigger:Result mapping hashmap
    let mut trigger_result_hash = HashMap::new();

    // Generate trigger and result guides as well as the trigger result mapping
    let mut trigger_guides = Vec::new();
    let mut result_guides = Vec::new();
    let mut trigger_result_map: Vec<u16> = Vec::new();
    for (trigger_list, result_list) in state.trigger_result_lists() {
        let trigger_guide = trigger_list.kll_core_guide();
        // Determine if trigger guide has already been added
        let trigger_pos = *trigger_hash
            .entry(trigger_guide.clone())
            .or_insert_with(|| {
                let offset = trigger_guides.len();
                trigger_guides.extend_from_slice(&trigger_guide);
                offset
            });

        let result_guide = result_list.kll_core_guide(&mut layouts);
        // Determine if result guide has already been added
        let result_pos = *result_hash.entry(result_guide.clone()).or_insert_with(|| {
            let offset = result_guides.len();
            result_guides.extend_from_slice(&result_guide);
            offset
        });

        // Add trigger:result mapping
        if trigger_result_hash
            .insert((trigger_guide, result_guide), (trigger_pos, result_pos))
            .is_none()
        {
            trigger_result_map.push(trigger_pos as u16);
            trigger_result_map.push(result_pos as u16);
        }
    }

    // TODO Validate
}

#[test]
fn layer_lookup_simple() {
    setup_logging_lite().ok();

    let test = fs::read_to_string("examples/kllcoretest.kll").unwrap();
    let result = KllFile::from_str(&test);
    let state = result.unwrap().into_struct();
    let mut layers = vec![state];
    dbg!(layers.clone());
    let mut layouts = Layouts::from_dir(PathBuf::from("layouts"));
    let kdata = KllCoreData::new(&mut layers, &mut layouts);

    // TODO - Generate loop conditions using compiler
    let loop_condition_lookup: &[u32] = &[0];

    // Load data structures into kll-core
    const LAYOUT_SIZE: usize = 2;
    let lookup = kll_core::layout::LayerLookup::<LAYOUT_SIZE>::new(
        &kdata.raw_layer_lookup,
        &kdata.trigger_guides,
        &kdata.result_guides,
        &kdata.trigger_result_map,
        loop_condition_lookup,
    );

    // Initialize LayerState
    const STATE_SIZE: usize = 2;
    const MAX_LAYERS: usize = 2;
    const MAX_ACTIVE_LAYERS: usize = 2;
    const MAX_ACTIVE_TRIGGERS: usize = 2;
    const MAX_LAYER_STACK_CACHE: usize = 2;
    const MAX_OFF_STATE_LOOKUP: usize = 2;
    let mut layer_state = kll_core::layout::LayerState::<
        LAYOUT_SIZE,
        STATE_SIZE,
        MAX_LAYERS,
        MAX_ACTIVE_LAYERS,
        MAX_ACTIVE_TRIGGERS,
        MAX_LAYER_STACK_CACHE,
        MAX_OFF_STATE_LOOKUP,
    >::new(lookup, 0);

    // Generate Press event
    let event = kll_core::TriggerEvent::Switch {
        state: kll_core::trigger::Phro::Press,
        index: 0x00,
        last_state: 0,
    };

    // Process Press event
    const LSIZE: usize = 4;
    let ret = layer_state.process_trigger::<LSIZE>(event);
    assert!(ret.is_ok(), "Failed to enqueue: {:?} - {:?}", event, ret);

    // Confirm there are no off state lookups
    assert_eq!(
        layer_state.off_state_lookups().len(),
        0,
        "Unexpected off state lookups"
    );

    // Verify capability event
    let cap_runs = layer_state.finalize_triggers::<LSIZE>();
    trace!("cap_runs: {:?}", cap_runs);
    assert_eq!(
        cap_runs,
        [kll_core::CapabilityRun::HidKeyboard {
            state: kll_core::CapabilityEvent::Initial,
            id: kll_core::kll_hid::Keyboard::Esc,
        }],
        "Unexpected press result {:?}",
        cap_runs
    );

    // Next time iteration
    layer_state.increment_time();

    // Generate Release event
    let event = kll_core::TriggerEvent::Switch {
        state: kll_core::trigger::Phro::Release,
        index: 0x00,
        last_state: 0,
    };

    // Process Release event
    assert!(
        layer_state.process_trigger::<LSIZE>(event).is_ok(),
        "Failed to enqueue: {:?}",
        event
    );

    // Confirm there are no off state lookups
    assert_eq!(
        layer_state.off_state_lookups().len(),
        0,
        "Unexpected off state lookups"
    );

    // Verify capability event
    let cap_runs = layer_state.finalize_triggers::<LSIZE>();
    trace!("cap_runs: {:?}", cap_runs);
    assert_eq!(
        cap_runs,
        [kll_core::CapabilityRun::HidKeyboard {
            state: kll_core::CapabilityEvent::Last,
            id: kll_core::kll_hid::Keyboard::Esc,
        }],
        "Unexpected release result {:?}",
        cap_runs
    );
}

#[test]
fn generate_binary() {
    let source = include_str!("../../../examples/kllcoretest.kll");
    let mut layers = [KllFile::from_str(source).unwrap().into_struct()];
    let mut layouts = Layouts::from_dir(PathBuf::from("layouts"));
    let data = KllCoreData::new(&mut layers, &mut layouts);
    let mut image = Vec::new();
    data.write_binary(&mut image).unwrap();
    assert_eq!(&image[..8], b"KLLB\x01\x00\x00\x00");
    let read = |at| u32::from_le_bytes(image[at..at + 4].try_into().unwrap()) as usize;
    let expected_mapping: Vec<_> = data
        .trigger_result_map
        .iter()
        .flat_map(|word| word.to_le_bytes())
        .collect();
    let expected_timing: Vec<_> = data
        .loop_condition_lookup
        .iter()
        .flat_map(|ticks| ticks.to_le_bytes())
        .collect();
    let sections = [
        &data.trigger_guides,
        &data.result_guides,
        &expected_mapping,
        &data.raw_layer_lookup,
        &expected_timing,
    ];
    let mut next_offset = 48usize;
    for (index, section) in sections.into_iter().enumerate() {
        let offset = read(8 + index * 8);
        let length = read(12 + index * 8);
        assert_eq!(offset, next_offset.next_multiple_of(4));
        assert!(image[next_offset..offset].iter().all(|byte| *byte == 0));
        assert_eq!(&image[offset..offset + length], section);
        next_offset = offset + length;
    }
    assert_eq!(next_offset, image.len());
}

#[test]
fn generate_rust() {
    // todo
}

#[test]
fn keystone_basemap_rust() {
    setup_logging_lite().ok();

    let test = fs::read_to_string("examples/keystone_scancode_map.kll").unwrap();
    let result = KllFile::from_str(&test);
    let state = result.unwrap().into_struct();
    let mut layers = vec![state];
    dbg!(layers.clone());
    let mut layouts = Layouts::from_dir(PathBuf::from("layouts"));
    let kdata = KllCoreData::new(&mut layers, &mut layouts);

    const LAYOUT_SIZE: usize = 128;
    let mut kval = KllCoreValidation::<LAYOUT_SIZE>::new(&kdata, layers, layouts);
    kval.validate();
}

#[test]
fn lowers_consumer_and_system_usages_to_their_own_hid_pages() {
    use crate::types::{Action, Key, ResultType, State, StateMap, StateType};
    use kll_core::{kll_hid, Capability, CapabilityState};
    let mut layouts = Layouts::from_dir(PathBuf::from("layouts"));
    let action = |key| Action {
        result: ResultType::Output(key),
        state: Some(StateMap::new(vec![State {
            kind: StateType::Press,
            time: None,
        }])),
    };
    assert_eq!(
        action(Key::Consumer("VolumeUp")).kll_core_condition(&mut layouts),
        Capability::HidConsumerControl {
            id: kll_hid::ConsumerControl::VolumeUp,
            state: CapabilityState::Initial,
            loop_condition_index: 0,
        }
    );
    assert_eq!(
        action(Key::System("Sleep")).kll_core_condition(&mut layouts),
        Capability::HidSystemControl {
            id: kll_hid::SystemControl::Sleep,
            state: CapabilityState::Initial,
            loop_condition_index: 0,
        }
    );
}

#[test]
fn emits_kira_layer_and_maintenance_actions() {
    use crate::types::{
        Action, Capability as Declaration, LayerMode, ResultType, State, StateMap, StateType,
    };
    use kll_core::{hid, kll_hid, layer, Capability, CapabilityState};

    let mut layouts = Layouts::from_dir(PathBuf::from("layouts"));
    let pressed = |result| Action {
        result,
        state: Some(StateMap::new(vec![State {
            kind: StateType::Press,
            time: None,
        }])),
    };
    let declaration = |name, args| ResultType::Capability((Declaration::new(name, args), None));
    for (name, mode) in [
        ("kbdProtocolBoot", hid::Protocol::Boot),
        ("kbdProtocolNKRO", hid::Protocol::Application),
        ("toggleKbdProtocol", hid::Protocol::Toggle),
    ] {
        assert_eq!(
            pressed(declaration(name, vec![])).kll_core_condition(&mut layouts),
            Capability::HidProtocol {
                state: CapabilityState::Initial,
                loop_condition_index: 0,
                mode
            }
        );
    }
    assert_eq!(
        pressed(declaration("flashMode", vec![])).kll_core_condition(&mut layouts),
        Capability::McuFlashMode {
            state: CapabilityState::Initial,
            loop_condition_index: 0
        }
    );
    for usage in ["0xE4", "228"] {
        assert_eq!(
            pressed(declaration("releaseUSBKey", vec![usage])).kll_core_condition(&mut layouts),
            Capability::HidKeyboardState {
                state: CapabilityState::Initial,
                loop_condition_index: 0,
                id: kll_hid::Keyboard::from_usage(0xe4).unwrap(),
                key_state: hid::State::Inactive,
            }
        );
    }
    for (mode, layer_state) in [
        (LayerMode::Normal, layer::State::Shift),
        (LayerMode::Shift, layer::State::Shift),
        (LayerMode::Latch, layer::State::Latch),
        (LayerMode::Lock, layer::State::Lock),
    ] {
        assert_eq!(
            pressed(ResultType::Layer((
                mode,
                core::iter::once(std::ops::Range { start: 2, end: 2 }).collect()
            )))
            .kll_core_condition(&mut layouts),
            Capability::LayerState {
                state: CapabilityState::Initial,
                loop_condition_index: 0,
                layer: 2,
                layer_state
            }
        );
    }
}

#[test]
fn emits_and_evaluates_layer_transition_guides() {
    use kll_core::{trigger::LayerState, TriggerCondition, TriggerEvent, Vote};

    let source = "S1 : Layer[2];\nLayer[2] : releaseUSBKey(0xE4);\n";
    let mut layers = [crate::parse(source).unwrap().into_struct()];
    let mut layouts = Layouts::from_dir(PathBuf::from("layouts"));
    let data = KllCoreData::new(&mut layers, &mut layouts);
    assert!(
        data.layer_lookup_hash.contains_key(&(0, 1, 1)),
        "{:?}",
        data.layer_lookup_hash
    );

    let condition = TriggerCondition::Layer {
        state: LayerState::ShiftActivate,
        loop_condition_index: 0,
        layer: 2,
    };
    assert!(data
        .layer_lookup_hash
        .contains_key(&(0, u8::from(condition), 2)));
    assert!(matches!(
        condition.evaluate(
            TriggerEvent::Layer {
                state: LayerState::ShiftActivate,
                layer: 2,
                last_state: 0
            },
            &[0]
        ),
        Vote::Positive
    ));
    assert!(matches!(
        condition.evaluate(
            TriggerEvent::Layer {
                state: LayerState::ShiftDeactivate,
                layer: 2,
                last_state: 0
            },
            &[0]
        ),
        Vote::Insufficient
    ));
    assert!(matches!(
        condition.evaluate(
            TriggerEvent::Layer {
                state: LayerState::ShiftActivate,
                layer: 3,
                last_state: 0
            },
            &[0]
        ),
        Vote::Insufficient
    ));
}

#[test]
fn resolves_native_default_and_partial_bindings() {
    use crate::emitters::kllcore::{resolve_layers, LayerError};

    let parse = |text| crate::parse(text).unwrap().into_struct();
    let base = parse("S1 : U\"A\";\nS2 : U\"B\";\n");
    let default = parse("U\"A\" : U\"C\";\n");
    let partial = parse("U\"B\" : U\"D\";\n");
    let mut layers = resolve_layers(&base, &default, &[partial]).unwrap();
    let mut layouts = Layouts::from_dir(PathBuf::from("layouts"));
    let data = KllCoreData::new(&mut layers, &mut layouts);
    assert!(data.layer_lookup_hash.contains_key(&(0, 1, 1)));
    assert!(data.layer_lookup_hash.contains_key(&(0, 1, 2)));
    assert!(!data.layer_lookup_hash.contains_key(&(1, 1, 1)));
    assert!(data.layer_lookup_hash.contains_key(&(1, 1, 2)));
    use crate::types::{Key, ResultType};
    assert!(layers[0]
        .result_lists()
        .flat_map(|results| results.iter())
        .any(|action| action.result == ResultType::Output(Key::Usb("C"))));

    let with_overlays = parse("U\"A\" :+ U\"C\";\nU\"A\" :- U\"A\";\n");
    let layers = resolve_layers(&base, &with_overlays, &[]).unwrap();
    assert!(!layers[0]
        .actions()
        .any(|action| action.result == ResultType::Output(Key::Usb("A"))));

    let unsupported = parse("U\"A\" :: U\"D\";\n");
    assert!(matches!(
        resolve_layers(&base, &unsupported, &[]),
        Err(LayerError::UnsupportedBinding(_))
    ));

    let nonexistent = parse("U\"F\" : U\"D\";\n");
    assert!(matches!(
        resolve_layers(&base, &nonexistent, &[]),
        Err(LayerError::UnknownUsbTrigger(name)) if name == "F"
    ));
}

#[test]
fn schedules_shift_chords_in_both_press_orders_and_combined_hid_results() {
    use crate::types::{ResultType, StateType};
    let source = "S12 + S13 : Layer[1];\nS20 : U\"A\" + CONS\"VolumeUp\";\n";
    let mut layers = [crate::parse(source).unwrap().into_struct()];
    let mut layouts = Layouts::from_dir(PathBuf::from("layouts"));
    let data = KllCoreData::new(&mut layers, &mut layouts);
    for code in [12, 13] {
        // Three press permutations plus the independent release action.
        assert_eq!(data.layer_lookup_hash[&(0, 1, code)].len(), 4);
    }
    let combo_actions: Vec<_> = layers[0]
        .keymap
        .iter()
        .filter(|mapping| {
            mapping
                .2
                .iter()
                .all(|action| matches!(action.result, ResultType::Output(_)))
        })
        .collect();
    assert_eq!(combo_actions.len(), 2);
    for (mapping, expected) in combo_actions
        .into_iter()
        .zip([StateType::Press, StateType::Release])
    {
        assert_eq!(mapping.2.iter().count(), 2);
        assert!(mapping
            .2
            .iter()
            .all(|action| action.state.as_ref().unwrap().states[0].kind == expected));
    }
}

#[test]
fn normalizes_hid_aliases_and_emits_storage_commands() {
    use crate::emitters::kllcore::resolve_layers_with_layout;
    use kll_core::{Capability, CapabilityState, StorageOperation};

    let parse = |src| crate::parse(src).unwrap().into_struct();
    let base = parse("S82 : U\"P1\";\nS1 : U\"F10\";\n");
    let partial = parse("U\"Keypad 1\" : U\"LANG1\";\nU\"F10\" : storage_control(2);\n");
    let mut layouts = Layouts::from_dir(PathBuf::from("layouts"));
    let layout = layouts.get_layout("base/base.json");
    let mut layers =
        resolve_layers_with_layout(&base, &Default::default(), &[partial], &layout).unwrap();
    let data = KllCoreData::new(&mut layers, &mut layouts);
    assert!(data.layer_lookup_hash.contains_key(&(1, 1, 82)));
    assert!(data.layer_lookup_hash.contains_key(&(1, 1, 1)));
    assert!(data.trigger_result_hash.keys().any(|(_, results)| {
        results.0.iter().flatten().any(|action| {
            *action
                == Capability::StorageControl {
                    state: CapabilityState::Initial,
                    loop_condition_index: 0,
                    operation: StorageOperation::Defaults,
                }
        })
    }));
}

#[test]
fn translates_legacy_lighting_controls() {
    use kll_core::pixel::{AnimationControl, GammaControl, LedControl};
    use kll_core::Capability;

    let mut layouts = Layouts::from_dir(PathBuf::from("layouts"));
    let parsed = crate::parse(
        "S1 : ledControl(3,255) + animation_control(4) + gamma(2) + ledControl(1,1);\n",
    )
    .unwrap();
    let mut layer = parsed.into_struct();
    layer.generate_state_scheduling();
    let mut actions = layer.keymap[0]
        .2
        .iter()
        .map(|action| action.kll_core_condition(&mut layouts));
    assert!(matches!(
        actions.next(),
        Some(Capability::PixelLedControl {
            mode: LedControl::DisableLeds,
            amount: 255,
            ..
        })
    ));
    assert!(matches!(
        actions.next(),
        Some(Capability::PixelAnimationControl {
            mode: AnimationControl::Reset,
            ..
        })
    ));
    assert!(matches!(
        actions.next(),
        Some(Capability::PixelGammaControl {
            mode: GammaControl::Toggle,
            ..
        })
    ));
    assert!(matches!(
        actions.next(),
        Some(Capability::PixelLedControl {
            mode: LedControl::BrightnessIncrease,
            amount: 1,
            ..
        })
    ));
}

#[test]
fn emits_and_votes_on_factory_rotation_positions() {
    use kll_core::{Capability, CapabilityState, TriggerCondition, TriggerEvent, Vote};

    let source = "S1 : rotate(6, 1);\nT[21,6](4) : ledControl(1,15);\n";
    let mut layer = crate::parse(source).unwrap().into_struct();
    let mut layouts = Layouts::from_dir(PathBuf::from("layouts"));
    let data = KllCoreData::new(core::slice::from_mut(&mut layer), &mut layouts);
    let rotation = TriggerCondition::Rotation {
        index: 6,
        position: 4,
        loop_condition_index: 0,
    };
    assert_eq!(data.layer_lookup_hash[&(0, u8::from(rotation), 6)].len(), 1);
    assert!(data.trigger_result_hash.keys().any(|(_, results)| {
        results.0.iter().flatten().any(|action| {
            *action
                == Capability::Rotate {
                    state: CapabilityState::Initial,
                    loop_condition_index: 0,
                    index: 6,
                    increment: 1,
                }
        })
    }));
    for (position, matches) in [(3, false), (4, true), (5, false)] {
        let event = TriggerEvent::Rotation {
            index: 6,
            position,
            last_state: 0,
        };
        assert_eq!(
            matches!(rotation.evaluate(event, &[0]), Vote::Positive),
            matches
        );
    }
}

#[test]
fn lowers_recursive_thresholds_and_deduplicates_rounded_scan_times() {
    use kll_core::{trigger::Phro, TriggerCondition, TriggerEvent, Vote};
    let source = "KLLScanTickUs = 10000;\nKLLAnalogFullScale = 2048;\nThreshold = BaseThreshold;\nBaseThreshold = 80;\nDelay = 33ms;\nS1(Threshold) : U\"A\"(P:Delay);\nS2(H:40ms) : U\"B\"(P:33ms);\nS3(P:1us) : U\"C\"(P);\n";
    let mut layers = [KllFile::from_str(source).unwrap().into_struct()];
    let mut layouts = Layouts::from_dir(PathBuf::from("layouts"));
    let data = KllCoreData::try_new(&mut layers, &mut layouts).unwrap();
    assert_eq!(&data.loop_condition_lookup, &[0, 4, 1]);
    let lookup = kll_core::layout::LayerLookup::<8>::new(
        &data.raw_layer_lookup,
        &data.trigger_guides,
        &data.result_guides,
        &data.trigger_result_map,
        &data.loop_condition_lookup,
    );
    let mut runtime = kll_core::layout::LayerState::<8, 8, 2, 2, 8, 8, 8>::new(lookup, 0);
    runtime
        .process_trigger::<8>(TriggerEvent::AnalogDistance {
            index: 1,
            val: 1638,
        })
        .unwrap();
    assert!(runtime.finalize_triggers::<8>().is_empty());
    runtime
        .process_trigger::<8>(TriggerEvent::AnalogDistance {
            index: 1,
            val: 1639,
        })
        .unwrap();
    for _ in 0..4 {
        assert!(runtime.finalize_triggers::<8>().is_empty());
        runtime.increment_time();
    }
    assert_eq!(
        runtime.finalize_triggers::<8>().as_slice(),
        &[kll_core::CapabilityRun::HidKeyboard {
            state: kll_core::CapabilityEvent::Initial,
            id: kll_core::kll_hid::Keyboard::A,
        }]
    );
    let condition = TriggerCondition::Switch {
        state: Phro::Hold,
        index: 2,
        loop_condition_index: 1,
    };
    let hold = |last_state| TriggerEvent::Switch {
        state: Phro::Hold,
        index: 2,
        last_state,
    };
    assert!(matches!(
        condition.evaluate(hold(3), &data.loop_condition_lookup),
        Vote::Insufficient
    ));
    assert!(matches!(
        condition.evaluate(hold(4), &data.loop_condition_lookup),
        Vote::Positive
    ));
}

#[test]
fn rejects_cyclic_or_missing_schedule_variables_and_unconfigured_durations() {
    let mut layouts = Layouts::from_dir(PathBuf::from("layouts"));
    for (source, expected) in [
        (
            "Alpha = Beta;\nBeta = Alpha;\nS1(Alpha) : U\"A\"(P);\n",
            "cyclic",
        ),
        ("S1(Missing) : U\"A\"(P);\n", "unknown"),
        ("S1(P:33ms) : U\"A\"(P);\n", "KLLScanTickUs"),
    ] {
        let mut layers = [KllFile::from_str(source).unwrap().into_struct()];
        let error = KllCoreData::try_new(&mut layers, &mut layouts).unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
    }
}

#[test]
fn delayed_result_combos_start_on_separate_scans_across_counter_wrap() {
    use kll_core::{
        kll_hid::Keyboard, trigger::Phro, CapabilityEvent, CapabilityRun, TriggerEvent,
    };
    let source = "S1(P) : U\"A\"(P), U\"B\"(P:1);\n";
    let mut layers = [KllFile::from_str(source).unwrap().into_struct()];
    let mut layouts = Layouts::from_dir(PathBuf::from("layouts"));
    let data = KllCoreData::try_new(&mut layers, &mut layouts).unwrap();
    let lookup = kll_core::layout::LayerLookup::<8>::new(
        &data.raw_layer_lookup,
        &data.trigger_guides,
        &data.result_guides,
        &data.trigger_result_map,
        &data.loop_condition_lookup,
    );
    let mut runtime = kll_core::layout::LayerState::<8, 8, 2, 2, 8, 8, 8>::new(lookup, u32::MAX);
    runtime
        .process_trigger::<8>(TriggerEvent::Switch {
            index: 1,
            state: Phro::Press,
            last_state: 0,
        })
        .unwrap();
    let pressed = |id| CapabilityRun::HidKeyboard {
        state: CapabilityEvent::Initial,
        id,
    };
    assert_eq!(
        runtime.finalize_triggers::<8>().as_slice(),
        &[pressed(Keyboard::A)]
    );
    assert!(runtime.finalize_triggers::<8>().is_empty());
    runtime.increment_time();
    assert!(runtime.finalize_triggers::<8>().is_empty());
    runtime.increment_time();
    assert_eq!(
        runtime.finalize_triggers::<8>().as_slice(),
        &[pressed(Keyboard::B)]
    );
}

#[test]
fn compiles_and_runs_hid_led_edges_and_host_state_qualifiers() {
    use kll_core::trigger::{Aodo, Phro};
    use kll_core::{kll_hid::Keyboard, CapabilityEvent, CapabilityRun, TriggerEvent};

    let source = r#"
I"CapsLock" : U"A";
I[2](D) : U"B"(P);
S7 + I["NumLock"](On) : U"C";
S7 + I1(Off) : U"D";
"#;
    let mut layers = [KllFile::from_str(source).unwrap().into_struct()];
    let mut layouts = Layouts::from_dir(PathBuf::from("layouts"));
    let data = KllCoreData::try_new(&mut layers, &mut layouts).unwrap();
    let lookup = kll_core::layout::LayerLookup::<16>::new(
        &data.raw_layer_lookup,
        &data.trigger_guides,
        &data.result_guides,
        &data.trigger_result_map,
        &data.loop_condition_lookup,
    );
    let mut runtime = kll_core::layout::LayerState::<16, 16, 2, 2, 16, 16, 16>::new(lookup, 0);
    let led = |index, state| TriggerEvent::HidLed {
        index,
        state,
        last_state: 0,
    };
    let key = TriggerEvent::Switch {
        index: 7,
        state: Phro::Press,
        last_state: 0,
    };
    let pressed = |id| CapabilityRun::HidKeyboard {
        id,
        state: CapabilityEvent::Initial,
    };
    let released = |id| CapabilityRun::HidKeyboard {
        id,
        state: CapabilityEvent::Last,
    };

    for (event, expected) in [
        (led(3, Aodo::Activate), None),
        (led(2, Aodo::Activate), Some(Keyboard::A)),
        (led(2, Aodo::Deactivate), Some(Keyboard::B)),
        (key, Some(Keyboard::D)),
        (led(1, Aodo::Activate), None),
        (key, Some(Keyboard::C)),
        (led(1, Aodo::Deactivate), None),
        (key, Some(Keyboard::D)),
    ] {
        runtime.process_trigger::<16>(event).unwrap();
        let actions = runtime.finalize_triggers::<16>();
        assert_eq!(actions.as_slice(), expected.map(pressed).as_slice());
        runtime.increment_time();
        // Only the explicitly scheduled B press omits the automatic release.
        let release = expected.filter(|id| *id != Keyboard::B).map(released);
        assert_eq!(
            runtime.finalize_triggers::<16>().as_slice(),
            release.as_slice()
        );
        runtime.increment_time();
    }
}

#[test]
fn compiles_and_runs_named_animation_notifications_with_stable_indices() {
    use kll_core::trigger::Dro;
    use kll_core::{kll_hid::Keyboard, CapabilityEvent, CapabilityRun, TriggerEvent};

    let source = r#"
A[Wave] <= start;
A[First] <= loop;
A[Wave](D) : U"A"(P);
A"Wave"(R:2) : U"B"(P);
A[First] : U"C"(P);
"#;
    let mut layers = [KllFile::from_str(source).unwrap().into_struct()];
    let mut layouts = Layouts::from_dir(PathBuf::from("layouts"));
    let data = KllCoreData::try_new(&mut layers, &mut layouts).unwrap();
    assert_eq!(data.animation_names, ["First", "Wave"]);
    let lookup = kll_core::layout::LayerLookup::<16>::new(
        &data.raw_layer_lookup,
        &data.trigger_guides,
        &data.result_guides,
        &data.trigger_result_map,
        &data.loop_condition_lookup,
    );
    let mut runtime = kll_core::layout::LayerState::<16, 16, 2, 2, 16, 2, 16>::new(lookup, 0);
    for (index, state, last_state, expected) in [
        (1, Dro::Off, 4, None),
        (1, Dro::Repeat, 1, None),
        (1, Dro::Repeat, 2, Some(Keyboard::B)),
        (1, Dro::Done, 0, Some(Keyboard::A)),
        (0, Dro::Off, 0, None),
        (0, Dro::Done, 0, Some(Keyboard::C)),
        (0, Dro::Repeat, 0, Some(Keyboard::C)),
        (2, Dro::Done, 0, None),
    ] {
        runtime
            .process_trigger::<16>(TriggerEvent::Animation {
                index,
                state,
                last_state,
            })
            .unwrap();
        assert_eq!(
            runtime.finalize_triggers::<16>().as_slice(),
            expected
                .map(|id| CapabilityRun::HidKeyboard {
                    state: CapabilityEvent::Initial,
                    id
                })
                .as_slice()
        );
        runtime.increment_time();
    }
}

#[test]
fn rejects_invalid_hid_led_and_animation_triggers() {
    let mut layouts = Layouts::from_dir(PathBuf::from("layouts"));
    for (source, expected) in [
        ("I\"Unknown\" : U\"A\";\n", "unknown HID LED"),
        ("I256 : U\"A\";\n", "8-bit usage ID"),
        ("I2(Off) : U\"A\";\n", "require another trigger"),
        ("S1 + I2(On:3) : U\"A\";\n", "do not accept a duration"),
        ("I2(R) : U\"A\";\n", "HID LED states"),
        ("A[Missing](D) : U\"A\";\n", "unknown animation"),
        (
            "A[Wave] <= start;\nA[Wave](A) : U\"A\";\n",
            "animation states",
        ),
    ] {
        let mut layers = [KllFile::from_str(source).unwrap().into_struct()];
        let error = KllCoreData::try_new(&mut layers, &mut layouts).unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
    }
}

#[test]
fn native_overlay_replaces_named_indicator_with_its_numeric_usage() {
    let base = KllFile::from_str("I\"CapsLock\" : U\"A\";\n")
        .unwrap()
        .into_struct();
    let overlay = KllFile::from_str("I2 : U\"B\";\n").unwrap().into_struct();
    let mut layouts = Layouts::from_dir(PathBuf::from("layouts"));
    let layout = layouts.get_layout("base/base.json");
    let layers = super::resolve_layers_with_layout(&base, &overlay, &[], &layout).unwrap();
    assert_eq!(layers[0].keymap.len(), 1);
    assert_eq!(layers[0].keymap[0].2, overlay.keymap[0].2);
}

#[test]
fn depth_edges_run_independent_balanced_actions() {
    use kll_core::{kll_hid::Keyboard, CapabilityEvent, CapabilityRun, TriggerEvent};
    let source = r#"
KLLAnalogFullScale = 4000;
Shallow = 30;
S1(DepthPress:Shallow) : U"A";
S1(DepthPress:75) : U"B";
S1(DepthRelease:75) : U"C";
"#;
    let mut layers = [KllFile::from_str(source).unwrap().into_struct()];
    let mut layouts = Layouts::from_dir(PathBuf::from("layouts"));
    let data = KllCoreData::try_new(&mut layers, &mut layouts).unwrap();
    let lookup = kll_core::layout::LayerLookup::<8>::new(
        &data.raw_layer_lookup,
        &data.trigger_guides,
        &data.result_guides,
        &data.trigger_result_map,
        &data.loop_condition_lookup,
    );
    let mut runtime = kll_core::layout::LayerState::<8, 8, 2, 2, 8, 8, 8>::new(lookup, 0);
    let mut step = |event| {
        if let Some(event) = event {
            runtime.process_trigger::<8>(event).unwrap();
        }
        let actions = runtime.finalize_triggers::<8>();
        runtime.increment_time();
        actions
    };
    let motion = |previous, val| {
        Some(TriggerEvent::AnalogDistanceMotion {
            index: 1,
            previous,
            val,
        })
    };
    for (previous, val, expected) in [
        (0, 1199, None),
        (1199, 1200, Some(Keyboard::A)),
        (1200, 1800, None),
        (1800, 3000, Some(Keyboard::B)),
        (3000, 3600, None),
        (3600, 3000, None),
        (3000, 2999, Some(Keyboard::C)),
        (2999, 0, None),
    ] {
        let result = step(motion(previous, val));
        if let Some(id) = expected {
            assert_eq!(
                result.as_slice(),
                &[CapabilityRun::HidKeyboard {
                    state: CapabilityEvent::Initial,
                    id
                }]
            );
            assert_eq!(
                step(None).as_slice(),
                &[CapabilityRun::HidKeyboard {
                    state: CapabilityEvent::Last,
                    id
                }]
            );
        } else {
            assert!(result.is_empty(), "{result:?}");
        }
    }
    assert!(step(Some(TriggerEvent::AnalogDistance {
        index: 1,
        val: 4000
    }))
    .is_empty());
}

#[test]
fn rejects_invalid_depth_edges() {
    for source in [
        "S1(DepthPress:0) : U\"A\";\n",
        "S1(DepthPress:101) : U\"A\";\n",
        "S1(DepthRelease:10ms) : U\"A\";\n",
        "S1(DepthRelease) : U\"A\";\n",
        "S1(P) : U\"A\"(DepthPress:30);\n",
    ] {
        let mut layers = [KllFile::from_str(source).unwrap().into_struct()];
        let mut layouts = Layouts::from_dir(PathBuf::from("layouts"));
        assert!(
            KllCoreData::try_new(&mut layers, &mut layouts).is_err(),
            "{source}"
        );
    }
}

#[test]
fn explicit_combo_checks_unpressed_key_from_scan_snapshot() {
    use kll_core::{
        kll_hid::Keyboard, layout::TriggerEventIterator, trigger::Phro, CapabilityEvent,
        CapabilityRun, TriggerEvent,
    };
    let source = "S1 + S2(O) : U\"A\";\n";
    let mut layers = [KllFile::from_str(source).unwrap().into_struct()];
    let mut layouts = Layouts::from_dir(PathBuf::from("layouts"));
    let data = KllCoreData::try_new(&mut layers, &mut layouts).unwrap();
    for (qualifier, fires) in [(Phro::Off, true), (Phro::Hold, false)] {
        let lookup = kll_core::layout::LayerLookup::<8>::new(
            &data.raw_layer_lookup,
            &data.trigger_guides,
            &data.result_guides,
            &data.trigger_result_map,
            &data.loop_condition_lookup,
        );
        let mut runtime = kll_core::layout::LayerState::<8, 8, 2, 2, 8, 8, 8>::new(lookup, 0);
        runtime
            .process_trigger::<8>(TriggerEvent::Switch {
                index: 1,
                state: Phro::Press,
                last_state: 0,
            })
            .unwrap();
        let mut actions = Vec::new();
        runtime.finish_scan::<8, 1>(
            &|index| {
                assert_eq!(index, 2);
                TriggerEventIterator::new(
                    core::iter::once(TriggerEvent::Switch {
                        index: 2,
                        state: qualifier,
                        last_state: 4,
                    })
                    .collect(),
                )
            },
            |action, _| {
                actions.push(action);
                false
            },
        );
        assert_eq!(
            actions,
            if fires {
                vec![CapabilityRun::HidKeyboard {
                    state: CapabilityEvent::Initial,
                    id: Keyboard::A,
                }]
            } else {
                vec![]
            }
        );
    }
}

#[test]
fn completed_press_selects_the_matching_intent_band() {
    use kll_core::{kll_hid::Keyboard, CapabilityEvent, CapabilityRun, TriggerEvent};
    let source = r#"
KLLAnalogFullScale = 4000;
S1(DepthIntentAtLeast:30) + S1(DepthIntentBelow:75) : U"F13";
S1(DepthIntentAtLeast:75) : U"F14";
"#;
    let mut layers = [KllFile::from_str(source).unwrap().into_struct()];
    let mut layouts = Layouts::from_dir(PathBuf::from("layouts"));
    let data = KllCoreData::try_new(&mut layers, &mut layouts).unwrap();
    let lookup = kll_core::layout::LayerLookup::<8>::new(
        &data.raw_layer_lookup,
        &data.trigger_guides,
        &data.result_guides,
        &data.trigger_result_map,
        &data.loop_condition_lookup,
    );
    let mut runtime = kll_core::layout::LayerState::<8, 8, 2, 2, 8, 8, 8>::new(lookup, 0);
    runtime
        .process_trigger::<8>(TriggerEvent::AnalogDistanceMotion {
            index: 1,
            previous: 0,
            val: 4000,
        })
        .unwrap();
    assert!(runtime.finalize_triggers::<8>().is_empty());
    for (peak, key) in [
        (1199, None),
        (1200, Some(Keyboard::F13)),
        (2999, Some(Keyboard::F13)),
        (3000, Some(Keyboard::F14)),
        (4000, Some(Keyboard::F14)),
    ] {
        runtime
            .process_trigger::<8>(TriggerEvent::AnalogIntent { index: 1, peak })
            .unwrap();
        let result = runtime.finalize_triggers::<8>();
        runtime.increment_time();
        if let Some(id) = key {
            assert_eq!(
                result.as_slice(),
                &[CapabilityRun::HidKeyboard {
                    state: CapabilityEvent::Initial,
                    id
                }]
            );
            assert_eq!(
                runtime.finalize_triggers::<8>().as_slice(),
                &[CapabilityRun::HidKeyboard {
                    state: CapabilityEvent::Last,
                    id
                }]
            );
        } else {
            assert!(result.is_empty(), "{result:?}");
        }
        runtime.increment_time();
    }
}

#[test]
fn repeated_keypad_sequence_runs_once_and_balances_each_tap() {
    use kll_core::{
        kll_hid::Keyboard, trigger::Phro, CapabilityEvent, CapabilityRun, TriggerEvent,
    };

    let source = r#"
S1 : U"P0", U"P1", U"P3", U"P3";
S2 : U"RShift";
S3 : U"A"(P), U"A"(R);
"#;
    let mut layers = [KllFile::from_str(source).unwrap().into_struct()];
    let mut layouts = Layouts::from_dir(PathBuf::from("layouts"));
    let data = KllCoreData::try_new(&mut layers, &mut layouts).unwrap();
    let lookup = kll_core::layout::LayerLookup::<8>::new(
        &data.raw_layer_lookup,
        &data.trigger_guides,
        &data.result_guides,
        &data.trigger_result_map,
        &data.loop_condition_lookup,
    );
    let mut runtime = kll_core::layout::LayerState::<8, 8, 2, 2, 8, 8, 8>::new(lookup, 0);
    let event = |index, state| TriggerEvent::Switch {
        index,
        state,
        last_state: 0,
    };
    let key = |id, state| CapabilityRun::HidKeyboard { state, id };
    runtime.process_trigger::<8>(event(2, Phro::Press)).unwrap();
    assert_eq!(
        runtime.finalize_triggers::<8>().as_slice(),
        &[key(Keyboard::RightShift, CapabilityEvent::Initial)]
    );
    runtime.increment_time();
    runtime.process_trigger::<8>(event(1, Phro::Press)).unwrap();
    let mut taps = Vec::new();
    for scan in 0..10 {
        if scan == 1 {
            runtime
                .process_trigger::<8>(event(1, Phro::Release))
                .unwrap();
        }
        taps.extend(runtime.finalize_triggers::<8>());
        runtime.increment_time();
    }
    let expected: Vec<_> = [
        Keyboard::Keypad0,
        Keyboard::Keypad1,
        Keyboard::Keypad3,
        Keyboard::Keypad3,
    ]
    .into_iter()
    .flat_map(|id| {
        [
            key(id, CapabilityEvent::Initial),
            key(id, CapabilityEvent::Last),
        ]
    })
    .collect();
    assert_eq!(taps, expected);
    runtime.process_trigger::<8>(event(3, Phro::Press)).unwrap();
    assert_eq!(
        runtime.finalize_triggers::<8>().as_slice(),
        &[key(Keyboard::A, CapabilityEvent::Initial)]
    );
    runtime.increment_time();
    runtime
        .process_trigger::<8>(event(3, Phro::Release))
        .unwrap();
    assert_eq!(
        runtime.finalize_triggers::<8>().as_slice(),
        &[key(Keyboard::A, CapabilityEvent::Last)]
    );
    runtime.increment_time();
    assert!(runtime.finalize_triggers::<8>().is_empty());
    runtime
        .process_trigger::<8>(event(2, Phro::Release))
        .unwrap();
    assert_eq!(
        runtime.finalize_triggers::<8>().as_slice(),
        &[key(Keyboard::RightShift, CapabilityEvent::Last)]
    );
}
