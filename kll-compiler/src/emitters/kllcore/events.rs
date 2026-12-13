use crate::types::{Action, Key, Mapping, ResultType, State, StateMap, StateType, TriggerType};
use crate::KllState;
use layouts_rs::Layout;
use std::io;

pub(super) fn resolve_animations<'a>(layers: &[KllState<'a>]) -> io::Result<Vec<&'a str>> {
    let mut names: Vec<_> = layers
        .iter()
        .flat_map(|layer| layer.animations.keys().copied())
        .collect();
    names.sort_unstable();
    names.dedup();
    if names.len() > usize::from(u16::MAX) + 1 {
        return Err(invalid("too many animations for the 16-bit event index"));
    }
    Ok(names)
}

pub(super) fn resolve_indicator<'a>(layout: &Layout, name: &str) -> io::Result<TriggerType<'a>> {
    let usage = layout
        .from_hid_led
        .get(name)
        .ok_or_else(|| invalid(format!("unknown HID LED indicator {name:?}")))?;
    let index = usage
        .strip_prefix("0x")
        .map_or_else(
            || usage.parse::<u8>(),
            |digits| u8::from_str_radix(digits, 16),
        )
        .map_err(|_| invalid(format!("invalid HID LED index {usage}")))?;
    let index = usize::from(index);
    Ok(TriggerType::Indicator(
        std::iter::once(index..index).collect(),
    ))
}

pub(super) fn prepare_keyboard_sequences(layer: &mut KllState<'_>) {
    for mapping in &mut layer.keymap {
        let has_keyboard = mapping.2 .0.iter().flatten().any(|action| {
            matches!(
                action.result,
                ResultType::Output(Key::Usb(_) | Key::Char(_))
            )
        });
        if mapping.2 .0.len() <= 1 || !has_keyboard {
            continue;
        }
        for trigger in mapping.0 .0.iter_mut().flatten() {
            if matches!(trigger.trigger, TriggerType::Key(_)) {
                trigger
                    .state
                    .get_or_insert_with(|| explicit(StateType::Press));
            }
        }
        schedule_actions(mapping);
    }
}

pub(super) fn prepare(
    layer: &mut KllState<'_>,
    layout: &Layout,
    animations: &[&str],
) -> io::Result<()> {
    for mapping in &mut layer.keymap {
        let mut has_event = false;
        for trigger in mapping.0 .0.iter_mut().flatten() {
            has_event |= trigger
                .state
                .iter()
                .flat_map(|states| &states.states)
                .any(|state| {
                    matches!(
                        state.kind,
                        StateType::DepthPress
                            | StateType::DepthRelease
                            | StateType::DepthIntentAtLeast
                            | StateType::DepthIntentBelow
                    )
                });
            has_event |= matches!(trigger.trigger, TriggerType::Key(_))
                && trigger
                    .state
                    .iter()
                    .flat_map(|states| &states.states)
                    .any(|state| matches!(state.kind, StateType::Unpressed | StateType::Off));
            let kind = match &trigger.trigger {
                TriggerType::NamedIndicator(name) => {
                    trigger.trigger = resolve_indicator(layout, name)?;
                    StateType::Activate
                }
                TriggerType::Indicator(indices) => {
                    if !matches!(indices.as_slice(), [index] if index.start == index.end && u8::try_from(index.start).is_ok())
                    {
                        return Err(invalid("HID LED triggers require one 8-bit usage ID"));
                    }
                    StateType::Activate
                }
                TriggerType::Animation(name) => {
                    let index = animations
                        .binary_search(name)
                        .map_err(|_| invalid(format!("unknown animation {name:?}")))?;
                    trigger.trigger = TriggerType::AnimationIndex(index as u16);
                    StateType::AnimationDoneOrRepeat
                }
                _ => continue,
            };
            has_event = true;
            trigger.state.get_or_insert_with(|| explicit(kind));
        }
        if has_event {
            for trigger in mapping.0 .0.iter_mut().flatten() {
                trigger
                    .state
                    .get_or_insert_with(|| explicit(StateType::Press));
            }
            schedule_actions(mapping);
        }
    }
    Ok(())
}

pub(super) fn validate(layer: &KllState<'_>) -> io::Result<()> {
    for mapping in &layer.keymap {
        for combo in &mapping.0 .0 {
            if combo.iter().all(|trigger| {
                matches!(trigger.trigger, TriggerType::Key(_))
                    && matches!(
                        trigger
                            .state
                            .as_ref()
                            .map(|states| states.states.as_slice()),
                        Some([State {
                            kind: StateType::Unpressed | StateType::Off,
                            ..
                        }])
                    )
            }) {
                return Err(invalid(
                    "an unpressed-key qualifier requires a triggering event in the same combo",
                ));
            }
            let mut maintained = 0;
            for trigger in combo {
                let kind = match trigger.trigger {
                    TriggerType::Indicator(_) | TriggerType::AnimationIndex(_) => {
                        let Some([state]) = trigger.state.as_ref().map(|map| map.states.as_slice())
                        else {
                            return Err(invalid(
                                "each HID LED or animation trigger requires one state",
                            ));
                        };
                        state
                    }
                    _ => continue,
                };
                match trigger.trigger {
                    TriggerType::Indicator(_) => match kind.kind.hid_led() {
                        Some(kll_core::trigger::Aodo::On | kll_core::trigger::Aodo::Off) => {
                            if kind.time.is_some() {
                                return Err(invalid(
                                    "HID LED On/Off qualifiers do not accept a duration",
                                ));
                            }
                            maintained += 1;
                        }
                        Some(_) => {}
                        None => return Err(invalid("HID LED states are A, On, D, and Off")),
                    },
                    TriggerType::AnimationIndex(_) if kind.kind.animation().is_none() => {
                        return Err(invalid("animation states are D (done) and R (repeat)"));
                    }
                    _ => {}
                }
            }
            if maintained != 0 && maintained == combo.len() {
                return Err(invalid(
                    "HID LED On/Off qualifiers require another trigger in the same combo",
                ));
            }
        }
    }
    Ok(())
}

fn explicit(kind: StateType) -> StateMap {
    StateMap::new(vec![State { kind, time: None }])
}

fn schedule_actions(mapping: &mut Mapping<'_>) {
    let mut combos = Vec::new();
    for mut combo in core::mem::take(&mut mapping.2 .0) {
        let mut releases = Vec::new();
        for action in &mut combo {
            if action.state.is_some() {
                continue;
            }
            // Balance implicit HID output in the next scan for independent
            // host, animation and depth events.
            if matches!(
                action.result,
                ResultType::Output(Key::Usb(_) | Key::Char(_) | Key::Consumer(_) | Key::System(_))
            ) {
                releases.push(Action {
                    result: action.result.clone(),
                    state: Some(explicit(StateType::Release)),
                });
            }
            action.state = Some(explicit(StateType::Press));
        }
        combos.push(combo);
        if !releases.is_empty() {
            combos.push(releases);
        }
    }
    mapping.2 .0 = combos;
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}
