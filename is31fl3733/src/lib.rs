#![no_std]

//! IS31FL3733 PWM output and open/short diagnostics over asynchronous I²C.

use embedded_hal_async::{delay::DelayNs, i2c::I2c};

pub const CHANNELS: usize = 192;
pub const MASK_BYTES: usize = CHANNELS / 8;

#[derive(Clone, Copy)]
pub enum Sync {
    Independent,
    Master,
    Slave,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Faults {
    pub open: [u8; MASK_BYTES],
    pub short: [u8; MASK_BYTES],
}

pub struct Is31fl3733<I> {
    bus: I,
    address: u8,
    current: u8,
    mode: u8,
}

impl<I: I2c> Is31fl3733<I> {
    pub fn new(bus: I, address: u8, current: u8, sync: Sync) -> Self {
        let mode = match sync {
            Sync::Independent => 0x01,
            Sync::Master => 0x41,
            Sync::Slave => 0x81,
        };
        Self {
            bus,
            address,
            current,
            mode,
        }
    }

    /// Configure enabled channels and clear PWM before leaving software shutdown.
    pub async fn initialize(&mut self, enable: &[u8; MASK_BYTES]) -> Result<(), I::Error> {
        self.page(3).await?;
        self.write(&[0, 0]).await?;
        self.write(&[1, self.current]).await?;
        self.write(&[0x0f, 7]).await?;
        self.write(&[0x10, 7]).await?;
        self.page(0).await?;
        let mut packet = [0; 1 + MASK_BYTES];
        packet[1..].copy_from_slice(enable);
        self.write(&packet).await?;
        self.write_pwm(&[0; CHANNELS]).await?;
        self.page(3).await?;
        self.write(&[0, self.mode]).await
    }

    pub async fn write_pwm(&mut self, frame: &[u8; CHANNELS]) -> Result<(), I::Error> {
        let mut packet = [0; 1 + CHANNELS];
        packet[1..].copy_from_slice(frame);
        self.page(1).await?;
        self.write(&packet).await
    }

    /// Measure channel faults and restore normal current and operating mode.
    /// If restoration or the transfer fails, reinitialize before drawing frames.
    pub async fn detect_faults(&mut self, delay: &mut impl DelayNs) -> Result<Faults, I::Error> {
        let result = async {
            self.page(3).await?;
            self.write(&[1, 1]).await?;
            self.write(&[0, self.mode | 4]).await?;
            delay.delay_us(3300).await;
            self.page(0).await?;
            let mut faults = Faults {
                open: [0; MASK_BYTES],
                short: [0; MASK_BYTES],
            };
            self.bus
                .write_read(self.address, &[0x18], &mut faults.open)
                .await?;
            self.bus
                .write_read(self.address, &[0x30], &mut faults.short)
                .await?;
            Ok(faults)
        }
        .await;
        let restore = async {
            self.page(3).await?;
            self.write(&[0, self.mode]).await?;
            self.write(&[1, self.current]).await
        }
        .await;
        result.and_then(|faults| restore.map(|()| faults))
    }

    async fn page(&mut self, page: u8) -> Result<(), I::Error> {
        self.write(&[0xfe, 0xc5]).await?;
        self.write(&[0xfd, page]).await
    }

    async fn write(&mut self, bytes: &[u8]) -> Result<(), I::Error> {
        self.bus.write(self.address, bytes).await
    }
}

#[cfg(test)]
mod tests;
