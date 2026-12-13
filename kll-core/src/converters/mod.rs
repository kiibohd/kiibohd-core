// Copyright 2021-2022 Jacob Alexander
//
// Licensed under the Apache License, Version 2.0, <LICENSE-APACHE or
// http://apache.org/licenses/LICENSE-2.0> or the MIT license <LICENSE-MIT or
// http://opensource.org/licenses/MIT>, at your option. This file may not be
// copied, modified, or distributed except according to those terms.

mod analog;
mod animation;
mod layer;
mod led;
mod rotation;
mod switch;

mod convert {
    use crate::converters::{analog, animation, layer, led, rotation, switch};
    use crate::{Capability, CapabilityEvent, CapabilityRun, TriggerCondition, TriggerEvent};

    impl From<TriggerEvent> for CapabilityRun {
        fn from(event: TriggerEvent) -> Self {
            match event {
                TriggerEvent::Switch { .. } => switch::convert(event),
                TriggerEvent::Layer { .. } => layer::convert(event),
                TriggerEvent::HidLed { .. } => led::convert(event),
                TriggerEvent::Animation { .. } => animation::convert(event),
                TriggerEvent::Rotation { .. } => rotation::convert(event),
                TriggerEvent::None => CapabilityRun::NoOp {
                    state: CapabilityEvent::None,
                },
                TriggerEvent::AnalogDistance { .. }
                | TriggerEvent::AnalogDistanceMotion { .. }
                | TriggerEvent::AnalogIntent { .. } => analog::convert(event),
                TriggerEvent::AnalogVelocity { .. } => analog::convert(event),
                TriggerEvent::AnalogAcceleration { .. } => analog::convert(event),
                TriggerEvent::AnalogJerk { .. } => analog::convert(event),
                // TriggerEvent::Sleep =>,
                // TriggerEvent::Resume=>,
                // TriggerEvent::Inactive=>,
                // TriggerEvent::Active=>,
                other => {
                    panic!("*** remove once all events are handled ***\n TriggerEvent {:?} not recognised", other)
                }
            }
        }
    }

    /// Convert TriggerEvent into the u8 identifier
    impl From<TriggerEvent> for u8 {
        fn from(event: TriggerEvent) -> Self {
            match event {
                TriggerEvent::None => 0,
                TriggerEvent::Switch { .. } => 1,
                TriggerEvent::HidLed { .. } => 2,
                TriggerEvent::AnalogDistance { .. }
                | TriggerEvent::AnalogDistanceMotion { .. }
                | TriggerEvent::AnalogIntent { .. } => 3,
                TriggerEvent::AnalogVelocity { .. } => 4,
                TriggerEvent::AnalogAcceleration { .. } => 5,
                TriggerEvent::AnalogJerk { .. } => 6,
                TriggerEvent::Layer { .. } => 7,
                TriggerEvent::Animation { .. } => 8,
                TriggerEvent::Sleep { .. } => 9,
                TriggerEvent::Resume { .. } => 10,
                TriggerEvent::Inactive { .. } => 11,
                TriggerEvent::Active { .. } => 12,
                TriggerEvent::Rotation { .. } => 13,
            }
        }
    }

    /// Convert TriggerCondition into the u8 identifier
    impl From<TriggerCondition> for u8 {
        fn from(cond: TriggerCondition) -> Self {
            match cond {
                TriggerCondition::None => 0,
                TriggerCondition::Switch { .. } => 1,
                TriggerCondition::HidLed { .. } => 2,
                TriggerCondition::AnalogDistance { .. } => 3,
                TriggerCondition::AnalogVelocity { .. } => 4,
                TriggerCondition::AnalogAcceleration { .. } => 5,
                TriggerCondition::AnalogJerk { .. } => 6,
                TriggerCondition::Layer { .. } => 7,
                TriggerCondition::Animation { .. } => 8,
                TriggerCondition::Sleep { .. } => 9,
                TriggerCondition::Resume { .. } => 10,
                TriggerCondition::Inactive { .. } => 11,
                TriggerCondition::Active { .. } => 12,
                TriggerCondition::Rotation { .. } => 13,
            }
        }
    }

    /// Convert TriggerCondition to TriggerEvent
    /// Used for mainly for kll validation, events are time index 0
    /// and are assumed to be immediate with no history
    impl From<TriggerCondition> for TriggerEvent {
        fn from(cond: TriggerCondition) -> Self {
            match cond {
                TriggerCondition::None => TriggerEvent::None,
                TriggerCondition::Switch { state, index, .. } => TriggerEvent::Switch {
                    state,
                    index,
                    last_state: 0,
                },
                TriggerCondition::HidLed { state, index, .. } => TriggerEvent::HidLed {
                    state,
                    index,
                    last_state: 0,
                },
                TriggerCondition::AnalogDistance {
                    index,
                    val,
                    reserved,
                } => {
                    use crate::trigger::Depth;
                    match reserved {
                        mode if mode == Depth::Press as u8 => TriggerEvent::AnalogDistanceMotion {
                            index,
                            previous: val.saturating_sub(1),
                            val,
                        },
                        mode if mode == Depth::Release as u8 => {
                            TriggerEvent::AnalogDistanceMotion {
                                index,
                                previous: val,
                                val: val.saturating_sub(1),
                            }
                        }
                        mode if mode == Depth::IntentAtLeast as u8 => {
                            TriggerEvent::AnalogIntent { index, peak: val }
                        }
                        mode if mode == Depth::IntentBelow as u8 => TriggerEvent::AnalogIntent {
                            index,
                            peak: val.saturating_sub(1),
                        },
                        _ => TriggerEvent::AnalogDistance { index, val },
                    }
                }
                TriggerCondition::AnalogVelocity { index, val, .. } => {
                    TriggerEvent::AnalogVelocity { index, val }
                }
                TriggerCondition::AnalogAcceleration { index, val, .. } => {
                    TriggerEvent::AnalogAcceleration { index, val }
                }
                TriggerCondition::AnalogJerk { index, val, .. } => {
                    TriggerEvent::AnalogJerk { index, val }
                }
                TriggerCondition::Layer { state, layer, .. } => TriggerEvent::Layer {
                    state,
                    layer,
                    last_state: 0,
                },
                TriggerCondition::Animation { state, index, .. } => TriggerEvent::Animation {
                    state,
                    index,
                    last_state: 0,
                },
                TriggerCondition::Sleep { state, .. } => TriggerEvent::Sleep {
                    state,
                    last_state: 0,
                },
                TriggerCondition::Resume { state, .. } => TriggerEvent::Resume {
                    state,
                    last_state: 0,
                },
                TriggerCondition::Inactive { state, .. } => TriggerEvent::Inactive {
                    state,
                    last_state: 0,
                },
                TriggerCondition::Active { state, .. } => TriggerEvent::Active {
                    state,
                    last_state: 0,
                },
                TriggerCondition::Rotation {
                    index, position, ..
                } => TriggerEvent::Rotation {
                    index,
                    position,
                    last_state: 0,
                },
            }
        }
    }

    /// Convert Capability to CapabilityRun
    /// Used for mainly for kll validation
    impl From<Capability> for CapabilityRun {
        fn from(cap: Capability) -> Self {
            cap.generate(TriggerEvent::None, &[])
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{CapabilityEvent, CapabilityRun, TriggerEvent};

    #[test]
    fn non_event_converted_to_noop_run() {
        let expected = CapabilityRun::NoOp {
            state: CapabilityEvent::None,
        };
        let result: CapabilityRun = TriggerEvent::None.into();

        assert_eq!(result, expected);
    }
}

#[cfg(test)]
mod guide_tests {
    use crate::{
        hid, layer, pixel, trigger, Capability, CapabilityEvent, CapabilityRun, CapabilityState,
        TriggerCondition, TriggerEvent,
    };
    use kll_hid::{ConsumerControl, Keyboard, SystemControl};

    #[test]
    fn all_result_guide_actions_keep_their_arguments_and_event_state() {
        let event = TriggerEvent::Switch {
            state: trigger::Phro::Press,
            index: 7,
            last_state: 0,
        };
        let state = CapabilityState::Passthrough;
        let loop_condition_index = 5;
        let expected = CapabilityEvent::Passthrough(event);
        macro_rules! case {
            ($variant:ident $(, $field:ident = $value:expr)*) => {{
                let action = Capability::$variant { state, loop_condition_index, $($field: $value),* };
                let run = action.generate(event, &[]);
                assert_eq!(run, CapabilityRun::$variant { state: expected, $($field: $value),* });
                assert_eq!(run.state(), expected);
                assert_eq!(action.loop_condition_index(), 5);
                assert_eq!(CapabilityRun::from(action).state(), CapabilityEvent::Passthrough(TriggerEvent::None));
            }};
        }
        case!(NoOp);
        case!(Rotate, index = 2, increment = -1);
        case!(LayerClear);
        case!(LayerState, layer = 2, layer_state = layer::State::Lock);
        case!(LayerRotate, direction = layer::Direction::Previous);
        case!(HidProtocol, mode = hid::Protocol::Boot);
        case!(HidKeyboard, id = Keyboard::A);
        case!(
            HidKeyboardState,
            id = Keyboard::B,
            key_state = hid::State::Inactive
        );
        case!(HidConsumerControl, id = ConsumerControl::VolumeUp);
        case!(HidSystemControl, id = SystemControl::Sleep);
        case!(McuFlashMode);
        case!(
            PixelAnimationControl,
            mode = pixel::AnimationControl::ForwardOne
        );
        case!(PixelAnimationIndex, index = 260);
        case!(
            PixelFadeControl,
            profile = 2,
            command = pixel::FadeCommand::BrightnessIncrement,
            arg = 9
        );
        case!(PixelFadeLayer, layer = 7);
        case!(PixelFadeSet, profile = 2, config = 3, period = 11);
        case!(PixelGammaControl, mode = pixel::GammaControl::Enable);
        case!(
            PixelLedControl,
            mode = pixel::LedControl::BrightnessSet,
            amount = 255
        );
        case!(
            PixelTest,
            test = pixel::PixelTest::PositionSingle,
            index = 128
        );
        case!(HidioOpenUrl, index = 4);
        case!(HidioUnicodeString, index = 12);
        case!(HidioUnicodeState, unicode = 'λ');
    }

    #[test]
    fn validation_events_keep_non_keyboard_type_index_and_value() {
        let distance = TriggerCondition::AnalogDistance {
            reserved: 0,
            index: 231,
            val: -64,
        };
        assert_eq!(
            TriggerEvent::from(distance),
            TriggerEvent::AnalogDistance {
                index: 231,
                val: -64
            }
        );
        let led = TriggerCondition::HidLed {
            state: trigger::Aodo::Activate,
            loop_condition_index: 5,
            index: 2,
        };
        assert_eq!(
            TriggerEvent::from(led),
            TriggerEvent::HidLed {
                state: trigger::Aodo::Activate,
                index: 2,
                last_state: 0
            }
        );
        let axis = TriggerCondition::Rotation {
            index: 3,
            loop_condition_index: 2,
            position: -1,
        };
        assert_eq!(
            TriggerEvent::from(axis),
            TriggerEvent::Rotation {
                index: 3,
                position: -1,
                last_state: 0
            }
        );
    }
}
