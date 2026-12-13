// Copyright 2021-2022 Jacob Alexander
//
// Licensed under the Apache License, Version 2.0, <LICENSE-APACHE or
// http://apache.org/licenses/LICENSE-2.0> or the MIT license <LICENSE-MIT or
// http://opensource.org/licenses/MIT>, at your option. This file may not be
// copied, modified, or distributed except according to those terms.

use usbd_hid::descriptor::generator_prelude::*;

/// NKRO Keyboard - HID Bitmap
///
/// This is a simplified NKRO descriptor as comparied to kiibohd/controller.
/// It uses 1 extra byte in each packet, but easier to understand and parse.
///
/// NOTES:
/// Supports all keys defined by the spec.
/// 0 represents "no keys pressed" so it is excluded.
/// Supports all keys defined by the spec, except 1-3 which define error events
///  and 0 which is "no keys pressed"
/// See <https://usb.org/sites/default/files/hut1_22.pdf> Chapter 10
///
/// Special bits:
/// 0x00 - Reserved (represents no keys pressed, not useful in a bitmap)
/// 0x01 - ErrorRollOver
/// 0x02 - POSTFail
/// 0x03 - ErrorUndefined
/// 0xA5..0xAF - Reserved
/// 0xDE..0xDF - Reserved
/// 0xE8..0xFFFF - Not specified (Reserved in protocol)
///
/// Compatibility Notes:
///  - Using a second endpoint for a boot mode device helps with compatibility
///  - DO NOT use Padding in the descriptor for bitfields
///    (Mac OSX silently fails... Windows/Linux work correctly)
///  - DO NOT use Report IDs (to split the keyboard report), Windows 8.1 will not update
///    keyboard correctly (modifiers disappear)
///    (all other OSs, including OSX work fine...)
///    (you can use them *iff* you only have 1 per collection)
///  - Mac OSX and Windows 8.1 are extremely picky about padding
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct KeyboardNkroReport {
    pub leds: u8,
    pub keybitmap: [u8; 29],
}

// The published descriptor generator cannot serialize packed byte arrays.
// Declare the descriptor and the 29-byte input report explicitly.
impl SerializedDescriptor for KeyboardNkroReport {
    fn desc() -> &'static [u8] {
        &[
            0x05, 0x01, // Generic Desktop
            0x09, 0x06, // Keyboard
            0xa1, 0x01, // Application collection
            0x05, 0x08, // LED usage page
            0x19, 0x01, 0x29, 0x05, // Num Lock through Kana
            0x15, 0x00, 0x25, 0x01, // Logical range 0 to 1
            0x75, 0x01, 0x95, 0x08, // Eight one-bit fields
            0x91, 0x02, // LED output
            0x05, 0x07, // Keyboard usage page
            0x19, 0x01, 0x29, 0xe7, // Key usages 1 through 231
            0x95, 0xe8, // 232 one-bit fields
            0x81, 0x02, // Key bitmap input
            0xc0, // End collection
        ]
    }
}

impl AsInputReport for KeyboardNkroReport {
    fn serialize(&self, buffer: &mut [u8]) -> Result<usize, usbd_hid::descriptor::BufferOverflow> {
        let len = self.keybitmap.len();
        let output = buffer
            .get_mut(..len)
            .ok_or(usbd_hid::descriptor::BufferOverflow)?;
        output.copy_from_slice(&self.keybitmap);
        Ok(len)
    }
}

/// System Control and Consumer Control
///
/// System Control 0x81 through 0xB7
/// See <https://usb.org/sites/default/files/hut1_22.pdf> Chapter 4 (Generic Desktop Page)
///
/// Consumer Control 0x00 through 0x29D
/// See <https://usb.org/sites/default/files/hut1_22.pdf> Chapter 15 (Consumer Page)
#[gen_hid_descriptor(
    (collection = APPLICATION, usage_page = CONSUMER, usage = CONSUMER_CONTROL) = {
        // Consumer Control Collection - Media Keys (16 bits)
        //
        // NOTES:
        // Not bothering with NKRO for this table. If there's a need, I can implement it. -HaaTa
        // Using a 1KRO scheme
        (usage_page = CONSUMER, usage_min = 0x00, usage_max = 0x29D) = {
            #[item_settings(data,array,absolute,not_null)] consumer_ctrl=input;
        };

        // System Control Collection (8 bits)
        //
        // NOTES:
        // Not bothering with NKRO for this table. If there's a need, I can implement it. -HaaTa
        // Using a 1KRO scheme
        // XXX (HaaTa):
        //  Logical Minimum must start from 1 (not 0!) to resolve MS Windows issues
        //  Usage Minimum must start from 129 (0x81) to fix macOS scrollbar issues
        (usage_page = GENERIC_DESKTOP, usage_min = 0x81, usage_max = 0xB7, logical_min = 1) = {
            #[item_settings(data,array,absolute,not_null)] system_ctrl=input;
        };
    }
)]

pub struct SysCtrlConsumerCtrlReport {
    pub consumer_ctrl: u16,
    pub system_ctrl: u8,
}

/// Mouse Interface
/// MouseReport describes a report and its companion descriptor that can be used
/// to send mouse movements and button presses to a host.
#[gen_hid_descriptor(
    (collection = APPLICATION, usage_page = GENERIC_DESKTOP, usage = MOUSE) = {
        (collection = PHYSICAL, usage = POINTER) = {
            (usage_page = BUTTON, usage_min = BUTTON_1, usage_max = BUTTON_8) = {
                #[packed_bits = 8] #[item_settings(data,variable,absolute)] buttons=input;
            };
            (usage_page = GENERIC_DESKTOP,) = {
                (usage = X,) = {
                    #[item_settings(data,variable,relative)] x=input;
                };
                (usage = Y,) = {
                    #[item_settings(data,variable,relative)] y=input;
                };
                (usage = WHEEL,) = {
                    #[item_settings(data,variable,relative)] vert_wheel=input;
                };
            };
            (usage_page = CONSUMER, usage = AC_PAN,) = {
                #[item_settings(data,variable,relative)] horz_wheel=input;
            };
        };
    }
)]

pub struct MouseReport {
    pub buttons: u8,
    pub x: i16,
    pub y: i16,
    pub vert_wheel: i8, // Scroll down (negative) or up (positive) this many units
    pub horz_wheel: i8, // Scroll left (negative) or right (positive) this many units
}

/// HID-IO Interface
/// NOTE: tx must use push_raw_input (not push_input) as serde doesn't currently support
///       arrays larger than 32 bytes.
///
/// Generic hidraw interface intended to be used with:
/// <https://github.com/hid-io/hid-io-core/tree/master/hid-io-protocol>
#[gen_hid_descriptor(
    (collection = APPLICATION, usage_page = 0xFF1C, usage = 0x1100) = {
        (usage = 0x01,) = { rx=output; };
        (usage = 0x02,) = { tx=input; };
    }
)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct HidioReport {
    rx: [u8; 64],
    tx: [u8; 64],
}
