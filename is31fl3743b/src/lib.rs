// Copyright 2021-2022 Jacob Alexander
//
// Licensed under the Apache License, Version 2.0, <LICENSE-APACHE or
// http://apache.org/licenses/LICENSE-2.0> or the MIT license <LICENSE-MIT or
// http://opensource.org/licenses/MIT>, at your option. This file may not be
// copied, modified, or distributed except according to those terms.
//
// See <https://www.lumissil.com/assets/pdf/core/IS31FL3743B_DS.pdf> for Chip details.

#![no_std]

use core::marker::PhantomData;
use embedded_hal::spi;
use heapless::spsc::Queue;

/// Register page /w Chip ID (0x50) already set
/// See Table 2 (pg 11): <https://www.lumissil.com/assets/pdf/core/IS31FL3743B_DS.pdf>
#[derive(Clone, Copy, Debug, PartialEq, Eq, defmt::Format)]
#[repr(u8)]
pub enum Page {
    Pwm = 0x50,
    Scaling = 0x51,
    Config = 0x52,
}

const ISSI_SPI_READ_BIT: u8 = 0x80;
/// Both the LED Scaling and PWM register pages have the same length
/// See Table 2 (pg 11): <https://www.lumissil.com/assets/pdf/core/IS31FL3743B_DS.pdf>
pub const ISSI_PAGE_LEN: usize = 0xC6;
/// Both the LED Scaling and PWM registers start from 0x01, not 0x00
/// See Table 2 (pg 11): <https://www.lumissil.com/assets/pdf/core/IS31FL3743B_DS.pdf>
const ISSI_PAGE_START: u8 = 0x01;
const ISSI_OPEN_REG_LEN: usize = 0x20;
const ISSI_OPEN_REG_START: u8 = 0x03;

#[derive(Clone, Copy, Debug, PartialEq, Eq, defmt::Format)]
pub enum IssiError {
    OpenDetectNotReady,
    PdcBufferTooSmall(usize, usize),
    FuncQueueEmpty,
    FuncQueueFull,
    ShortDetectNotReady,
    UnhandledFunction(Function),
    SpiError,
}

pub struct IssiBuf<const CHIPS: usize> {
    pwm: [[u8; ISSI_PAGE_LEN]; CHIPS],
    scaling: [[u8; ISSI_PAGE_LEN]; CHIPS],
}

impl<const CHIPS: usize> IssiBuf<CHIPS> {
    pub fn new() -> Self {
        Self {
            pwm: [[0; ISSI_PAGE_LEN]; CHIPS],
            scaling: [[0; ISSI_PAGE_LEN]; CHIPS],
        }
    }
}

impl<const CHIPS: usize> Default for IssiBuf<CHIPS> {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, defmt::Format)]
pub enum Function {
    /// Set Brightness
    Brightness,
    /// Detect channel open circuits (read)
    OpenCircuitDetectRead,
    /// Detect channel open circuits (setup)
    OpenCircuitDetectSetup,
    /// Adjust PWM to each channel
    Pwm,
    /// Re-initializes ISSI Chips
    Reset,
    /// Applies current scaling to each channel
    Scaling,
    /// Detect channel short circuits (read)
    ShortCircuitDetectRead,
    /// Detect channel short circuits (setup)
    ShortCircuitDetectSetup,
    /// Software Shutdown
    SoftwareShutdown,
    /// Unknown function
    Unknown,
}

const fn atsam4_cs_to_pcs(cs: u8) -> u8 {
    match cs {
        0 => 0b0000, // xxx0 => NPCS[3:0] = 1110
        1 => 0b0001, // xx01 => NPCS[3:0] = 1101
        2 => 0b0011, // x011 => NPCS[3:0] = 1011
        3 => 0b0111, // 0111 => NPCS[3:0] = 0111
        _ => 0b1111, // Forbidden
    }
}

const fn atsam4_pcs_to_cs(pcs: u8) -> u8 {
    if pcs & 0b0001 == 0 {
        0
    } else if pcs & 0b0010 == 0 {
        1
    } else if pcs & 0b0100 == 0 {
        2
    } else if pcs & 0b1000 == 0 {
        3
    } else {
        0xFF // Forbidden
    }
}

/// Builds a 32-bit PDC-Ready Variable Peripheral Selection SPI word for ATSAM4S
/// Used to generate constant buffers easily
const fn atsam4_var_spi(data: u8, cs: u8, lastxfer: bool) -> u32 {
    (data as u32) | ((atsam4_cs_to_pcs(cs) as u32) << 16) | ((lastxfer as u32) << 24)
}

/// Converts a 32-bit PDC-Ready Variable Peripheral Selection SPI word to a tuple of data, cs, and lastxfer
/// (data, cs, lastxfer)
const fn atsam4_var_data(spi: u32) -> (u8, u8, bool) {
    let data = spi & 0xFF;
    let cs = atsam4_pcs_to_cs(((spi >> 16) & 0xF) as u8);
    let lastxfer = (spi >> 24) & 1 == 1;
    (data as u8, cs, lastxfer)
}

/// Copies the sync expression to the buffer and returns the new position
/// atsam4_reg_sync!(tx_buf, position, [cs0, cs1,...], page, register, value)
macro_rules! atsam4_reg_sync {
    (
        $Buf:ident, $Pos:expr, $Chips:expr, $Page:expr, $Reg:expr, $Value:expr
    ) => {{
        let mut pos = $Pos;
        for cs in $Chips {
            let buf = [
                atsam4_var_spi($Page, *cs, false),
                atsam4_var_spi($Reg, *cs, false),
                atsam4_var_spi($Value, *cs, true),
            ];
            $Buf[pos..pos + 3].copy_from_slice(&buf);
            pos += 3;
        }

        pos
    }};
}

/// atsam4 specific implementation of Is31fl3743b (variable cs mode)
///
/// ```ignore
/// use is31fl3743b::Is31fl3743bAtsam4Dma;
///
/// const ISSI_DRIVER_CHIPS: usize = 2;
/// const ISSI_DRIVER_QUEUE_SIZE: usize = 5;
/// const ISSI_DRIVER_CS_LAYOUT: [u8; ISSI_DRIVER_CHIPS] = [0, 1];
/// // Must be 256 or less, or a power of 2; e.g. 512 due limitations with embedded-dma
/// // Actual value should be -> ISSI_DRIVER_CHIPS * 198 (e.g. 396);
/// // Size is determined by the largest SPI tx transaction
/// const SPI_TX_BUF_SIZE: usize = 512;
/// // Size is determined by the largest SPI rx transaction
/// const SPI_RX_BUF_SIZE: usize = (32 + 2) * ISSI_DRIVER_CHIPS;
///
/// #[init(local = [spi_tx_buf: [u32; SPI_TX_BUF_SIZE] = [0; SPI_TX_BUF_SIZE], spi_rx_buf: [u32; SPI_RX_BUF_SIZE] = [0; SPI_RX_BUF_SIZE],])]
/// fn init(mut cx: init::Context) -> (Shared, Local, init::Monotonics) {
///     // ... Continued ...
///
///     let wdrbt = false; // Wait data read before transfer enabled
///     let llb = false; // Local loopback
///                  // Cycles to delay between consecutive transfers
///     let dlybct = 0; // No delay
///     let mut spi = SpiMaster::<u32>::new(
///         cx.device.SPI,
///         clocks.peripheral_clocks.spi.into_enabled_clock(),
///         pins.spi_miso,
///         pins.spi_mosi,
///         pins.spi_sck,
///         atsam4_hal::spi::PeripheralSelectMode::Variable,
///         wdrbt,
///         llb,
///         dlybct,
///     );
///
///     // Setup each CS channel
///     let mode = atsam4_hal::spi::spi::MODE_3;
///     let csa = atsam4_hal::spi::ChipSelectActive::ActiveAfterTransfer;
///     let bits = atsam4_hal::spi::BitWidth::Width8Bit;
///     let baud = atsam4_hal::spi::Hertz(12_000_000_u32);
///     // Cycles to delay from CS to first valid SPCK
///     let dlybs = 0; // Half an SPCK clock period
///     let cs_settings =
///     atsam4_hal::spi::ChipSelectSettings::new(mode, csa, bits, baud, dlybs, dlybct);
///     for i in 0..ISSI_DRIVER_CHIPS {
///         spi.cs_setup(i, cs_settings.clone()).unwrap();
///     }
///     spi.enable_txbufe_interrupt();
///
///     // Setup SPI with pdc
///     let spi = spi.with_pdc_rxtx();
///
///     // Setup ISSI LED Driver
///     let issi_default_brightness = 255; // TODO compile-time configuration + flash default
///     let issi_default_enable = true; // TODO compile-time configuration + flash default
///     let mut issi = Is31fl3743bAtsam4Dma::<ISSI_DRIVER_CHIPS, ISSI_DRIVER_QUEUE_SIZE>::new(
///         ISSI_DRIVER_CS_LAYOUT,
///         issi_default_brightness,
///         issi_default_enable,
///     );
///
///     for chip in issi.pwm_page_buf() {
///         chip.iter_mut().for_each(|e| *e = 255);
///     }
///     for chip in issi.scaling_page_buf() {
///         chip.iter_mut().for_each(|e| *e = 100);
///     }
///
///     // Start ISSI LED Driver initialization
///     issi.reset().unwrap(); // Queue reset DMA transaction
///     issi.scaling().unwrap(); // Queue scaling default
///     issi.pwm().unwrap(); // Queue pwm default
///     let (rx_len, tx_len) = issi.tx_function(cx.local.spi_tx_buf).unwrap();
///     let spi_rxtx = spi.read_write_len(cx.local.spi_rx_buf, rx_len, cx.local.spi_tx_buf, tx_len);
///
///     // ... Continued ...
/// }
///
/// // SPI Interrupt
/// #[task(binds = SPI, priority = 12, shared = [issi, spi, spi_rxtx])]
/// fn spi(mut cx: spi::Context) {
///     let mut issi = cx.shared.issi;
///     let mut spi_rxtx = cx.shared.spi_rxtx;
///
///     spi_rxtx.lock(|spi_rxtx| {
///         // Retrieve DMA buffer
///         if let Some(spi_buf) = spi_rxtx.take() {
///             let ((rx_buf, tx_buf), spi) = spi_buf.wait();
///
///             issi.lock(|issi| {
///                 // Process Rx buffer if applicable
///                 issi.rx_function(rx_buf).unwrap();
///
///                 // Prepare the next DMA transaction
///                 if let Ok((rx_len, tx_len)) = issi.tx_function(tx_buf) {
///                     spi_rxtx.replace(spi.read_write_len(rx_buf, rx_len, tx_buf, tx_len));
///                 } else {
///                     // Disable PDC
///                     let mut spi = spi.revert();
///                     spi.disable_txbufe_interrupt();
///
///                     // No more transactions ready, park spi peripheral and buffers
///                     cx.shared.spi.lock(|spi_periph| {
///                         spi_periph.replace((spi, rx_buf, tx_buf));
///                     });
///                 }
///             });
///         }
///     });
/// }
/// ```
pub struct Is31fl3743bAtsam4Dma<const CHIPS: usize, const QUEUE_SIZE: usize> {
    /// Default LED brightness, used during initialization
    initial_global_brightness: u8,
    /// Currently set global LED brightness, used to handle increments
    current_global_brightness: u8,
    /// Chip enable flag (used to power down the chips; often used for powersaving)
    enable: bool,
    /// List of chip selects
    cs: [u8; CHIPS],
    /// Queue producer for PDC functions
    func_queue: Queue<Function, QUEUE_SIZE>,
    /// Buffer used to copy the incoming buffer data to send to the ISSI chips
    /// Contains data for both the PWM and Scaling pages
    page_buf: IssiBuf<CHIPS>,
    /// Short detect buffer is ready
    short_detect_ready: bool,
    /// Short detect buffer
    short_detect: [[u8; ISSI_OPEN_REG_LEN]; CHIPS],
    /// Open detect buffer is ready
    open_detect_ready: bool,
    /// Open detect buffer
    open_detect: [[u8; ISSI_OPEN_REG_LEN]; CHIPS],
    /// Holds most recent rx_len
    last_rx_len: usize,
}

impl<const CHIPS: usize, const QUEUE_SIZE: usize> Is31fl3743bAtsam4Dma<CHIPS, QUEUE_SIZE> {
    pub fn new(cs: [u8; CHIPS], initial_global_brightness: u8, enable: bool) -> Self {
        Self {
            initial_global_brightness,
            current_global_brightness: initial_global_brightness,
            enable,
            cs,
            func_queue: Queue::new(),
            page_buf: IssiBuf::new(),
            short_detect_ready: false,
            short_detect: [[0; ISSI_OPEN_REG_LEN]; CHIPS],
            open_detect_ready: false,
            open_detect: [[0; ISSI_OPEN_REG_LEN]; CHIPS],
            last_rx_len: 0,
        }
    }

    /// Access pwm page buffer
    pub fn pwm_page_buf(&mut self) -> &mut [[u8; ISSI_PAGE_LEN]; CHIPS] {
        &mut self.page_buf.pwm
    }

    /// Access scaling page buffer
    pub fn scaling_page_buf(&mut self) -> &mut [[u8; ISSI_PAGE_LEN]; CHIPS] {
        &mut self.page_buf.scaling
    }

    /// Called to process DMA data buffer (after interrupt)
    pub fn rx_function(&mut self, rx_buf: &[u32]) -> Result<(), IssiError> {
        if rx_buf.len() < self.last_rx_len {
            return Err(IssiError::PdcBufferTooSmall(self.last_rx_len, rx_buf.len()));
        }
        // Dequeue function as we're finished with it
        let func = if let Some(func) = self.func_queue.dequeue() {
            func
        } else {
            return Err(IssiError::FuncQueueEmpty);
        };
        defmt::trace!("rx_function: {:?} - {:X}", func, rx_buf);

        let result = match func {
            Function::Brightness => self.brightness_set_rx(rx_buf),
            Function::OpenCircuitDetectRead => self.open_circuit_detect_read_rx(rx_buf),
            Function::OpenCircuitDetectSetup => self.open_circuit_detect_setup_rx(rx_buf),
            Function::Pwm => self.pwm_rx(rx_buf),
            Function::Reset => self.reset_rx(rx_buf),
            Function::Scaling => self.scaling_rx(rx_buf),
            Function::ShortCircuitDetectRead => self.short_circuit_detect_read_rx(rx_buf),
            Function::ShortCircuitDetectSetup => self.short_circuit_detect_setup_rx(rx_buf),
            Function::SoftwareShutdown => self.software_shutdown_rx(rx_buf),
            _ => Err(IssiError::UnhandledFunction(func)),
        };
        self.last_rx_len = 0;
        result
    }

    /// Called to prepare Tx buffer before initiating DMA
    /// (rx_len, tx_len)
    pub fn tx_function(&mut self, tx_buf: &mut [u32]) -> Result<(usize, usize), IssiError> {
        // Don't dequeue as we'll need to refer back after the DMA transaction is finished
        let func = if let Some(func) = self.func_queue.peek() {
            func
        } else {
            return Err(IssiError::FuncQueueEmpty);
        };
        defmt::trace!("tx_function: {:?}", func);

        match func {
            Function::Brightness => self.brightness_set_tx(tx_buf),
            Function::OpenCircuitDetectRead => self.openshort_circuit_detect_read_tx(tx_buf),
            Function::OpenCircuitDetectSetup => self.open_circuit_detect_setup_tx(tx_buf),
            Function::Pwm => self.pwm_tx(tx_buf),
            Function::Reset => self.reset_tx(tx_buf),
            Function::Scaling => self.scaling_tx(tx_buf),
            Function::ShortCircuitDetectRead => self.openshort_circuit_detect_read_tx(tx_buf),
            Function::ShortCircuitDetectSetup => self.short_circuit_detect_setup_tx(tx_buf),
            Function::SoftwareShutdown => self.software_shutdown_tx(tx_buf),
            _ => Err(IssiError::UnhandledFunction(*func)),
        }
    }

    /// Triggers chip reset sequence
    pub fn reset(&mut self) -> Result<(), IssiError> {
        if self.func_queue.enqueue(Function::Reset).is_ok() {
            defmt::trace!("reset");
            Ok(())
        } else {
            Err(IssiError::FuncQueueFull)
        }
    }

    fn reset_rx(&mut self, _rx_buf: &[u32]) -> Result<(), IssiError> {
        Ok(())
    }

    fn reset_tx(&mut self, tx_buf: &mut [u32]) -> Result<(usize, usize), IssiError> {
        let chips = &self.cs;
        let (last, chips_except_last) = self.cs.split_last().unwrap();
        let last = [last];
        let pos = 0;

        // Clear LED pages
        // Call reset to clear all register (on all chips)
        let pos = atsam4_reg_sync!(tx_buf, pos, chips, Page::Config as u8, 0x2F, 0xAE);

        // Reset the global brightness
        self.current_global_brightness = self.initial_global_brightness;
        let pos = atsam4_reg_sync!(
            tx_buf,
            pos,
            chips,
            Page::Config as u8,
            0x01,
            self.current_global_brightness
        );

        // Enable pull-up and pull-down anti-ghosting registers
        // TODO: Make configurable
        let pos = atsam4_reg_sync!(tx_buf, pos, chips, Page::Config as u8, 0x02, 0x33);

        // Set temperature roll-off
        // TODO: Make configurable
        let pos = atsam4_reg_sync!(tx_buf, pos, chips, Page::Config as u8, 0x24, 0x00);

        // Follower/slave sync
        // TODO: Make spread specture configurable
        let pos = if chips.len() > 1 {
            atsam4_reg_sync!(
                tx_buf,
                pos,
                chips_except_last,
                Page::Config as u8,
                0x25,
                0x80
            )
        } else {
            pos
        };

        // Setup ISSI sync and spread spectrum function
        // XXX (HaaTa); The last chip is used as it is the last chip all of the frame data is sent to
        // This is imporant as it may take more time to send the packet than the ISSI chip can handle
        // between frames.
        // TODO: Make spread specture configurable
        let pos = atsam4_reg_sync!(tx_buf, pos, last, Page::Config as u8, 0x25, 0xC0);

        // Disable software shutdown (if LEDs are enabled)
        let pos = if self.enable {
            atsam4_reg_sync!(tx_buf, pos, chips, Page::Config as u8, 0x00, 0x09)
        } else {
            pos
        };

        defmt::info!("Reset Buf: {:?}", tx_buf);

        // Size of buffer PDC/DMA has sets to send
        self.last_rx_len = 0;
        Ok((0, pos))
    }

    pub fn scaling(&mut self) -> Result<(), IssiError> {
        if self.func_queue.enqueue(Function::Scaling).is_ok() {
            defmt::trace!("scaling");
            Ok(())
        } else {
            Err(IssiError::FuncQueueFull)
        }
    }

    fn scaling_rx(&mut self, _rx_buf: &[u32]) -> Result<(), IssiError> {
        Ok(())
    }

    fn scaling_tx(&mut self, tx_buf: &mut [u32]) -> Result<(usize, usize), IssiError> {
        // Copy each byte from the shared buffer into the DMA/PDC buffer
        // The DMA format encodes the CS and last byte in a transaction
        let mut pos = 0;
        for (chip, chip_buf) in self.page_buf.scaling.into_iter().enumerate() {
            let cs = self.cs[chip];

            // Setup scaling page
            tx_buf[pos] = atsam4_var_spi(Page::Scaling as u8, cs, false);
            pos += 1;

            // First register (always 0x01)
            tx_buf[pos] = atsam4_var_spi(ISSI_PAGE_START, cs, false);
            pos += 1;

            // Handle most of the bytes
            let mut bytes = chip_buf.chunks_exact(chip_buf.len() - 1);
            for byte in bytes.next().unwrap() {
                tx_buf[pos] = atsam4_var_spi(*byte, cs, false);
                pos += 1;
            }
            // Final byte (lastxfer)
            tx_buf[pos] = atsam4_var_spi(bytes.remainder()[0], cs, true);
            pos += 1;
        }

        // Returns the total size of the DMA buffer to transfer
        self.last_rx_len = 0;
        Ok((0, pos))
    }

    pub fn pwm(&mut self) -> Result<(), IssiError> {
        if self.func_queue.enqueue(Function::Pwm).is_ok() {
            defmt::trace!("pwm");
            Ok(())
        } else {
            Err(IssiError::FuncQueueFull)
        }
    }

    fn pwm_rx(&mut self, _rx_buf: &[u32]) -> Result<(), IssiError> {
        Ok(())
    }

    fn pwm_tx(&mut self, tx_buf: &mut [u32]) -> Result<(usize, usize), IssiError> {
        // Copy each byte from the shared buffer into the DMA/PDC buffer
        // The DMA format encodes the CS and last byte in a transaction
        let mut pos = 0;
        for (chip, chip_buf) in self.page_buf.pwm.into_iter().enumerate() {
            let cs = self.cs[chip];

            // Setup pwm page
            tx_buf[pos] = atsam4_var_spi(Page::Pwm as u8, cs, false);
            pos += 1;

            // First register (always 0x01)
            tx_buf[pos] = atsam4_var_spi(ISSI_PAGE_START, cs, false);
            pos += 1;

            // Handle most of the bytes
            let mut bytes = chip_buf.chunks_exact(chip_buf.len() - 1);
            for byte in bytes.next().unwrap() {
                tx_buf[pos] = atsam4_var_spi(*byte, cs, false);
                pos += 1;
            }
            // Final byte (lastxfer)
            tx_buf[pos] = atsam4_var_spi(bytes.remainder()[0], cs, true);
            pos += 1;
        }

        // Returns the total size of the DMA buffer to transfer
        self.last_rx_len = 0;
        Ok((0, pos))
    }

    /// Enable LEDs on next process loop
    /// (Software Shutdown)
    pub fn enable(&mut self) -> Result<(), IssiError> {
        self.enable = true;
        self.software_shutdown()
    }

    /// Disable LEDs on next process loop
    /// (Software Shutdown)
    pub fn disable(&mut self) -> Result<(), IssiError> {
        self.enable = false;
        self.software_shutdown()
    }

    /// Toggle LEDs on next process loop
    /// (Software Shutdown)
    pub fn toggle(&mut self) -> Result<bool, IssiError> {
        self.enable = !self.enable;
        self.software_shutdown()?;
        Ok(self.enable)
    }

    /// LED status
    pub fn enabled(&self) -> bool {
        self.enable
    }

    fn software_shutdown(&mut self) -> Result<(), IssiError> {
        if self.func_queue.enqueue(Function::SoftwareShutdown).is_ok() {
            defmt::trace!("software_shutdown: {:?}", self.enable);
            Ok(())
        } else {
            Err(IssiError::FuncQueueFull)
        }
    }

    fn software_shutdown_rx(&mut self, _rx_buf: &[u32]) -> Result<(), IssiError> {
        Ok(())
    }

    fn software_shutdown_tx(&mut self, tx_buf: &mut [u32]) -> Result<(usize, usize), IssiError> {
        let pos = if self.enable {
            // Disable software shutdown
            atsam4_reg_sync!(tx_buf, 0, &self.cs, Page::Config as u8, 0x00, 0x09)
        } else {
            // Enable software shutdown
            atsam4_reg_sync!(tx_buf, 0, &self.cs, Page::Config as u8, 0x00, 0x08)
        };
        self.last_rx_len = 0;
        Ok((0, pos))
    }

    /// Increase brightness
    /// Minimum value: 0x00
    /// Maximum value: 0xFF
    pub fn brightness_increase(&mut self, inc: u8) -> Result<u8, IssiError> {
        let val = if inc as u16 + self.current_global_brightness as u16 > 0xFF {
            0xFF
        } else {
            self.current_global_brightness + inc
        };
        self.brightness_set(val)?;
        Ok(val)
    }

    /// Decrease brightness
    /// Minimum value: 0x00
    /// Maximum value: 0xFF
    pub fn brightness_decrease(&mut self, dec: u8) -> Result<u8, IssiError> {
        let val = if self.current_global_brightness as i16 - (dec as i16) < 0 {
            0x0
        } else {
            self.current_global_brightness - dec
        };
        self.brightness_set(val)?;
        Ok(val)
    }

    /// Set brightness
    pub fn brightness_set(&mut self, val: u8) -> Result<u8, IssiError> {
        self.current_global_brightness = val;
        if self.func_queue.enqueue(Function::Brightness).is_ok() {
            defmt::trace!("brightness_set: {:?}", self.current_global_brightness);
            Ok(val)
        } else {
            Err(IssiError::FuncQueueFull)
        }
    }

    fn brightness_set_rx(&mut self, _rx_buf: &[u32]) -> Result<(), IssiError> {
        Ok(())
    }

    fn brightness_set_tx(&mut self, tx_buf: &mut [u32]) -> Result<(usize, usize), IssiError> {
        let pos = atsam4_reg_sync!(
            tx_buf,
            0,
            &self.cs,
            Page::Config as u8,
            0x01,
            self.current_global_brightness
        );
        self.last_rx_len = 0;
        Ok((0, pos))
    }

    /// Reset brightness to default value
    pub fn brightness_reset(&mut self) -> Result<u8, IssiError> {
        self.brightness_set(self.initial_global_brightness)?;
        Ok(self.initial_global_brightness)
    }

    /// Current brightness
    pub fn brightness(&self) -> u8 {
        self.current_global_brightness
    }

    /// Open Circuit Detect Setup
    /// Configures registers and does an open circuit detect
    /// Must wait at least 750 us after the registers are set before reading
    pub fn open_circuit_detect_setup(&mut self) -> Result<(), IssiError> {
        if self.func_queue.capacity() - self.func_queue.len() < 3 {
            return Err(IssiError::FuncQueueFull);
        }
        // Set scaling and pwm to max
        self.scale_pwm_max()?;

        if self
            .func_queue
            .enqueue(Function::OpenCircuitDetectSetup)
            .is_ok()
        {
            defmt::trace!("open_circuit_detect_setup");
            Ok(())
        } else {
            Err(IssiError::FuncQueueFull)
        }
    }

    /// Open Circuit Detect Read
    /// Reads the open circuit detect registers into memory.
    ///
    /// Use open_circuit_lookup() or open_circuit_raw() to read the values.
    /// Must wait at least 750 us after configuring the registers before reading
    pub fn open_circuit_detect_read(&mut self) -> Result<(), IssiError> {
        if self.func_queue.capacity() - self.func_queue.len() < 2 {
            return Err(IssiError::FuncQueueFull);
        }
        self.func_queue
            .enqueue(Function::OpenCircuitDetectRead)
            .map_err(|_| IssiError::FuncQueueFull)?;
        self.reset()?;
        self.open_detect_ready = false;
        Ok(())
    }

    fn open_circuit_detect_setup_rx(&mut self, _rx_buf: &[u32]) -> Result<(), IssiError> {
        defmt::trace!("open_circuit_detect_setup_rx");
        // Nothing to do
        Ok(())
    }

    fn open_circuit_detect_setup_tx(
        &mut self,
        tx_buf: &mut [u32],
    ) -> Result<(usize, usize), IssiError> {
        let chips = &self.cs.clone();
        let pos = 0;

        // Normal operation
        let pos = atsam4_reg_sync!(tx_buf, pos, chips, Page::Config as u8, 0x00, 0x0B);

        // Set (GCC) Global Current Control (needed for accurate readings)
        let pos = atsam4_reg_sync!(tx_buf, pos, chips, Page::Config as u8, 0x01, 0x0F);

        // Disable pull resistors
        let pos = atsam4_reg_sync!(tx_buf, pos, chips, Page::Config as u8, 0x02, 0x00);

        // Set OSD to open detection
        let pos = atsam4_reg_sync!(tx_buf, pos, chips, Page::Config as u8, 0x00, 0x0B);

        defmt::trace!("open_circuit_detect_setup_tx: {:?} - {:X}", pos, tx_buf);
        self.last_rx_len = 0;
        Ok((0, pos))
    }

    fn open_circuit_detect_read_rx(&mut self, rx_buf: &[u32]) -> Result<(), IssiError> {
        for (pos, word) in rx_buf[..self.last_rx_len].iter().enumerate() {
            let chip = pos / (ISSI_OPEN_REG_LEN + 2);
            let pos = pos - chip * (ISSI_OPEN_REG_LEN + 2);
            let (data, _, _) = atsam4_var_data(*word);
            // First three bytes for each chip are ignored (spi read setup)
            if pos >= 2 {
                self.open_detect[chip][pos - 2] = data;
            }
        }
        defmt::trace!("Open detect: {:X}", self.open_detect);
        self.open_detect_ready = true;
        Ok(())
    }

    fn openshort_circuit_detect_read_tx(
        &mut self,
        tx_buf: &mut [u32],
    ) -> Result<(usize, usize), IssiError> {
        let required = CHIPS * (ISSI_OPEN_REG_LEN + 2);
        if tx_buf.len() < required {
            return Err(IssiError::PdcBufferTooSmall(required, tx_buf.len()));
        }

        let mut pos = 0;
        for cs in self.cs {
            tx_buf[pos] = atsam4_var_spi(Page::Config as u8 | ISSI_SPI_READ_BIT, cs, false);
            tx_buf[pos + 1] = atsam4_var_spi(ISSI_OPEN_REG_START, cs, false);
            pos += 2;

            // Clock out every status register before releasing this chip select.
            let registers = &mut tx_buf[pos..pos + ISSI_OPEN_REG_LEN];
            registers.fill(atsam4_var_spi(0, cs, false));
            registers[ISSI_OPEN_REG_LEN - 1] = atsam4_var_spi(0, cs, true);
            pos += ISSI_OPEN_REG_LEN;
        }

        // Set total length to read + register setup
        self.last_rx_len = pos;
        Ok((pos, pos))
    }

    /// Short Circuit Detect Setup
    /// Configures registers and does a short circuit detect
    /// Must wait at least 750 us after the registers are set before reading
    pub fn short_circuit_detect_setup(&mut self) -> Result<(), IssiError> {
        if self.func_queue.capacity() - self.func_queue.len() < 3 {
            return Err(IssiError::FuncQueueFull);
        }
        // Set scaling and pwm to max
        self.scale_pwm_max()?;

        if self
            .func_queue
            .enqueue(Function::ShortCircuitDetectSetup)
            .is_ok()
        {
            defmt::trace!("short_circuit_detect_setup");
            Ok(())
        } else {
            Err(IssiError::FuncQueueFull)
        }
    }

    /// Short Circuit Detect Read
    /// Reads the short circuit detect registers into memory.
    ///
    /// Use short_circuit_lookup() or short_circuit_raw() to read the values.
    /// Must wait at least 750 us after configuring the registers before reading
    pub fn short_circuit_detect_read(&mut self) -> Result<(), IssiError> {
        if self.func_queue.capacity() - self.func_queue.len() < 2 {
            return Err(IssiError::FuncQueueFull);
        }
        self.func_queue
            .enqueue(Function::ShortCircuitDetectRead)
            .map_err(|_| IssiError::FuncQueueFull)?;
        self.reset()?;
        self.short_detect_ready = false;
        Ok(())
    }

    fn short_circuit_detect_setup_rx(&mut self, _rx_buf: &[u32]) -> Result<(), IssiError> {
        defmt::trace!("short_circuit_detect_setup_rx");
        // Nothing to do
        Ok(())
    }

    fn short_circuit_detect_setup_tx(
        &mut self,
        tx_buf: &mut [u32],
    ) -> Result<(usize, usize), IssiError> {
        let chips = &self.cs.clone();
        let pos = 0;

        // Normal operation
        let pos = atsam4_reg_sync!(tx_buf, pos, chips, Page::Config as u8, 0x00, 0x0B);

        // Set (GCC) Global Current Control (needed for accurate readings)
        let pos = atsam4_reg_sync!(tx_buf, pos, chips, Page::Config as u8, 0x01, 0x0F);

        // Set pull down resistors
        let pos = atsam4_reg_sync!(tx_buf, pos, chips, Page::Config as u8, 0x02, 0x00);

        // Set OSD to short detection
        let pos = atsam4_reg_sync!(tx_buf, pos, chips, Page::Config as u8, 0x00, 0x0D);

        self.last_rx_len = 0;
        Ok((0, pos))
    }

    fn short_circuit_detect_read_rx(&mut self, rx_buf: &[u32]) -> Result<(), IssiError> {
        for (pos, word) in rx_buf[..self.last_rx_len].iter().enumerate() {
            let chip = pos / (ISSI_OPEN_REG_LEN + 2);
            let pos = pos - chip * (ISSI_OPEN_REG_LEN + 2);
            let (data, _, _) = atsam4_var_data(*word);
            // First three bytes for each chip are ignored (spi read setup)
            if pos >= 2 {
                self.short_detect[chip][pos - 2] = data;
            }
        }
        defmt::trace!("Short detect: {:X}", self.short_detect);
        self.short_detect_ready = true;
        Ok(())
    }

    /// Can be used to find open circuit channel positions after calling open_detect()
    pub fn open_circuit_lookup(&self, chip: usize, ch: usize) -> Result<bool, IssiError> {
        if self.open_detect_ready {
            Ok((self.open_detect[chip][ch / 8] >> (ch % 8)) & 0x01 == 0x01)
        } else {
            Err(IssiError::OpenDetectNotReady)
        }
    }

    /// Raw data lookup for open circuit detections
    pub fn open_circuit_raw(&self) -> Result<[[u8; ISSI_OPEN_REG_LEN]; CHIPS], IssiError> {
        if self.open_detect_ready {
            Ok(self.open_detect)
        } else {
            Err(IssiError::OpenDetectNotReady)
        }
    }

    /// Can be used to find short circuit channel positions after calling short_detect()
    pub fn short_circuit_lookup(&self, chip: usize, ch: usize) -> Result<bool, IssiError> {
        if self.short_detect_ready {
            Ok((self.short_detect[chip][ch / 8] >> (ch % 8)) & 0x01 == 0x01)
        } else {
            Err(IssiError::ShortDetectNotReady)
        }
    }

    /// Raw data lookup for short circuit detections
    pub fn short_circuit_raw(&self) -> Result<[[u8; ISSI_OPEN_REG_LEN]; CHIPS], IssiError> {
        if self.short_detect_ready {
            Ok(self.short_detect)
        } else {
            Err(IssiError::ShortDetectNotReady)
        }
    }

    /// Set scaling and pwm registers to 0xFF for all channels
    /// This is used by the open and short detection features
    fn scale_pwm_max(&mut self) -> Result<(), IssiError> {
        for chip in 0..CHIPS {
            self.page_buf.scaling[chip].fill(0xff);
            self.page_buf.pwm[chip].fill(0xff);
        }
        // Enqueue scaling and pwm updates
        self.pwm()?;
        self.scaling()?;

        Ok(())
    }
}

/// Non-optimized single chip driver
/// Very basic, must handle each chip separately at a higher level
///
/// ```ignore
/// use is31fl3743b::Is31fl3743b;
///
///
/// fn test() {
///     // ... Continued ...
///
///     let wdrbt = false; // Wait data read before transfer enabled
///     let llb = false; // Local loopback
///                  // Cycles to delay between consecutive transfers
///     let dlybct = 0; // No delay
///     let mut spi = SpiMaster::<SpiU8>::new(
///         cx.device.SPI,
///         clocks.peripheral_clocks.spi.into_enabled_clock(),
///         pins.spi_miso,
///         pins.spi_mosi,
///         pins.spi_sck,
///         atsam4_hal::spi::PeripheralSelectMode::Variable,
///         wdrbt,
///         llb,
///         dlybct,
///     );
///
///     // Setup each CS channel
///     let mode = atsam4_hal::spi::spi::MODE_3;
///     let csa = atsam4_hal::spi::ChipSelectActive::ActiveAfterTransfer;
///     let bits = atsam4_hal::spi::BitWidth::Width8Bit;
///     let baud = atsam4_hal::spi::Hertz(12_000_000_u32);
///     // Cycles to delay from CS to first valid SPCK
///     let dlybs = 0; // Half an SPCK clock period
///     let cs_settings =
///     atsam4_hal::spi::ChipSelectSettings::new(mode, csa, bits, baud, dlybs, dlybct);
///     for i in 0..ISSI_DRIVER_CHIPS {
///         spi.cs_setup(i, cs_settings.clone()).unwrap();
///     }
///
///     // Setup ISSI LED Driver
///     let issi_default_brightness = 255; // TODO compile-time configuration + flash default
///     let issi_default_enable = true; // TODO compile-time configuration + flash default
///     let mut issi = Is31fl3743bAtsam4Dma::new(
///         issi_default_brightness,
///         issi_default_enable,
///     );
///
///     // Start ISSI LED Driver initialization
///     issi.reset().unwrap();
///     issi.pwm(spi, 0x01, [0xFF, 0xFF, 0xFF]).unwrap();
///     issi.scaling(spi, 0x01, [0xFF, 0xFF, 0xFF]).unwrap();
///
///     // ... Continued ...
/// }
///
/// // SPI Interrupt
/// #[task(binds = SPI, priority = 12, shared = [issi, spi, spi_rxtx])]
/// fn spi(mut cx: spi::Context) {
///     let mut issi = cx.shared.issi;
///     let mut spi_rxtx = cx.shared.spi_rxtx;
///
///     spi_rxtx.lock(|spi_rxtx| {
///         // Retrieve DMA buffer
///         if let Some(spi_buf) = spi_rxtx.take() {
///             let ((rx_buf, tx_buf), spi) = spi_buf.wait();
///
///             issi.lock(|issi| {
///                 // Process Rx buffer if applicable
///                 issi.rx_function(rx_buf).unwrap();
///
///                 // Prepare the next DMA transaction
///                 if let Ok((rx_len, tx_len)) = issi.tx_function(tx_buf) {
///                     spi_rxtx.replace(spi.read_write_len(rx_buf, rx_len, tx_buf, tx_len));
///                 } else {
///                     // Disable PDC
///                     let mut spi = spi.revert();
///                     spi.disable_txbufe_interrupt();
///
///                     // No more transactions ready, park spi peripheral and buffers
///                     cx.shared.spi.lock(|spi_periph| {
///                         spi_periph.replace((spi, rx_buf, tx_buf));
///                     });
///                 }
///             });
///         }
///     });
/// }
///
/// /// Instead of controlling CS using GPIO pins
/// /// we use lastxfer to deassert CS after each transfer.
/// /// This is unfortunately not part of embedded-hal so we need to implement it ourselves.
/// /// Depending on the SPI implementation, you may need to re-enable the CS as well.
/// fn deassert_cs(spi: &mut SpiMaster::<SpiU8>) {
///     spi.lastxfer(true);
/// }
/// ```
pub struct Is31fl3743b<FRAMESIZE> {
    /// Default LED brightness, used during initialization
    initial_global_brightness: u8,
    /// Chip enable flag (used to power down the chips; often used for powersaving)
    enable: bool,
    framesize: PhantomData<FRAMESIZE>,
}

impl<FRAMESIZE> Is31fl3743b<FRAMESIZE>
where
    u8: From<FRAMESIZE>,
{
    pub fn new(initial_global_brightness: u8, enable: bool) -> Self {
        Is31fl3743b {
            initial_global_brightness,
            enable,
            framesize: PhantomData,
        }
    }

    /// Initializes/Resets state of ISSI chip
    pub fn reset<SPIM>(
        &self,
        spi: &mut SPIM,
        deassert_cs: fn(&mut SPIM),
        follower: bool,
    ) -> Result<(), IssiError>
    where
        FRAMESIZE: From<u8>,
        SPIM: spi::FullDuplex<FRAMESIZE>,
    {
        defmt::trace!("Resetting ISSI chip");
        // Clear LED pages
        // Call reset to clear all register (on all chips)
        self.write_reg(spi, deassert_cs, Page::Config, 0x2F, 0xAE)?;

        // Reset the global brightness
        self.write_reg(
            spi,
            deassert_cs,
            Page::Config,
            0x01,
            self.initial_global_brightness,
        )?;

        // Enable pull-up and pull-down anti-ghosting registers
        // TODO: Make configurable
        self.write_reg(spi, deassert_cs, Page::Config, 0x02, 0x33)?;

        // Set temperature roll-off
        // TODO: Make configurable
        self.write_reg(spi, deassert_cs, Page::Config, 0x24, 0x00)?;

        if follower {
            // Follower/slave sync
            // TODO: Make spread specture configurable
            self.write_reg(spi, deassert_cs, Page::Config, 0x25, 0x80)?;
        } else {
            // Setup ISSI sync and spread spectrum function
            // XXX (HaaTa); The last chip is used as it is the last chip all of the frame data is sent to
            // This is imporant as it may take more time to send the packet than the ISSI chip can handle
            // between frames.
            // TODO: Make spread specture configurable
            self.write_reg(spi, deassert_cs, Page::Config, 0x25, 0xC0)?;
        }

        // Disable software shutdown (if LEDs are enabled)
        if self.enable {
            self.write_reg(spi, deassert_cs, Page::Config, 0x00, 0x09)?;
        }

        Ok(())
    }

    /// Write ISSI register through SPI master interface
    fn write_reg<SPIM>(
        &self,
        spi: &mut SPIM,
        deassert_cs: fn(&mut SPIM),
        page: Page,
        addr: u8,
        val: u8,
    ) -> Result<(), IssiError>
    where
        FRAMESIZE: From<u8>,
        SPIM: spi::FullDuplex<FRAMESIZE>,
    {
        defmt::trace!("Writing ISSI register: {:?} {:02X} {:02X}", page, addr, val);
        // Write Page
        self.spi_send(spi, page as u8)?;
        let _ = self.spi_read(spi)?; // Dummy read

        // Write Address Reg
        self.spi_send(spi, addr)?;
        let _ = self.spi_read(spi)?; // Dummy read

        // Write Value
        self.spi_send(spi, val)?;
        let _ = self.spi_read(spi)?; // Dummy read

        // Close transaction
        deassert_cs(spi);
        Ok(())
    }

    /// Write ISSI register through SPI master interface using a buffer
    /// (more efficient than setting up each register due to auto-increment).
    fn write_buffer<SPIM>(
        &self,
        spi: &mut SPIM,
        deassert_cs: fn(&mut SPIM),
        page: Page,
        start_addr: u8,
        buf: &[u8],
    ) -> Result<(), IssiError>
    where
        FRAMESIZE: From<u8>,
        SPIM: spi::FullDuplex<FRAMESIZE>,
    {
        defmt::trace!("Writing ISSI buffer: {} {} {}", page, start_addr, buf);
        // Write Page
        self.spi_send(spi, page as u8)?;
        let _ = self.spi_read(spi)?; // Dummy read

        // Write Address Reg
        self.spi_send(spi, start_addr)?;
        let _ = self.spi_read(spi)?; // Dummy read

        // Write buffer
        for byte in buf {
            self.spi_send(spi, *byte)?;
            let _ = self.spi_read(spi)?; // Dummy read
        }

        // Close transaction
        deassert_cs(spi);
        Ok(())
    }

    /*
    /// Read ISSI register through SPI master interface
    fn read_reg<SPIM>(&self, spi: &mut SPIM, deassert_cs: fn(&mut SPIM), page: Page, addr: u8) -> Result<u8, IssiError>
    where
        SPIM: spi::FullDuplex<FRAMESIZE>,
    {
        defmt::trace!("Reading ISSI register: {:?} {:02X}", page, addr);
        // Write Page
        self.spi_send(spi, page as u8 | ISSI_SPI_READ_BIT)?;
        let _ = self.spi_read(spi)?; // Dummy read

        // Write Address Reg
        self.spi_send(spi, addr)?;
        let _ = self.spi_read(spi)?; // Dummy read

        // Read
        self.spi_send(spi, 0x00)?; // Dummy write
        let val = self.spi_read(spi)?;

        // Close transaction
        deassert_cs(spi);
        Ok(val)
    }
    */

    /// Read ISSI register through SPI master interface
    /// (more efficient than setting up each register due to auto-increment).
    fn read_buffer<const LEN: usize, SPIM>(
        &self,
        spi: &mut SPIM,
        deassert_cs: fn(&mut SPIM),
        page: Page,
        start_addr: u8,
    ) -> Result<[u8; LEN], IssiError>
    where
        FRAMESIZE: From<u8>,
        SPIM: spi::FullDuplex<FRAMESIZE>,
    {
        defmt::trace!("Reading ISSI buffer: {} {}", page, start_addr);
        // Write Page
        self.spi_send(spi, page as u8 | ISSI_SPI_READ_BIT)?;
        let _ = self.spi_read(spi)?; // Dummy read

        // Write Address Reg
        self.spi_send(spi, start_addr)?;
        let _ = self.spi_read(spi)?; // Dummy read

        // Read into buffer
        let mut buf: [u8; LEN] = [0; LEN];
        for val in buf.iter_mut().take(LEN) {
            self.spi_send(spi, 0x00)?; // Dummy write
            *val = self.spi_read(spi)?;
        }

        // Close transaction
        deassert_cs(spi);
        Ok(buf)
    }

    /// Simplifies SPI master writes for this driver
    fn spi_send<SPIM>(&self, spi: &mut SPIM, val: u8) -> Result<(), IssiError>
    where
        FRAMESIZE: From<u8>,
        SPIM: spi::FullDuplex<FRAMESIZE>,
    {
        while let Err(e) = spi.send(val.into()) {
            match e {
                nb::Error::WouldBlock => {
                    continue;
                }
                _ => {
                    return Err(IssiError::SpiError);
                }
            }
        }
        Ok(())
    }

    /// Simplifies SPI master reads for this driver
    fn spi_read<SPIM>(&self, spi: &mut SPIM) -> Result<u8, IssiError>
    where
        FRAMESIZE: From<u8>,
        SPIM: spi::FullDuplex<FRAMESIZE>,
    {
        loop {
            match spi.read() {
                Ok(val) => {
                    return Ok(val.into());
                }
                Err(nb::Error::WouldBlock) => {
                    continue;
                }
                Err(_e) => {
                    return Err(IssiError::SpiError);
                }
            }
        }
    }

    /// Write to PWM registers
    pub fn pwm<SPIM>(
        &self,
        spi: &mut SPIM,
        deassert_cs: fn(&mut SPIM),
        start_addr: u8,
        buf: &[u8],
    ) -> Result<(), IssiError>
    where
        FRAMESIZE: From<u8>,
        SPIM: spi::FullDuplex<FRAMESIZE>,
    {
        defmt::trace!("Writing PWM: {} {}", start_addr, buf);
        self.write_buffer(spi, deassert_cs, Page::Pwm, start_addr, buf)
    }

    /// Write to Scaling registers
    pub fn scaling<SPIM>(
        &self,
        spi: &mut SPIM,
        deassert_cs: fn(&mut SPIM),
        start_addr: u8,
        buf: &[u8],
    ) -> Result<(), IssiError>
    where
        FRAMESIZE: From<u8>,
        SPIM: spi::FullDuplex<FRAMESIZE>,
    {
        defmt::trace!("Writing Scaling: {} {}", start_addr, buf);
        self.write_buffer(spi, deassert_cs, Page::Scaling, start_addr, buf)
    }

    /// Write global brightness register
    pub fn global_brightness<SPIM>(
        &self,
        spi: &mut SPIM,
        deassert_cs: fn(&mut SPIM),
        val: u8,
    ) -> Result<(), IssiError>
    where
        FRAMESIZE: From<u8>,
        SPIM: spi::FullDuplex<FRAMESIZE>,
    {
        defmt::trace!("Writing Global Brightness: {}", val);
        self.write_reg(spi, deassert_cs, Page::Config, 0x01, val)
    }

    /// Setup for detection functions (short + open)
    fn detect_setup<SPIM>(
        &self,
        spi: &mut SPIM,
        deassert_cs: fn(&mut SPIM),
    ) -> Result<(), IssiError>
    where
        FRAMESIZE: From<u8>,
        SPIM: spi::FullDuplex<FRAMESIZE>,
    {
        defmt::trace!("Detect setup");
        // Set to normal mode
        self.write_reg(spi, deassert_cs, Page::Config, 0x00, 0x09)?;

        // Set PWM channels to 0xFF
        for i in 0x01..=ISSI_PAGE_LEN {
            self.write_reg(spi, deassert_cs, Page::Pwm, i as u8, 0xFF)?;
        }

        // Set Scaling channels to 0xFF
        for i in 0x01..=ISSI_PAGE_LEN {
            self.write_reg(spi, deassert_cs, Page::Scaling, i as u8, 0xFF)?;
        }

        // Set (GCC) Global Current Control (needed for accurate readings)
        self.write_reg(spi, deassert_cs, Page::Config, 0x01, 0x0F)?;

        // Set pull down resistors
        self.write_reg(spi, deassert_cs, Page::Config, 0x02, 0x00)?;

        Ok(())
    }

    /// Setup open detect
    /// Must delay 1 ms before reading the result
    pub fn open_detect_setup<SPIM>(
        &self,
        spi: &mut SPIM,
        deassert_cs: fn(&mut SPIM),
    ) -> Result<(), IssiError>
    where
        FRAMESIZE: From<u8>,
        SPIM: spi::FullDuplex<FRAMESIZE>,
    {
        defmt::trace!("Open detect setup");
        // Setup detection
        self.detect_setup(spi, deassert_cs)?;

        // Set OSD to open detection
        self.write_reg(spi, deassert_cs, Page::Config, 0x00, 0x0B)?;

        Ok(())
    }

    /// Setup short detect
    /// Must delay 1 ms before reading the result
    pub fn short_detect_setup<SPIM>(
        &self,
        spi: &mut SPIM,
        deassert_cs: fn(&mut SPIM),
    ) -> Result<(), IssiError>
    where
        FRAMESIZE: From<u8>,
        SPIM: spi::FullDuplex<FRAMESIZE>,
    {
        defmt::trace!("Short detect setup");
        // Setup detection
        self.detect_setup(spi, deassert_cs)?;

        // Set OSD to short detection
        self.write_reg(spi, deassert_cs, Page::Config, 0x00, 0x0D)?;

        Ok(())
    }

    /// Retrieve the data after short or open detection has been enabled
    /// (must wait at least 1 ms before attempting to read).
    pub fn detect_finalize<SPIM>(
        &self,
        spi: &mut SPIM,
        deassert_cs: fn(&mut SPIM),
    ) -> Result<[u8; ISSI_OPEN_REG_LEN], IssiError>
    where
        FRAMESIZE: From<u8>,
        SPIM: spi::FullDuplex<FRAMESIZE>,
    {
        defmt::trace!("Detect finalize");
        // Read data
        let buf: [u8; ISSI_OPEN_REG_LEN] =
            self.read_buffer(spi, deassert_cs, Page::Config, ISSI_OPEN_REG_START)?;
        defmt::info!("Detect: {:?}", buf);
        Ok(buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dma_detection_reads_all_registers_for_each_chip() {
        const WORDS_PER_CHIP: usize = ISSI_OPEN_REG_LEN + 2;
        const WORDS: usize = 2 * WORDS_PER_CHIP;
        let mut driver = Is31fl3743bAtsam4Dma::<2, 8>::new([0, 1], 128, true);
        assert_eq!(
            driver.open_circuit_raw(),
            Err(IssiError::OpenDetectNotReady)
        );
        assert_eq!(
            driver.short_circuit_raw(),
            Err(IssiError::ShortDetectNotReady)
        );

        let mut tx = [0; 512];
        driver.open_circuit_detect_setup().unwrap();
        assert_eq!(driver.pwm_page_buf()[0], [0xff; ISSI_PAGE_LEN]);
        assert_eq!(driver.scaling_page_buf()[1], [0xff; ISSI_PAGE_LEN]);
        assert_eq!(driver.tx_function(&mut tx).unwrap().0, 0);
        driver.rx_function(&[]).unwrap();
        driver.open_circuit_detect_read().unwrap();
        // The read operation itself follows the queued setup operations.
        loop {
            let (receive, send) = driver.tx_function(&mut tx).unwrap();
            if receive > 0 {
                assert_eq!((receive, send), (WORDS, WORDS));
                break;
            }
            driver.rx_function(&[]).unwrap();
        }
        for (chip, frame) in tx.as_chunks::<WORDS_PER_CHIP>().0[..2].iter().enumerate() {
            assert_eq!(atsam4_var_data(frame[0]), (0xd2, chip as u8, false));
            assert_eq!(atsam4_var_data(frame[1]), (0x03, chip as u8, false));
            assert_eq!(
                atsam4_var_data(frame[WORDS_PER_CHIP - 1]),
                (0, chip as u8, true)
            );
        }

        let mut rx = [0; WORDS];
        rx[WORDS_PER_CHIP - 1] = 0x80;
        rx[WORDS_PER_CHIP + 2] = 0x01;
        assert_eq!(
            driver.rx_function(&rx[..WORDS - 1]),
            Err(IssiError::PdcBufferTooSmall(WORDS, WORDS - 1))
        );
        driver.rx_function(&rx).unwrap();
        assert_eq!(driver.open_circuit_lookup(0, 255), Ok(true));
        assert_eq!(driver.open_circuit_lookup(1, 0), Ok(true));
        assert_eq!(driver.open_circuit_lookup(0, 0), Ok(false));
        let (_, reset_words) = driver.tx_function(&mut tx).unwrap();
        assert!(reset_words > 0);
        assert_eq!(atsam4_var_data(tx[1]).0, 0x2f);
        driver.rx_function(&[]).unwrap();
        assert_eq!(driver.tx_function(&mut tx), Err(IssiError::FuncQueueEmpty));
    }

    #[derive(Default)]
    struct MockSpi {
        bytes: heapless::Vec<u8, 2048>,
        transactions: usize,
        read_calls: usize,
        fail_send: bool,
        fail_read: bool,
        wait_send: bool,
        wait_read: bool,
    }

    impl spi::FullDuplex<u8> for MockSpi {
        type Error = ();

        fn read(&mut self) -> nb::Result<u8, Self::Error> {
            if core::mem::take(&mut self.wait_read) {
                return Err(nb::Error::WouldBlock);
            }
            if self.fail_read {
                return Err(nb::Error::Other(()));
            }
            self.read_calls += 1;
            Ok(self.read_calls as u8)
        }

        fn send(&mut self, byte: u8) -> nb::Result<(), Self::Error> {
            if core::mem::take(&mut self.wait_send) {
                return Err(nb::Error::WouldBlock);
            }
            if self.fail_send {
                return Err(nb::Error::Other(()));
            }
            self.bytes.push(byte).map_err(|_| nb::Error::Other(()))
        }
    }

    impl MockSpi {
        fn close(&mut self) {
            self.transactions += 1;
        }
    }

    #[test]
    fn blocking_spi_programs_registers_and_propagates_bus_errors() {
        let driver = Is31fl3743b::<u8>::new(88, true);
        let mut spi = MockSpi {
            wait_read: true,
            wait_send: true,
            ..MockSpi::default()
        };
        driver.reset(&mut spi, MockSpi::close, true).unwrap();
        assert_eq!(&spi.bytes[..6], &[0x52, 0x2f, 0xae, 0x52, 0x01, 88]);
        assert_eq!(&spi.bytes[12..18], &[0x52, 0x25, 0x80, 0x52, 0x00, 0x09]);
        assert_eq!(spi.transactions, 6);

        spi.bytes.clear();
        driver.reset(&mut spi, MockSpi::close, false).unwrap();
        assert_eq!(&spi.bytes[12..15], &[0x52, 0x25, 0xc0]);
        spi.bytes.clear();
        driver.pwm(&mut spi, MockSpi::close, 1, &[3, 5]).unwrap();
        driver.scaling(&mut spi, MockSpi::close, 6, &[7]).unwrap();
        driver
            .global_brightness(&mut spi, MockSpi::close, 10)
            .unwrap();
        assert_eq!(&spi.bytes[..], &[0x50, 1, 3, 5, 0x51, 6, 7, 0x52, 1, 10]);

        for (open, value) in [(true, 0x0b), (false, 0x0d)] {
            spi = MockSpi::default();
            if open {
                driver.open_detect_setup(&mut spi, MockSpi::close).unwrap();
            } else {
                driver.short_detect_setup(&mut spi, MockSpi::close).unwrap();
            }
            assert_eq!(&spi.bytes[..6], &[0x52, 0, 9, 0x50, 1, 0xff]);
            assert_eq!(&spi.bytes[spi.bytes.len() - 3..], &[0x52, 0, value]);
            assert_eq!(spi.transactions, 2 * ISSI_PAGE_LEN + 4);

            spi = MockSpi::default();
            let status = driver.detect_finalize(&mut spi, MockSpi::close).unwrap();
            assert_eq!(&spi.bytes[..2], &[0xd2, 0x03]);
            assert_eq!(status[0], 3);
            assert_eq!(status[ISSI_OPEN_REG_LEN - 1], ISSI_OPEN_REG_LEN as u8 + 2);
            assert_eq!(spi.transactions, 1);
        }

        spi.fail_read = true;
        assert_eq!(
            driver.global_brightness(&mut spi, MockSpi::close, 11),
            Err(IssiError::SpiError)
        );
        spi.fail_send = true;
        assert_eq!(
            driver.pwm(&mut spi, MockSpi::close, 1, &[3]),
            Err(IssiError::SpiError)
        );
    }

    #[test]
    fn dma_applies_brightness_shutdown_and_short_diagnostics() {
        let mut driver = Is31fl3743bAtsam4Dma::<1, 5>::new([0], 128, true);
        let mut tx = [0; 256];
        let mut next_write = |driver: &mut Is31fl3743bAtsam4Dma<1, 5>, register, expected| {
            assert_eq!(driver.tx_function(&mut tx), Ok((0, 3)));
            assert_eq!(atsam4_var_data(tx[1]).0, register);
            assert_eq!(atsam4_var_data(tx[2]).0, expected);
            driver.rx_function(&[]).unwrap();
        };

        assert_eq!(driver.brightness_increase(150), Ok(255));
        next_write(&mut driver, 1, 255);
        assert_eq!(driver.brightness_decrease(255), Ok(0));
        next_write(&mut driver, 1, 0);
        assert_eq!(driver.brightness_reset(), Ok(128));
        next_write(&mut driver, 1, 128);
        assert_eq!(driver.brightness(), 128);
        driver.disable().unwrap();
        next_write(&mut driver, 0, 8);
        assert!(!driver.enabled());
        driver.enable().unwrap();
        next_write(&mut driver, 0, 9);
        assert_eq!(driver.toggle(), Ok(false));
        next_write(&mut driver, 0, 8);

        driver.short_circuit_detect_setup().unwrap();
        for _ in 0..3 {
            driver.tx_function(&mut tx).unwrap();
            driver.rx_function(&[]).unwrap();
        }
        driver.short_circuit_detect_read().unwrap();
        assert_eq!(driver.tx_function(&mut tx), Ok((34, 34)));
        let mut rx = [0; 34];
        rx[2] = 0x08;
        driver.rx_function(&rx).unwrap();
        assert_eq!(driver.short_circuit_raw().unwrap()[0][0], 0x08);
        assert_eq!(driver.short_circuit_lookup(0, 3), Ok(true));
        driver.tx_function(&mut tx).unwrap();
        driver.rx_function(&[]).unwrap();
        assert_eq!(driver.rx_function(&[]), Err(IssiError::FuncQueueEmpty));

        for _ in 0..4 {
            driver.reset().unwrap();
        }
        assert_eq!(
            driver.short_circuit_detect_setup(),
            Err(IssiError::FuncQueueFull)
        );
        assert_eq!(
            driver.short_circuit_detect_read(),
            Err(IssiError::FuncQueueFull)
        );
        assert_eq!(driver.short_circuit_lookup(0, 3), Ok(true));
    }
}
