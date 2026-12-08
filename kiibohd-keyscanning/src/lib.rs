// Copyright 2021 Zion Koyl
// Copyright 2021-2023 Jacob Alexander
//
// Licensed under the Apache License, Version 2.0, <LICENSE-APACHE or
// http://apache.org/licenses/LICENSE-2.0> or the MIT license <LICENSE-MIT or
// http://opensource.org/licenses/MIT>, at your option. This file may not be
// copied, modified, or distributed except according to those terms.

#![no_std]

pub mod state;

pub use self::state::{KeyState, State};
use embedded_hal::digital::v2::{InputPin, IoPin, OutputPin, PinState};

#[cfg(feature = "kll-core")]
pub trait KeyScanning<const MAX_EVENTS: usize> {
    fn generate_events(&self, index: usize) -> kll_core::layout::TriggerEventIterator<MAX_EVENTS>;
}

/// Records momentary push button events
///
/// Cycles can be converted to time by multiplying by the scan period (Matrix::period())
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum KeyEvent {
    On {
        /// Cycles since the last state change
        cycles_since_state_change: u32,
    },
    Off {
        /// Key is idle (a key can only be idle in the off state)
        idle: bool,
        /// Cycles since the last state change
        cycles_since_state_change: u32,
    },
}

/// This struct handles scanning and strobing of the key matrix.
///
/// It also handles the debouncing of key input to ensure acurate keypresses are being read.
/// OutputPin's are passed as columns (cols) which are strobed.
/// IoPins are functionally InputPins (rows) which are read. Rows are IoPins in order to drain the
/// row/sense between strobes to prevent stray capacitance.
///
/// ```rust,ignore
/// const CSIZE: usize = 18; // Number of columns
/// const RSIZE: usize = 6; // Number of rows
/// const MSIZE: usize = RSIZE * CSIZE; // Total matrix size
/// // Period of time it takes to re-scan a column (everything must be constant time!)
/// const SCAN_PERIOD_US = 40;
/// // Debounce timer in us. Can only be as precise as a multiple of SCAN_PERIOD_US.
/// // Per-key timer is reset if the raw gpio reading changes for any reason.
/// const DEBOUNCE_US = 5000; // 5 ms
/// // Idle timer in ms. Only valid if the switch is in the off state.
/// const IDLE_MS = 600_0000; // 600 seconds or 10 minutes
///
/// let cols = [
///     pins.strobe1.downgrade(),
///     pins.strobe2.downgrade(),
///     pins.strobe3.downgrade(),
///     pins.strobe4.downgrade(),
///     pins.strobe5.downgrade(),
///     pins.strobe6.downgrade(),
///     pins.strobe7.downgrade(),
///     pins.strobe8.downgrade(),
///     pins.strobe9.downgrade(),
///     pins.strobe10.downgrade(),
///     pins.strobe11.downgrade(),
///     pins.strobe12.downgrade(),
///     pins.strobe13.downgrade(),
///     pins.strobe14.downgrade(),
///     pins.strobe15.downgrade(),
///     pins.strobe16.downgrade(),
///     pins.strobe17.downgrade(),
///     pins.strobe18.downgrade(),
/// ];
///
/// let rows = [
///     pins.sense1.downgrade(),
///     pins.sense2.downgrade(),
///     pins.sense3.downgrade(),
///     pins.sense4.downgrade(),
///     pins.sense5.downgrade(),
///     pins.sense6.downgrade(),
/// ];
///
/// let mut matrix = Matrix::<OutputPin, InputPin, CSIZE, RSIZE, MSIZE, SCAN_PERIOD_US, DEBOUNCE_US,
/// IDLE_MS>::new(cols, rows);
///
/// // Prepare first strobe
/// matrix.next_strobe().unwrap();
///
/// // --> This next part must be done in constant time (SCAN_PERIOD_US) <--
/// let state = matrix.sense().unwrap();
/// matrix.next_strobe().unwrap();
/// ```
pub struct Matrix<
    C: OutputPin,
    R: InputPin,
    const CSIZE: usize,
    const RSIZE: usize,
    const MSIZE: usize,
    const SCAN_PERIOD_US: u32,
    const DEBOUNCE_US: u32,
    const IDLE_MS: u32,
> {
    /// Strobe GPIOs (columns)
    cols: [C; CSIZE],
    /// Sense GPIOs (rows)
    rows: [Option<R>; RSIZE],
    /// Current GPIO column being strobed
    cur_strobe: usize,
    /// Recorded state of the entire matrix
    state_matrix: [KeyState<CSIZE, SCAN_PERIOD_US, DEBOUNCE_US, IDLE_MS>; MSIZE],
}

impl<
        C: OutputPin,
        R: InputPin,
        const CSIZE: usize,
        const RSIZE: usize,
        const MSIZE: usize,
        const SCAN_PERIOD_US: u32,
        const DEBOUNCE_US: u32,
        const IDLE_MS: u32,
    > Matrix<C, R, CSIZE, RSIZE, MSIZE, SCAN_PERIOD_US, DEBOUNCE_US, IDLE_MS>
{
    pub fn new<'a, E>(cols: [C; CSIZE], rows: [R; RSIZE]) -> Result<Self, E>
    where
        C: OutputPin<Error = E>,
        E: 'a + core::convert::From<<C as OutputPin>::Error>,
    {
        let state_matrix = [KeyState::<CSIZE, SCAN_PERIOD_US, DEBOUNCE_US, IDLE_MS>::new(); MSIZE];
        let mut res = Self {
            cols,
            rows: rows.map(Some),
            cur_strobe: CSIZE - 1,
            state_matrix,
        };

        // Reset strobe position and make sure all strobes are off
        res.clear()?;
        Ok(res)
    }

    /// Clears strobes
    /// Resets strobe counter to the last element (so next_strobe starts at 0)
    pub fn clear<'a, E: 'a>(&'a mut self) -> Result<(), E>
    where
        C: OutputPin<Error = E>,
    {
        // Clear all strobes
        for c in self.cols.iter_mut() {
            c.set_low()?;
        }

        // Reset strobe position
        self.cur_strobe = CSIZE - 1;
        Ok(())
    }

    /// Next strobe
    pub fn next_strobe<'a, E>(&'a mut self) -> Result<usize, E>
    where
        C: OutputPin<Error = E> + IoPin<R, C>,
        R: InputPin<Error = E> + IoPin<R, C>,
        E: 'a
            + core::convert::From<<R as IoPin<R, C>>::Error>
            + core::convert::From<<C as IoPin<R, C>>::Error>,
    {
        // Unset current strobe
        self.cols[self.cur_strobe].set_low()?;

        // Move each pin out while changing its mode and store the returned
        // input pin. A failed conversion consumes the pin and leaves the row
        // inactive until the caller can reinitialize the matrix.
        for slot in &mut self.rows {
            if let Some(row) = slot.take() {
                *slot = Some(row.into_output_pin(PinState::Low)?.into_input_pin()?);
            }
        }

        // Check for roll-over condition
        if self.cur_strobe >= CSIZE - 1 {
            self.cur_strobe = 0;
        } else {
            self.cur_strobe += 1;
        }

        // Set new strobe
        self.cols[self.cur_strobe].set_high()?;

        Ok(self.cur_strobe)
    }

    /// Current strobe
    pub fn strobe(&self) -> usize {
        self.cur_strobe
    }

    /// Sense a column of switches
    ///
    /// Returns the results of each row for the currently strobed column and the measured strobe
    pub fn sense<'a, E>(&'a mut self) -> Result<([KeyEvent; RSIZE], usize), E>
    where
        E: 'a + core::convert::From<<R as InputPin>::Error>,
    {
        let mut res = [KeyEvent::Off {
            idle: false,
            cycles_since_state_change: 0,
        }; RSIZE];

        for (i, r) in self.rows.iter().enumerate() {
            // Read GPIO
            let on = match r {
                Some(row) => row.is_high()?,
                None => false,
            };
            // Determine matrix index
            let index = self.cur_strobe * RSIZE + i;
            // Record GPIO event and determine current status after debouncing algorithm
            let (keystate, idle, cycles_since_state_change) = self.state_matrix[index].record(on);

            // Assign KeyEvent using the output keystate
            res[i] = if keystate == State::On {
                KeyEvent::On {
                    cycles_since_state_change,
                }
            } else {
                KeyEvent::Off {
                    idle,
                    cycles_since_state_change,
                }
            };
        }

        Ok((res, self.cur_strobe))
    }

    /// Return the KeyState for a given index
    pub fn state(
        &self,
        index: usize,
    ) -> Option<KeyState<CSIZE, SCAN_PERIOD_US, DEBOUNCE_US, IDLE_MS>> {
        if index >= self.state_matrix.len() {
            None
        } else {
            Some(self.state_matrix[index])
        }
    }

    /// Generate event from KeyState
    /// Useful when trying to determine if a key has not been pressed
    pub fn generate_key_event(&self, index: usize) -> Option<KeyEvent> {
        let state = self.state(index);

        state.map(|state| match state.state().0 {
            State::On => KeyEvent::On {
                cycles_since_state_change: state.cycles_since_state_change(),
            },
            State::Off => KeyEvent::Off {
                idle: state.idle(),
                cycles_since_state_change: state.cycles_since_state_change(),
            },
        })
    }
}

#[cfg(feature = "kll-core")]
mod converters {
    #[cfg(feature = "defmt")]
    use defmt::*;
    #[cfg(not(feature = "defmt"))]
    use log::*;

    use crate::*;
    use heapless::Vec;
    use kll_core::layout::TriggerEventIterator;

    impl<
            C: OutputPin,
            R: InputPin,
            const CSIZE: usize,
            const RSIZE: usize,
            const MSIZE: usize,
            const SCAN_PERIOD_US: u32,
            const DEBOUNCE_US: u32,
            const IDLE_MS: u32,
            const MAX_EVENTS: usize,
        > KeyScanning<MAX_EVENTS>
        for Matrix<C, R, CSIZE, RSIZE, MSIZE, SCAN_PERIOD_US, DEBOUNCE_US, IDLE_MS>
    {
        /// Convert matrix state into a TriggerEvent
        fn generate_events(&self, index: usize) -> TriggerEventIterator<MAX_EVENTS> {
            self.generate_key_event(index)
                .unwrap()
                .trigger_events(index, false)
        }
    }

    impl KeyEvent {
        pub fn trigger_events<const MAX_EVENTS: usize>(
            &self,
            index: usize,
            ignore_off: bool,
        ) -> TriggerEventIterator<MAX_EVENTS> {
            let mut events = Vec::new();

            // Handle on/off events
            match self {
                KeyEvent::On {
                    cycles_since_state_change,
                } => {
                    if *cycles_since_state_change == 0 {
                        trace!("Reading: {} {}", index, self);
                        events
                            .push(kll_core::TriggerEvent::Switch {
                                state: kll_core::trigger::Phro::Press,
                                index: index as u16,
                                last_state: 0,
                            })
                            .unwrap();
                    } else {
                        events
                            .push(kll_core::TriggerEvent::Switch {
                                state: kll_core::trigger::Phro::Hold,
                                index: index as u16,
                                last_state: *cycles_since_state_change,
                            })
                            .unwrap();
                    }
                }
                KeyEvent::Off {
                    cycles_since_state_change,
                    ..
                } => {
                    if *cycles_since_state_change == 0 {
                        trace!("Reading: {} {}", index, self);
                        events
                            .push(kll_core::TriggerEvent::Switch {
                                state: kll_core::trigger::Phro::Release,
                                index: index as u16,
                                last_state: 0,
                            })
                            .unwrap();
                    // Ignore off events unless ignore_off is set
                    } else if !ignore_off {
                        events
                            .push(kll_core::TriggerEvent::Switch {
                                state: kll_core::trigger::Phro::Off,
                                index: index as u16,
                                last_state: *cycles_since_state_change,
                            })
                            .unwrap();
                    }
                }
            }
            TriggerEventIterator::new(events)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::cell::Cell;

    struct Pin<'a> {
        sampled: &'a Cell<bool>,
        stored: bool,
        output: bool,
        fail_transition: bool,
        dropped: &'a Cell<u8>,
    }

    impl Drop for Pin<'_> {
        fn drop(&mut self) {
            self.dropped.set(self.dropped.get() + 1);
        }
    }

    impl OutputPin for Pin<'_> {
        type Error = ();

        fn set_low(&mut self) -> Result<(), Self::Error> {
            self.stored = false;
            Ok(())
        }

        fn set_high(&mut self) -> Result<(), Self::Error> {
            self.stored = true;
            Ok(())
        }
    }

    impl InputPin for Pin<'_> {
        type Error = ();

        fn is_high(&self) -> Result<bool, Self::Error> {
            assert!(!self.output);
            Ok(self.sampled.get())
        }

        fn is_low(&self) -> Result<bool, Self::Error> {
            self.is_high().map(|high| !high)
        }
    }

    impl<'a> IoPin<Pin<'a>, Pin<'a>> for Pin<'a> {
        type Error = ();

        fn into_input_pin(mut self) -> Result<Self, Self::Error> {
            if self.fail_transition {
                return Err(());
            }
            self.output = false;
            Ok(self)
        }

        fn into_output_pin(mut self, state: PinState) -> Result<Self, Self::Error> {
            self.output = true;
            self.stored = state == PinState::High;
            Ok(self)
        }
    }

    #[test]
    fn matrix_preserves_pin_ownership_and_senses_each_strobe_independently() {
        let sampled = Cell::new(false);
        let dropped = Cell::new(0);
        let pin = |output| Pin {
            sampled: &sampled,
            stored: false,
            output,
            fail_transition: false,
            dropped: &dropped,
        };
        let mut matrix =
            Matrix::<_, _, 2, 1, 2, 100, 200, 10>::new([pin(true), pin(true)], [pin(false)])
                .unwrap();
        assert_eq!(matrix.strobe(), 1);
        assert_eq!(matrix.next_strobe(), Ok(0));
        assert_eq!(matrix.sense::<()>().unwrap().1, 0);
        assert!(matrix.cols[0].stored && !matrix.cols[1].stored);
        assert_eq!(matrix.next_strobe(), Ok(1));
        sampled.set(true);
        assert_eq!(matrix.sense::<()>().unwrap().1, 1);
        assert!(!matrix.cols[0].stored && matrix.cols[1].stored);
        assert!(matrix.generate_key_event(0).is_some());
        assert!(matrix.generate_key_event(2).is_none());
        assert_eq!(dropped.get(), 0);

        matrix.rows[0].as_mut().unwrap().fail_transition = true;
        assert_eq!(matrix.next_strobe(), Err(()));
        assert!(matrix.rows[0].is_none());
        assert_eq!(matrix.next_strobe(), Ok(0));
        assert!(matches!(
            matrix.sense::<()>().unwrap().0[0],
            KeyEvent::Off { .. }
        ));
        drop(matrix);
        assert_eq!(dropped.get(), 3);
    }
}
