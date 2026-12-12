extern crate std;

use super::*;
use core::{
    future::Future,
    pin::pin,
    task::{Context, Poll, Waker},
};
use embedded_hal_async::i2c::{ErrorKind, ErrorType, Operation};
use std::vec::Vec;

#[derive(Default)]
struct Bus {
    writes: Vec<Vec<u8>>,
    fail_at: Option<usize>,
}

impl ErrorType for Bus {
    type Error = ErrorKind;
}

impl I2c for Bus {
    async fn transaction(
        &mut self,
        address: u8,
        operations: &mut [Operation<'_>],
    ) -> Result<(), Self::Error> {
        assert_eq!(address, 0x50);
        let at = self.writes.len();
        for operation in operations {
            match operation {
                Operation::Write(bytes) => self.writes.push(bytes.to_vec()),
                Operation::Read(bytes) => bytes.fill(*self.writes.last().unwrap().first().unwrap()),
            }
        }
        if self.fail_at == Some(at) {
            Err(ErrorKind::Bus)
        } else {
            Ok(())
        }
    }
}

#[derive(Default)]
struct Delay(u32);

impl DelayNs for Delay {
    async fn delay_ns(&mut self, ns: u32) {
        self.0 += ns;
    }
}

fn ready<T>(future: impl Future<Output = T>) -> T {
    match pin!(future).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("test bus cannot pend"),
    }
}

#[test]
fn initializes_all_sync_modes_and_clears_pwm_before_enabling() {
    for (sync, mode) in [
        (Sync::Independent, 1),
        (Sync::Master, 0x41),
        (Sync::Slave, 0x81),
    ] {
        let mut driver = Is31fl3733::new(Bus::default(), 0x50, 128, sync);
        ready(driver.initialize(&[0x5a; MASK_BYTES])).unwrap();
        let writes = &driver.bus.writes;
        assert_eq!(writes[0], [0xfe, 0xc5]);
        assert_eq!(writes[1], [0xfd, 3]);
        assert_eq!(writes[2], [0, 0]);
        assert_eq!(writes[3], [1, 128]);
        assert_eq!(&writes[8][1..], &[0x5a; MASK_BYTES]);
        assert_eq!(writes[11], [0; CHANNELS + 1]);
        assert_eq!(writes.last().unwrap(), &[0, mode]);
        ready(driver.write_pwm(&[0xa5; CHANNELS])).unwrap();
        assert_eq!(&driver.bus.writes.last().unwrap()[1..], &[0xa5; CHANNELS]);
    }
}

#[test]
fn reads_both_diagnostics_and_restores_configuration_on_bus_error() {
    for fail_at in [None, Some(6)] {
        let mut driver = Is31fl3733::new(
            Bus {
                fail_at,
                ..Bus::default()
            },
            0x50,
            96,
            Sync::Master,
        );
        let mut delay = Delay::default();
        let result = ready(driver.detect_faults(&mut delay));
        assert!(delay.0 >= 3_300_000);
        if fail_at.is_none() {
            let faults = result.unwrap();
            assert_eq!(faults.open, [0x18; MASK_BYTES]);
            assert_eq!(faults.short, [0x30; MASK_BYTES]);
        } else {
            assert_eq!(result, Err(ErrorKind::Bus));
        }
        assert_eq!(driver.bus.writes[3], [0, 0x45]);
        assert_eq!(driver.bus.writes.last().unwrap(), &[1, 96]);
    }
}

#[test]
fn propagates_initialization_and_restore_errors() {
    let mut driver = Is31fl3733::new(
        Bus {
            fail_at: Some(0),
            ..Bus::default()
        },
        0x50,
        96,
        Sync::Slave,
    );
    assert_eq!(
        ready(driver.initialize(&[0xff; MASK_BYTES])),
        Err(ErrorKind::Bus)
    );
    driver.bus.writes.clear();
    driver.bus.fail_at = Some(8);
    assert_eq!(
        ready(driver.detect_faults(&mut Delay::default())),
        Err(ErrorKind::Bus)
    );
}
