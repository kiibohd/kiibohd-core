// Copyright 2021-2022 Jacob Alexander
//
// Licensed under the Apache License, Version 2.0, <LICENSE-APACHE or
// http://apache.org/licenses/LICENSE-2.0> or the MIT license <LICENSE-MIT or
// http://opensource.org/licenses/MIT>, at your option. This file may not be
// copied, modified, or distributed except according to those terms.

mod pixelmap;

use crate::types::{
    Key, Mapping, ResultCapabilitiesList, TriggerConditionList, TriggerList, TriggerMode,
    TriggerType,
};
use crate::{KllGroups, KllState};
use layouts_rs::Layouts;
use log::*;
use object_merge::Merge;
use std::collections::{hash_map::Entry, HashMap, HashSet};
use std::fs::File;
use std::io::prelude::*;
use std::path::Path;

mod events;
mod schedule;
mod test;

/// Key: (trigger_condition_guide, result_capability_guide)
/// Value: (trigger_pos, result_pos, trigger_result_map pos)
type TriggerResultHash =
    HashMap<(TriggerConditionList, ResultCapabilitiesList), (usize, usize, usize)>;

#[allow(dead_code)]
#[derive(Debug)]
pub struct KllCoreData<'a> {
    layers: Vec<KllState<'a>>,
    pub trigger_hash: HashMap<Vec<u8>, usize>,
    pub result_hash: HashMap<Vec<u8>, usize>,
    pub trigger_result_hash: TriggerResultHash,
    pub layer_lookup_hash: HashMap<(u8, u8, u16), Vec<u16>>,
    pub trigger_guides: Vec<u8>,
    pub result_guides: Vec<u8>,
    pub trigger_result_map: Vec<u16>,
    pub raw_layer_lookup: Vec<u8>,
    pub loop_condition_lookup: Vec<u32>,
    pub animation_names: Vec<&'a str>,
}

impl<'a> KllCoreData<'a> {
    /// Given KllState layers, generate datastructures for kll-core
    pub fn new(layers: &mut [KllState<'a>], layouts: &mut Layouts) -> Self {
        Self::try_new(layers, layouts).expect("compile KLL layer tables")
    }

    pub fn try_new(layers: &mut [KllState<'a>], layouts: &mut Layouts) -> std::io::Result<Self> {
        let mut tick_table = schedule::TickTable::new(layers.first())?;
        let animation_names = events::resolve_animations(layers)?;
        let has_named_led = layers.iter().any(|layer| {
            layer
                .triggers()
                .any(|trigger| matches!(trigger.trigger, TriggerType::NamedIndicator(_)))
        });
        let led_layout = if has_named_led {
            layouts.get_layout("base/base.json")
        } else {
            layouts_rs::Layout::default()
        };
        // Trigger and Result deduplication hashmaps
        let mut trigger_hash = HashMap::new();
        let mut result_hash = HashMap::new();

        // Trigger:Result mapping hashmap
        let mut trigger_result_hash = HashMap::new();

        // Layer lookup hashmap
        let mut layer_lookup_hash: HashMap<(u8, u8, u16), Vec<u16>> = HashMap::new();

        // Generate trigger and result guides as well as the trigger result mapping
        let mut trigger_guides = Vec::new();
        let mut result_guides = Vec::new();
        let mut trigger_result_map: Vec<u16> = Vec::new();
        let mut raw_layer_lookup: Vec<u8> = Vec::new();

        for (layer_index, layer) in layers.iter_mut().enumerate() {
            // A result sequence is started once and taps its implicit keys.
            events::prepare_keyboard_sequences(layer);
            layer.generate_state_scheduling();
            let mut lowered = layer.clone();
            events::prepare(&mut lowered, &led_layout, &animation_names)?;
            tick_table.lower(&mut lowered)?;
            events::validate(&lowered)?;
            let layer = &lowered;

            for (trigger_list, result_list) in layer.trigger_result_lists() {
                let trigger_guide = trigger_list.kll_core_guide();
                let trigger_condition_guide = trigger_list.kll_core_condition_guide();
                // Determine if trigger guide has already been added
                let trigger_pos = *trigger_hash
                    .entry(trigger_guide.clone())
                    .or_insert_with(|| {
                        let offset = trigger_guides.len();
                        trigger_guides.extend(trigger_guide);
                        offset
                    });

                let result_guide = result_list.kll_core_guide(layouts);
                let result_capability_guide = result_list.kll_core_capability_guide(layouts);
                let result_pos = *result_hash.entry(result_guide.clone()).or_insert_with(|| {
                    let offset = result_guides.len();
                    result_guides.extend(result_guide);
                    offset
                });

                // The layer table points to each deduplicated trigger and result pair.
                if let Entry::Vacant(entry) =
                    trigger_result_hash.entry((trigger_condition_guide, result_capability_guide))
                {
                    entry.insert((trigger_pos, result_pos, trigger_result_map.len()));
                    trigger_result_map.push(trigger_pos as u16);
                    trigger_result_map.push(result_pos as u16);
                }
            }

            // Iterate again to build the necessary layer lookup
            for (trigger_list, result_list) in layer.trigger_result_lists() {
                let trigger_condition_guide = trigger_list.kll_core_condition_guide();
                let result_capability_guide = result_list.kll_core_capability_guide(layouts);

                // Lookup position in trigger:result lookup
                let (_, _, trigger_result_pos) =
                    trigger_result_hash[&(trigger_condition_guide, result_capability_guide)];

                for trigger in trigger_list.iter() {
                    let condition = trigger.kll_core_condition();
                    assert_ne!(
                        condition,
                        kll_core::TriggerCondition::None,
                        "unresolved trigger {}",
                        trigger.trigger
                    );
                    // An On/Off qualifier is sampled when another event
                    // fires; the LED update itself must not dispatch the combo.
                    if matches!(
                        condition,
                        kll_core::TriggerCondition::HidLed {
                            state: kll_core::trigger::Aodo::On | kll_core::trigger::Aodo::Off,
                            ..
                        }
                    ) {
                        continue;
                    }
                    let (index_type, index) = (u8::from(condition), condition.index());
                    let guides = layer_lookup_hash
                        .entry((layer_index as u8, index_type, index))
                        .or_default();
                    let guide = trigger_result_pos as u16;
                    if !guides.contains(&guide) {
                        guides.push(guide);
                    }
                }
            }
        }
        trace!("layer_lookup_hash: {:?}", layer_lookup_hash);

        // After generating the layer lookup hash generate the binary form
        let mut entries: Vec<_> = layer_lookup_hash.iter().collect();
        entries.sort_unstable_by_key(|(key, _)| **key);
        for ((layer, index_type, index), triggers) in entries {
            raw_layer_lookup.push(*layer);
            raw_layer_lookup.push(*index_type);
            raw_layer_lookup.append(&mut Vec::from(index.to_le_bytes()));
            raw_layer_lookup.push(triggers.len().try_into().unwrap());
            trace!("triggers: {:?}", triggers);
            for trigger in triggers {
                raw_layer_lookup.append(&mut Vec::from(trigger.to_le_bytes()));
            }
        }

        Ok(Self {
            layers: layers.to_vec(),
            trigger_hash,
            result_hash,
            trigger_result_hash,
            layer_lookup_hash,
            trigger_guides,
            result_guides,
            trigger_result_map,
            raw_layer_lookup,
            loop_condition_lookup: tick_table.values,
            animation_names,
        })
    }

    /// Generate rust form of kll-core datastructures
    pub fn rust(&self, filepath: &Path) -> std::io::Result<()> {
        let mut file = File::create(filepath)?;

        let mut trigger_guides = String::new();
        for elem in &self.trigger_guides {
            trigger_guides += &format!("{}, ", elem).to_string();
        }
        let mut result_guides = String::new();
        for elem in &self.result_guides {
            result_guides += &format!("{}, ", elem).to_string();
        }
        let mut trigger_result_mapping = String::new();
        for elem in &self.trigger_result_map {
            trigger_result_mapping += &format!("{}, ", elem).to_string();
        }
        let mut raw_layer_lookup = String::new();
        for elem in &self.raw_layer_lookup {
            raw_layer_lookup += &format!("{}, ", elem).to_string();
        }

        pixelmap::write_rust(&mut file, self.layers.first())?;

        file.write_all(
            &format!(
                "
//
// NOTE: This is is a generated file (from kll-compiler), do not modify!
//

/// Trigger Guides
/// Traces sequences of scancodes
pub const TRIGGER_GUIDES: &[u8] = &[{}];

/// Result Guides
/// Traces sequences of capabilities
pub const RESULT_GUIDES: &[u8] = &[{}];

/// Trigger:Result Mapping
pub const TRIGGER_RESULT_MAPPING: &[u16] = &[{}];

/// Raw Layer Lookup Table
pub const LAYER_LOOKUP: &[u8] = &[{}];
",
                trigger_guides, result_guides, trigger_result_mapping, raw_layer_lookup
            )
            .into_bytes(),
        )?;
        writeln!(
            file,
            "/// Scan tick durations used by trigger and result guides."
        )?;
        writeln!(
            file,
            "pub const LOOP_CONDITION_LOOKUP: &[u32] = &{:?};",
            self.loop_condition_lookup
        )?;
        let mut analog_keys: Vec<_> = self
            .layer_lookup_hash
            .keys()
            .filter_map(|&(_, kind, index)| (kind == 3).then_some(index))
            .collect();
        analog_keys.sort_unstable();
        analog_keys.dedup();
        writeln!(file, "/// Scancodes with analog distance bindings.")?;
        writeln!(
            file,
            "pub const ANALOG_DISTANCE_KEYS: &[u16] = &{analog_keys:?};"
        )?;
        writeln!(file, "/// Names in animation trigger event-index order.")?;
        writeln!(
            file,
            "pub const ANIMATION_NAMES: &[&str] = &{:?};",
            self.animation_names
        )?;
        Ok(())
    }

    /// Write the KLLB version 1 layout image.
    ///
    /// The header consists of the magic, version and five (offset, length)
    /// pairs. Each pair is little-endian and counts bytes from the image start.
    pub fn binary(&self, filepath: &Path) -> std::io::Result<()> {
        self.write_binary(File::create(filepath)?)
    }

    pub fn write_binary(&self, mut output: impl Write) -> std::io::Result<()> {
        let mapping: Vec<u8> = self
            .trigger_result_map
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        let timing: Vec<u8> = self
            .loop_condition_lookup
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        let sections = [
            self.trigger_guides.as_slice(),
            self.result_guides.as_slice(),
            mapping.as_slice(),
            self.raw_layer_lookup.as_slice(),
            timing.as_slice(),
        ];
        let mut header = Vec::from(*b"KLLB");
        header.extend(1u32.to_le_bytes());
        let mut offset = 8u32 + 5 * 8;
        let mut offsets = Vec::new();
        for section in sections {
            let padding = (4 - offset % 4) % 4;
            offset = offset
                .checked_add(padding)
                .ok_or_else(|| std::io::Error::other("KLL image exceeds 4 GiB"))?;
            offsets.push(padding as usize);
            let size = u32::try_from(section.len()).map_err(std::io::Error::other)?;
            header.extend(offset.to_le_bytes());
            header.extend(size.to_le_bytes());
            offset = offset
                .checked_add(size)
                .ok_or_else(|| std::io::Error::other("KLL image exceeds 4 GiB"))?;
        }
        output.write_all(&header)?;
        for (section, padding) in sections.into_iter().zip(offsets) {
            output.write_all(&[0; 3][..padding])?;
            output.write_all(section)?;
        }
        Ok(())
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Error {
    ParsingError,
    UnknownError,
}

/// Resolve layout bindings against the physical base map before native emission.
/// Each partial entry is one inherited layer. Unmapped keys remain absent from
/// the partial table so the runtime can fall through to the default layer.
pub fn resolve_layers<'a>(
    base: &KllState<'a>,
    default: &KllState<'a>,
    partials: &[KllState<'a>],
) -> Result<Vec<KllState<'a>>, LayerError> {
    resolve_layers_inner(base, default, partials, None)
}

/// Resolve aliases such as Keypad 1 and P1 through the same HID usage table.
pub fn resolve_layers_with_layout<'a>(
    base: &KllState<'a>,
    default: &KllState<'a>,
    partials: &[KllState<'a>],
    layout: &layouts_rs::Layout,
) -> Result<Vec<KllState<'a>>, LayerError> {
    resolve_layers_inner(base, default, partials, Some(layout))
}

fn resolve_layers_inner<'a>(
    base: &KllState<'a>,
    default: &KllState<'a>,
    partials: &[KllState<'a>],
    layout: Option<&layouts_rs::Layout>,
) -> Result<Vec<KllState<'a>>, LayerError> {
    let scancodes = base.scancode_map();
    let resolve_led = |trigger: &mut crate::Trigger<'a>| -> Result<(), LayerError> {
        if let (Some(layout), TriggerType::NamedIndicator(name)) = (layout, &trigger.trigger) {
            trigger.trigger = events::resolve_indicator(layout, name)
                .map_err(|error| LayerError::InvalidHidLed(error.to_string()))?;
        }
        Ok(())
    };
    let resolve = |triggers: &mut TriggerList<'a>| -> Result<(), LayerError> {
        for trigger in triggers.0.iter_mut().flatten() {
            resolve_led(trigger)?;
            if let TriggerType::Key(Key::Usb(name)) = trigger.trigger {
                let code = if let Some(&code) = scancodes.get(name) {
                    code
                } else {
                    let Some(layout) = layout else {
                        return Err(LayerError::UnknownUsbTrigger(name.to_owned()));
                    };
                    let usage = Key::Usb(name)
                        .value(layout)
                        .ok_or_else(|| LayerError::UnknownUsbTrigger(name.to_owned()))?;
                    let mut candidates = scancodes.iter().filter_map(|(&alias, &code)| {
                        (Key::Usb(alias).value(layout) == Some(usage)).then_some(code)
                    });
                    let code = candidates
                        .next()
                        .ok_or_else(|| LayerError::UnknownUsbTrigger(name.to_owned()))?;
                    if candidates.any(|other| other != code) {
                        return Err(LayerError::AmbiguousUsbTrigger(name.to_owned()));
                    }
                    code
                };
                trigger.trigger = TriggerType::Key(Key::Scancode(code));
            }
        }
        Ok(())
    };

    let mut layers = Vec::with_capacity(1 + partials.len());
    let mut default_layer = base.clone();
    default_layer.merge(default);
    default_layer.keymap = base.keymap.clone();
    for trigger in default_layer
        .keymap
        .iter_mut()
        .flat_map(|mapping| mapping.0 .0.iter_mut().flatten())
    {
        resolve_led(trigger)?;
    }
    overlay(&mut default_layer.keymap, &default.keymap, &resolve)?;
    for partial in partials {
        let mut partial_layer = partial.clone();
        partial_layer.variables = default_layer
            .variables
            .iter()
            .chain(&partial.variables)
            .map(|(&key, value)| (key, value.clone()))
            .collect();
        partial_layer.keymap.clear();
        overlay(&mut partial_layer.keymap, &partial.keymap, &resolve)?;
        layers.push(partial_layer);
    }
    layers.insert(0, default_layer);
    Ok(layers)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayerError {
    UnknownUsbTrigger(String),
    AmbiguousUsbTrigger(String),
    UnsupportedBinding(TriggerMode),
    InvalidHidLed(String),
}

fn overlay<'a>(
    target: &mut Vec<Mapping<'a>>,
    source: &[Mapping<'a>],
    resolve: &impl Fn(&mut TriggerList<'a>) -> Result<(), LayerError>,
) -> Result<(), LayerError> {
    for mapping in source {
        let mut mapping = mapping.clone();
        resolve(&mut mapping.0)?;
        match mapping.1 {
            TriggerMode::Replace => {
                target.retain(|existing| existing.0 != mapping.0);
            }
            TriggerMode::Remove => {
                target.retain(|existing| existing.0 != mapping.0 || existing.2 != mapping.2);
                continue;
            }
            TriggerMode::Add => {}
            unsupported => return Err(LayerError::UnsupportedBinding(unsupported)),
        }
        target.push(mapping);
    }
    Ok(())
}

pub fn verify(_groups: &KllGroups) -> Result<(), Error> {
    Ok(())
}

pub fn write(file: &Path, groups: &KllGroups, layouts: &mut Layouts) {
    // TODO Merge layouts correctly
    let mut layers = groups.base.clone();
    //let layers = &groups.default;

    // Generate kll-core datastructures
    let kdata = KllCoreData::new(&mut layers, layouts);

    // Write rust file
    kdata.rust(file).unwrap();
}

/// Generic test case for KLL files
/// Useful in testing all the possible permutations of the layout.
pub struct KllCoreValidation<'a, const LAYOUT_SIZE: usize> {
    layers: Vec<KllState<'a>>,
    layouts: Layouts,
    lookup: kll_core::layout::LayerLookup<'a, LAYOUT_SIZE>,
}

impl<'a, const LAYOUT_SIZE: usize> KllCoreValidation<'a, LAYOUT_SIZE> {
    pub fn new(kdata: &'a KllCoreData, layers: Vec<KllState<'a>>, layouts: Layouts) -> Self {
        let loop_condition_lookup = &kdata.loop_condition_lookup;

        // Parse trigger_guides to use as all possible kll inputs
        let lookup = kll_core::layout::LayerLookup::<'a, LAYOUT_SIZE>::new(
            &kdata.raw_layer_lookup,
            &kdata.trigger_guides,
            &kdata.result_guides,
            &kdata.trigger_result_map,
            loop_condition_lookup,
        );

        Self {
            layers,
            layouts,
            lookup,
        }
    }

    pub fn validate(&mut self) {
        // Initialize LayerState
        const STATE_SIZE: usize = 256;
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
        >::new(self.lookup.clone(), 0);

        // TODO Need to parameterize this section (make it part of kllcore emitter for general use)
        for (index, layer) in self.layers.iter().enumerate() {
            for mapping in &layer.keymap {
                trace!("Layer: {:?} -> {:?}", index, mapping);

                // Convert triggers to events and process them
                // TODO Handle combos and sequences
                const LSIZE: usize = 4;
                for combo in &mapping.0 .0 {
                    // Convert each Trigger to a TriggerEvent
                    for elem in combo {
                        assert!(
                            elem.state.as_ref().is_none_or(|state| state
                                .states
                                .iter()
                                .all(|item| item.time.is_none())),
                            "time states not handled yet: {elem:?}"
                        );
                        trace!("t elem: {:?}", elem);

                        // Convert to TriggerCondition
                        let cond = elem.kll_core_condition();
                        trace!("t cond: {:?}", cond);

                        // Convert to TriggerEvent
                        let event: kll_core::TriggerEvent = cond.into();
                        trace!("t event: {:?}", event);

                        // Process event
                        let ret = layer_state.process_trigger::<LSIZE>(event);
                        assert!(ret.is_ok(), "Failed to enqueue: {:?} - {:?}", event, ret);
                    }

                    // Handle off state lookups
                    // TODO
                    //layer_state.off_state_lookups()

                    // TODO Increment time for sequences, but only for sequences
                }

                // Convert results to capability runs
                for combo in &mapping.2 .0 {
                    for elem in combo {
                        assert!(
                            elem.state.as_ref().is_none_or(|state| state
                                .states
                                .iter()
                                .all(|item| item.time.is_none())),
                            "time states not handled yet: {elem:?}"
                        );
                    }

                    // Retrieve CapabilityRun results
                    let cap_runs = layer_state.finalize_triggers::<LSIZE>();
                    let mut cap_runs_set: HashSet<kll_core::CapabilityRun> =
                        cap_runs.into_iter().collect();

                    // We need to confirm that the resulting actions
                    // are the same as what was recorded in the ResultGuide
                    // This means we need to handle timing as well.
                    // XXX: Currently make the assumption that all items in a
                    //      combo run at the same time. The kll-compiler should
                    //      group the combos accordingly.
                    for elem in combo {
                        trace!("r elem: {:?}", elem);

                        // Convert to Capability
                        let cap = elem.kll_core_condition(&mut self.layouts);
                        trace!("r cap: {:?}", cap);

                        // Convert to CapabilityRun
                        let cap_run: kll_core::CapabilityRun = cap.into();
                        trace!("r cap_run: {:?}", cap_run);

                        // Attempt to verify by removing from cap_runs_set
                        assert!(
                            cap_runs_set.remove(&cap_run),
                            "Failed to remove {:?}",
                            cap_run
                        );
                    }

                    // Make sure set is empty
                    assert!(
                        cap_runs_set.is_empty(),
                        "Failed to remove all entries: {:?}",
                        cap_runs_set
                    );
                }

                // Next time iteration
                layer_state.increment_time();
            }
        }
    }
}
