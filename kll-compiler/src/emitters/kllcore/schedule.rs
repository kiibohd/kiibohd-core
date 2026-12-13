use crate::types::{Key, ScheduleTime, StateMap, StateType, TriggerType};
use crate::{KllState, Value};
use std::collections::{HashMap, HashSet};
use std::io;

pub(super) struct TickTable {
    period: Option<u64>,
    pub(super) values: Vec<u32>,
}

impl TickTable {
    pub(super) fn new(base: Option<&KllState<'_>>) -> io::Result<Self> {
        let period = base
            .filter(|layer| layer.variables.contains_key("KLLScanTickUs"))
            .map(|layer| {
                let value = resolve("KLLScanTickUs", &layer.variables)?;
                let period = value
                    .parse::<u64>()
                    .ok()
                    .filter(|period| *period != 0)
                    .ok_or_else(|| invalid("KLLScanTickUs must be a positive integer"))?;
                Ok::<_, io::Error>(period)
            })
            .transpose()?;
        Ok(Self {
            period,
            values: vec![0],
        })
    }

    pub(super) fn lower(&mut self, layer: &mut KllState<'_>) -> io::Result<()> {
        for mapping in &mut layer.keymap {
            for trigger in mapping.0 .0.iter_mut().flatten() {
                let analog = matches!(trigger.trigger, TriggerType::Key(Key::Scancode(_)));
                self.lower_states(trigger.state.as_mut(), &layer.variables, analog)?;
            }
            for action in mapping.2 .0.iter_mut().flatten() {
                self.lower_states(action.state.as_mut(), &layer.variables, false)?;
            }
        }
        Ok(())
    }

    fn lower_states(
        &mut self,
        map: Option<&mut StateMap>,
        variables: &HashMap<&str, Value<'_>>,
        analog_trigger: bool,
    ) -> io::Result<()> {
        for state in map.into_iter().flat_map(|map| &mut map.states) {
            if let StateType::Variable(name) = &state.kind {
                state.kind = resolve(name, variables)?
                    .parse()
                    .map_err(|_| invalid("invalid scheduling state variable"))?;
            }
            if matches!(state.kind, StateType::Variable(_)) {
                return Err(invalid("unresolved KLL scheduling state"));
            }
            use kll_core::trigger::Depth;
            let depth = match state.kind {
                StateType::Analog(percent) if state.time.is_none() => Some((Depth::Level, percent)),
                StateType::Analog(_) => {
                    return Err(invalid("an analog level cannot have a duration"))
                }
                StateType::DepthPress
                | StateType::DepthRelease
                | StateType::DepthIntentAtLeast
                | StateType::DepthIntentBelow => {
                    let percent = match &state.time {
                        Some(ScheduleTime::Ticks(value)) => usize::try_from(*value).ok(),
                        Some(ScheduleTime::Variable(name)) => {
                            resolve(name, variables)?.parse().ok()
                        }
                        _ => None,
                    }
                    .filter(|value| (1..=100).contains(value))
                    .ok_or_else(|| invalid("a depth edge requires a percentage in 1..=100"))?;
                    let edge = match state.kind {
                        StateType::DepthPress => Depth::Press,
                        StateType::DepthRelease => Depth::Release,
                        StateType::DepthIntentAtLeast => Depth::IntentAtLeast,
                        _ => Depth::IntentBelow,
                    };
                    Some((edge, percent))
                }
                _ => None,
            };
            if let Some((edge, percent)) = depth {
                if !analog_trigger {
                    return Err(invalid("a depth threshold requires a scancode trigger"));
                }
                let scale = if variables.contains_key("KLLAnalogFullScale") {
                    resolve("KLLAnalogFullScale", variables)?
                        .parse::<i16>()
                        .ok()
                        .filter(|scale| *scale > 0)
                        .ok_or_else(|| invalid("KLLAnalogFullScale must be in 1..=32767"))?
                } else {
                    100
                };
                let level = (usize::from(scale as u16) * percent).div_ceil(100);
                state.kind = StateType::DepthEdge(edge, level as i16);
                state.time = None;
                continue;
            }
            let time = match &state.time {
                None => continue,
                Some(ScheduleTime::Variable(name)) => resolve(name, variables)?
                    .parse()
                    .map_err(|_| invalid("invalid duration variable"))?,
                Some(time) => time.clone(),
            };
            let ticks = match time {
                ScheduleTime::Ticks(ticks) => ticks,
                ScheduleTime::Microseconds(microseconds) => {
                    let period = self.period.ok_or_else(|| {
                        invalid("duration requires KLLScanTickUs in the base map")
                    })?;
                    u32::try_from(microseconds.div_ceil(period))
                        .map_err(|_| invalid("duration exceeds the tick counter"))?
                }
                _ => return Err(invalid("invalid duration")),
            };
            if ticks == u32::MAX {
                return Err(invalid("duration exceeds the tick counter"));
            }
            let index = self
                .values
                .iter()
                .position(|value| *value == ticks)
                .unwrap_or(self.values.len());
            let index = u16::try_from(index)
                .map_err(|_| invalid("too many distinct scheduling durations"))?;
            if usize::from(index) == self.values.len() {
                self.values.push(ticks);
            }
            state.time = Some(ScheduleTime::TableIndex(index));
        }
        Ok(())
    }
}

fn resolve<'a>(name: &str, variables: &HashMap<&'a str, Value<'a>>) -> io::Result<&'a str> {
    let mut seen = HashSet::new();
    let mut current = name;
    loop {
        if !seen.insert(current) {
            return Err(invalid(format!("cyclic KLL variable {current}")));
        }
        let Some(Value::Single(value)) = variables.get(current) else {
            return Err(invalid(format!(
                "unknown or non-scalar KLL variable {current}"
            )));
        };
        let value = value.trim_matches('"');
        if !variables.contains_key(value) {
            return Ok(value);
        }
        current = value;
    }
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}
