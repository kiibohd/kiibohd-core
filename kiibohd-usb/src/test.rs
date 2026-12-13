// Copyright 2021-2022 Jacob Alexander
//
// Licensed under the Apache License, Version 2.0, <LICENSE-APACHE or
// http://apache.org/licenses/LICENSE-2.0> or the MIT license <LICENSE-MIT or
// http://opensource.org/licenses/MIT>, at your option. This file may not be
// copied, modified, or distributed except according to those terms.

#![cfg(test)]

use crate::descriptor::{HidioReport, KeyboardNkroReport, MouseReport, SysCtrlConsumerCtrlReport};
use usbd_hid::descriptor::generator_prelude::*;

#[test]
fn test_hidio_descriptor() {
    let expected = &[
        0x06, 0x1C, 0xFF, // Usage Page (Vendor Defined 0xFF1C)
        0x0A, 0x00, 0x11, // Usage (0x1100)
        0xA1, 0x01, // Collection (Application)
        0x09, 0x01, //   Usage (output)
        0x15, 0x00, //   Logical Minimum (0)
        0x26, 0xFF, 0x00, //   Logical Maximum (255)
        0x75, 0x08, //   Report Size (8)
        0x95, 0x40, //   Report Count (64)
        0x91, 0x02, //   Output
        //               (Data,Var,Abs,No Wrap,Linear,Preferred State,No Null Position,Non-volatile)
        0x09, 0x02, //   Usage (input)
        0x81, 0x02, //   Input (Data,Var,Abs,No Wrap,Linear,Preferred State,No Null Position)
        0xC0, // End Collection
    ];
    //libc_print::libc_eprintln!("HIDIO: {:0X?}", HidioReport::desc());
    assert_eq!(HidioReport::desc(), expected);
}

#[test]
fn test_keyboard_nkro_descriptor() {
    let expected = &[
        0x05, 0x01, // Usage Page (Generic Desktop Ctrls)
        0x09, 0x06, // Usage (Keyboard)
        0xA1, 0x01, // Collection (Application)
        0x05, 0x08, //   Usage Page (LEDs)
        0x19, 0x01, //   Usage Minimum (Num Lock)
        0x29, 0x05, //   Usage Maximum (Kana)
        0x15, 0x00, //   Logical Minimum (0)
        0x25, 0x01, //   Logical Maximum (1)
        0x75, 0x01, //   Report Size (1)
        0x95, 0x08, //   Report Count (8)
        0x91, 0x02, //   Output
        //               (Data,Var,Abs,No Wrap,Linear,Preferred State,No Null Position,Non-volatile)
        0x05, 0x07, //   Usage Page (Kbrd/Keypad)
        0x19, 0x01, //   Usage Minimum (0x01)
        0x29, 0xE7, //   Usage Maximum (0xE7)
        0x95, 0xE8, //   Report Count (232)
        0x81, 0x02, //   Input
        //               (Data,Var,Abs,No Wrap,Linear,Preferred State,No Null Position)
        0xC0, // End Collection
    ];
    //libc_print::libc_println!("NKRO: {:02X?}", KeyboardNkroReport::desc());
    assert_eq!(KeyboardNkroReport::desc(), expected);
}

#[test]
fn nkro_input_serializes_only_the_full_key_bitmap() {
    let report = KeyboardNkroReport {
        leds: 0xff,
        keybitmap: core::array::from_fn(|index| index as u8),
    };
    let mut buffer = [0xff; 30];
    assert_eq!(report.serialize(&mut buffer).unwrap(), 29);
    assert_eq!(&buffer[..29], &report.keybitmap);
    assert_eq!(buffer[29], 0xff);
    assert!(report.serialize(&mut buffer[..28]).is_err());
}

#[test]
fn test_sysctrlconsumerctrl_descriptor() {
    let expected = &[
        0x05, 0x0C, // Usage Page (Consumer)
        0x09, 0x01, // Usage (Consumer Control)
        0xA1, 0x01, // Collection (Application)
        0x05, 0x0C, //   Usage Page (Consumer)
        0x19, 0x00, //   Usage Minimum (Unassigned)
        0x2A, 0x9D, 0x02, //   Usage Maximum (0x029D)
        0x15, 0x00, //   Logical Minimum (0)
        0x27, 0xFF, 0xFF, 0x00, 0x00, //   Logical Maximum (65534)
        0x75, 0x10, //   Report Size (16)
        0x95, 0x01, //   Report Count (1)
        0x81, 0x00, //   Input
        //               (Data,Array,Abs,No Wrap,Linear,Preferred State,No Null Position)
        0x05, 0x01, //   Usage Page (Generic Desktop Ctrls)
        0x19, 0x81, //   Usage Minimum (Sys Power Down)
        0x29, 0xB7, //   Usage Maximum (Sys Display LCD Autoscale)
        0x15, 0x01, //   Logical Minimum (1)
        0x26, 0xFF, 0x00, //   Logical Maximum (255)
        0x75, 0x08, //   Report Size (8)
        0x81, 0x00, //   Input
        //               (Data,Array,Abs,No Wrap,Linear,Preferred State,No Null Position)
        0xC0, // End Collection
    ];
    //libc_print::libc_println!("SysCtrlConsumerCtrl: {:02X?}", SysCtrlConsumerCtrlReport::desc());
    assert_eq!(SysCtrlConsumerCtrlReport::desc(), expected);
}

#[test]
fn test_mouse_descriptor() {
    let expected = &[
        0x05, 0x01, // Usage Page (Generic Desktop Ctrls)
        0x09, 0x02, // Usage (Mouse)
        0xA1, 0x01, // Collection (Application)
        0x09, 0x01, //   Usage (Pointer)
        0xA1, 0x00, //   Collection (Physical)
        0x05, 0x09, //     Usage Page (Button)
        0x19, 0x01, //     Usage Minimum (0x01)
        0x29, 0x08, //     Usage Maximum (0x08)
        0x15, 0x00, //     Logical Minimum (0)
        0x25, 0x01, //     Logical Maximum (1)
        0x75, 0x01, //     Report Size (1)
        0x95, 0x08, //     Report Count (8)
        0x81, 0x02, //     Input
        //                 (Data,Var,Abs,No Wrap,Linear,Preferred State,No Null Position)
        0x05, 0x01, //     Usage Page (Generic Desktop Ctrls)
        0x09, 0x30, //     Usage (X)
        0x17, 0x01, 0x80, 0xFF, 0xFF, //     Logical Minimum (-32768)
        0x26, 0xFF, 0x7F, //     Logical Maximum (32767)
        0x75, 0x10, //     Report Size (16)
        0x95, 0x01, //     Report Count (1)
        0x81, 0x06, //     Input
        //                 (Data,Var,Rel,No Wrap,Linear,Preferred State,No Null Position)
        0x09, 0x31, //     Usage (Y)
        0x81, 0x06, //     Input
        //                 (Data,Var,Rel,No Wrap,Linear,Preferred State,No Null Position)
        0x09, 0x38, //     Usage (Wheel)
        0x17, 0x81, 0xFF, 0xFF, 0xFF, //     Logical Minimum (-128)
        0x25, 0x7F, //     Logical Maximum (127)
        0x75, 0x08, //     Report Size (8)
        0x81, 0x06, //     Input
        //                 (Data,Var,Rel,No Wrap,Linear,Preferred State,No Null Position)
        0x05, 0x0C, //     Usage Page (Consumer)
        0x0A, 0x38, 0x02, //     Usage (AC Pan)
        0x81, 0x06, //     Input
        //                 (Data,Var,Rel,No Wrap,Linear,Preferred State,No Null Position)
        0xC0, //   End Collection
        0xC0, // End Collection
    ];
    //libc_print::libc_println!("Mouse: {:02X?}", MouseReport::desc());
    assert_eq!(MouseReport::desc(), expected);
}

#[cfg(feature = "mouse")]
mod reports {
    use crate::{CtrlState, HidInterface, KeyState, LedState, MouseState};
    use heapless::spsc::Queue;
    use std::{
        sync::{
            atomic::{AtomicBool, Ordering},
            Mutex,
        },
        vec::Vec,
    };
    use usb_device::{
        bus::{PollResult, UsbBus, UsbBusAllocator},
        device::{UsbDeviceBuilder, UsbVidPid},
        endpoint::{EndpointAddress, EndpointType},
        UsbDirection, UsbError,
    };
    use usbd_hid::hid_class::{HidCountryCode, HidProtocolMode, ProtocolModeConfig};

    #[derive(Default)]
    struct Bus {
        next: usize,
        packets: Mutex<Vec<Vec<u8>>>,
        blocked: AtomicBool,
    }

    impl UsbBus for Bus {
        fn alloc_ep(
            &mut self,
            direction: UsbDirection,
            address: Option<EndpointAddress>,
            _: EndpointType,
            _: u16,
            _: u8,
        ) -> usb_device::Result<EndpointAddress> {
            Ok(address.unwrap_or_else(|| {
                self.next += 1;
                EndpointAddress::from_parts(self.next, direction)
            }))
        }

        fn enable(&mut self) {}
        fn reset(&self) {}
        fn set_device_address(&self, _: u8) {}
        fn write(&self, _: EndpointAddress, bytes: &[u8]) -> usb_device::Result<usize> {
            if self.blocked.load(Ordering::Relaxed) {
                return Err(UsbError::WouldBlock);
            }
            self.packets.lock().unwrap().push(bytes.to_vec());
            Ok(bytes.len())
        }
        fn read(&self, _: EndpointAddress, _: &mut [u8]) -> usb_device::Result<usize> {
            Err(UsbError::WouldBlock)
        }
        fn set_stalled(&self, _: EndpointAddress, _: bool) {}
        fn is_stalled(&self, _: EndpointAddress) -> bool {
            false
        }
        fn suspend(&self) {}
        fn resume(&self) {}
        fn poll(&self) -> PollResult {
            PollResult::None
        }
    }

    #[test]
    fn queues_update_legacy_boot_nkro_mouse_and_control_reports() {
        let alloc = UsbBusAllocator::new(Bus::default());
        let mut keys = Queue::<_, 12>::new();
        let mut leds = Queue::<_, 3>::new();
        let mut mouse = Queue::<_, 8>::new();
        let mut ctrl = Queue::<_, 8>::new();
        let (mut keys, keys_rx) = keys.split();
        let (leds_tx, mut leds) = leds.split();
        let (mut mouse, mouse_rx) = mouse.split();
        let (mut ctrl, ctrl_rx) = ctrl.split();
        let mut hid = HidInterface::new(
            &alloc,
            HidCountryCode::NotSupported,
            keys_rx,
            leds_tx,
            mouse_rx,
            ctrl_rx,
        );
        let device = UsbDeviceBuilder::new(&alloc, UsbVidPid(0x308f, 0x0013)).build();
        for key in [0xe1, 4, 5, 6, 7, 8, 9, 10, 0xff, 4] {
            keys.enqueue(KeyState::Press(key)).unwrap();
        }
        for event in [
            MouseState::Press(2),
            MouseState::Press(9),
            MouseState::Position { x: -50, y: 63 },
            MouseState::VertWheel(1),
            MouseState::HorzWheel(-2),
        ] {
            mouse.enqueue(event).unwrap();
        }
        ctrl.enqueue(CtrlState::ConsumerCtrlPress(0xe9)).unwrap();
        ctrl.enqueue(CtrlState::SystemCtrlPress(0x82)).unwrap();
        assert!(hid.update());
        let keys_6kro = hid.kbd_6kro_report.keycodes;
        let ctrl_consumer = hid.ctrl_report.consumer_ctrl;
        assert_eq!(keys_6kro, [4, 5, 6, 7, 8, 9]);
        assert_eq!(hid.kbd_6kro_report.modifier, 2);
        assert_eq!(hid.kbd_nkro_report.keybitmap[1] & 0x02, 2);
        assert_eq!(ctrl_consumer, 0xe9);
        assert_eq!(hid.ctrl_report.system_ctrl, 0x82);
        let position = (hid.mouse_report.x, hid.mouse_report.y);
        assert_eq!(position, (-50, 63));
        assert_eq!(hid.mouse_report.buttons, 2);
        assert_eq!(hid.mouse_report.vert_wheel, 1);
        assert_eq!(hid.mouse_report.horz_wheel, -2);

        hid.set_kbd_protocol_mode(HidProtocolMode::Boot, ProtocolModeConfig::ForceBoot);
        hid.push().unwrap();
        {
            let packets = device.bus().packets.lock().unwrap();
            assert_eq!(packets[0], [2, 0, 4, 5, 6, 7, 8, 9]);
            assert_eq!(packets[1], [0xe9, 0, 0x82]);
            assert_eq!(packets[2], [2, 206, 255, 63, 0, 1, 254]);
        }
        assert!(!hid.update());
        let position = (hid.mouse_report.x, hid.mouse_report.y);
        assert_eq!(position, (0, 0));

        keys.enqueue(KeyState::Press(11)).unwrap();
        hid.update();
        hid.set_kbd_protocol_mode(HidProtocolMode::Report, ProtocolModeConfig::ForceReport);
        hid.push().unwrap();
        assert_eq!(
            device.bus().packets.lock().unwrap()[3],
            hid.kbd_nkro_report.keybitmap
        );

        keys.enqueue(KeyState::Release(0xe1)).unwrap();
        keys.enqueue(KeyState::Release(4)).unwrap();
        mouse.enqueue(MouseState::Release(2)).unwrap();
        ctrl.enqueue(CtrlState::ConsumerCtrlRelease(0xe9)).unwrap();
        ctrl.enqueue(CtrlState::SystemCtrlRelease(0x82)).unwrap();
        hid.update();
        assert_eq!(hid.kbd_6kro_report.modifier, 0);
        let keys_6kro = hid.kbd_6kro_report.keycodes;
        assert_eq!(keys_6kro, [5, 6, 7, 8, 9, 0]);
        assert_eq!(hid.mouse_report.buttons, 0);
        hid.push().unwrap();
        keys.enqueue(KeyState::Clear).unwrap();
        mouse.enqueue(MouseState::Clear).unwrap();
        ctrl.enqueue(CtrlState::Clear).unwrap();
        hid.update();
        assert_eq!(hid.kbd_nkro_report.keybitmap, [0; 29]);

        hid.kbd_led_pending = 0b10101;
        hid.queue_led_changes();
        assert_eq!(leds.dequeue(), Some(LedState::Activate(1)));
        assert_eq!(leds.dequeue(), Some(LedState::Activate(3)));
        hid.pull();
        assert_eq!(leds.dequeue(), Some(LedState::Activate(5)));
        hid.kbd_led_pending = 0;
        hid.queue_led_changes();
        assert_eq!(leds.dequeue(), Some(LedState::Deactivate(1)));
        assert_eq!(leds.dequeue(), Some(LedState::Deactivate(3)));
        hid.pull();
        assert_eq!(leds.dequeue(), Some(LedState::Deactivate(5)));
    }

    #[cfg(feature = "kll-core")]
    #[test]
    fn rtic_keyboard_reports_preserve_taps_and_modifier_holds_in_both_protocols() {
        use crate::enqueue_keyboard_event;
        use kll_core::{kll_hid::Keyboard, CapabilityEvent, CapabilityRun};
        use std::vec;

        for (protocol, config) in [
            (HidProtocolMode::Boot, ProtocolModeConfig::ForceBoot),
            (HidProtocolMode::Report, ProtocolModeConfig::ForceReport),
        ] {
            use Keyboard::{Keypad0, Keypad1, Keypad3, LeftShift, RightShift, A};
            let alloc = UsbBusAllocator::new(Bus::default());
            let mut keys = Queue::<_, 25>::new();
            let mut leds = Queue::<_, 3>::new();
            let mut mouse = Queue::<_, 8>::new();
            let mut ctrl = Queue::<_, 8>::new();
            let (mut keys, keys_rx) = keys.split();
            let (leds_tx, _) = leds.split();
            let (_, mouse_rx) = mouse.split();
            let (_, ctrl_rx) = ctrl.split();
            let mut hid = HidInterface::new(
                &alloc,
                HidCountryCode::NotSupported,
                keys_rx,
                leds_tx,
                mouse_rx,
                ctrl_rx,
            );
            let device = UsbDeviceBuilder::new(&alloc, UsbVidPid(0x308f, 0x0013)).build();
            let bus = device.bus();
            hid.set_kbd_protocol_mode(protocol, config);
            hid.push().unwrap();
            bus.packets.lock().unwrap().clear();

            let mut enqueue = |events: &[(Keyboard, bool)]| {
                for &(id, pressed) in events {
                    let state = if pressed {
                        CapabilityEvent::Initial
                    } else {
                        CapabilityEvent::Last
                    };
                    enqueue_keyboard_event(CapabilityRun::HidKeyboard { state, id }, &mut keys)
                        .unwrap();
                }
            };
            let take_reports = || {
                core::mem::take(&mut *bus.packets.lock().unwrap())
                    .into_iter()
                    .map(|packet| {
                        [A, Keypad0, Keypad1, Keypad3, LeftShift, RightShift]
                            .into_iter()
                            .filter(|&usage| {
                                let key = usage as usize;
                                match protocol {
                                    HidProtocolMode::Boot if key >= 0xe0 => {
                                        packet[0] & (1 << (key - 0xe0)) != 0
                                    }
                                    HidProtocolMode::Boot => packet[2..].contains(&(key as u8)),
                                    HidProtocolMode::Report => {
                                        packet[(key - 1) / 8] & (1 << ((key - 1) % 8)) != 0
                                    }
                                }
                            })
                            .collect::<Vec<_>>()
                    })
                    .collect::<Vec<_>>()
            };

            enqueue(&[(RightShift, true)]);
            assert!(hid.update());
            hid.push().unwrap();
            assert_eq!(take_reports(), [vec![RightShift]]);

            enqueue(&[(RightShift, true), (LeftShift, true), (A, true)]);
            assert!(hid.update());
            hid.push().unwrap();
            assert_eq!(take_reports(), [vec![A, LeftShift, RightShift]]);

            enqueue(&[(RightShift, false), (LeftShift, false), (A, false)]);
            assert!(hid.update());
            hid.push().unwrap();
            assert_eq!(take_reports(), [vec![RightShift]]);

            enqueue(&[
                (Keypad0, true),
                (Keypad0, false),
                (Keypad1, true),
                (Keypad1, false),
                (Keypad3, true),
                (Keypad3, false),
                (Keypad3, true),
                (Keypad3, false),
            ]);
            bus.blocked.store(true, Ordering::Relaxed);
            for _ in 0..3 {
                assert!(hid.update());
                assert_eq!(hid.push(), Err(UsbError::WouldBlock));
            }
            assert!(take_reports().is_empty());
            bus.blocked.store(false, Ordering::Relaxed);
            for _ in 0..6 {
                assert!(hid.update());
                hid.push().unwrap();
            }
            assert!(!hid.update());
            assert_eq!(
                take_reports(),
                [
                    vec![Keypad0, RightShift],
                    vec![Keypad1, RightShift],
                    vec![Keypad3, RightShift],
                    vec![RightShift],
                    vec![Keypad3, RightShift],
                    vec![RightShift],
                ]
            );

            enqueue(&[(RightShift, false)]);
            assert!(hid.update());
            hid.push().unwrap();
            assert_eq!(take_reports(), [Vec::new()]);
        }
    }
}
