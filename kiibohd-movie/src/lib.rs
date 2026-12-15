// Copyright 2026 Input Club / Kiibohd Contributors
//
// Licensed under the Apache License, Version 2.0, <LICENSE-APACHE or
// http://apache.org/licenses/LICENSE-2.0> or the MIT license <LICENSE-MIT or
// http://opensource.org/licenses/MIT>, at your option. This file may not be
// copied, modified, or distributed except according to those terms.

//! Reusable `no_std` HID-IO backlit LED & monochrome graphic LCD movie
//! session and double-buffered frame compositor (`0x0070 MovieCapabilities`,
//! `0x0071 MovieSession`, `0x0072 MovieChunk`, `0x0073 MoviePresent`).
//!
//! Supports all Input Club and Hexgears backlit & display keyboards:
//! - Full per-key RGB matrices: Keystone Fullsize (115), Keystone TKL (94),
//!   Kira (99 keys + 26 underglow), Hexgears Gemini Dawn/Dusk (87 + 32),
//!   K-Type (87 + 32)
//! - Per-key monochrome matrices: WhiteFox (68), Infinity 60% LED (61),
//!   Infinity ErgoDox IS31FL3731 backlight (38 per half)
//! - Graphic monochrome LCDs: **Infinity ErgoDox ST7565R LCD** (`128x32`
//!   1-bit page-packed per half / `256x32` dual-half) + RGB LCD backlight zone

#![no_std]

pub const MOVIE_PROTOCOL_VERSION: u8 = 1;
pub const MAX_MOVIE_PIXELS: usize = 128;
pub const MAX_CHUNK_BYTES: usize = 48; // 16 RGB pixels or 48 mono/LCD bytes per 64-byte HID-IO report
pub const DEFAULT_TIMEOUT_MS: u32 = 2_000;
pub const MIN_TIMEOUT_MS: u32 = 250;
pub const MAX_TIMEOUT_MS: u32 = 30_000;

/// HID-IO movie command IDs.
pub mod cmd_id {
    pub const MOVIE_CAPABILITIES: u16 = 0x0070;
    pub const MOVIE_SESSION: u16 = 0x0071;
    pub const MOVIE_CHUNK: u16 = 0x0072;
    pub const MOVIE_PRESENT: u16 = 0x0073;
}

/// `0x0071 MovieSession` subcommands.
pub mod session_subcmd {
    pub const START: u8 = 0x01;
    pub const STOP: u8 = 0x02;
    pub const HEARTBEAT: u8 = 0x03;
}

/// Wire status codes shared with `hid-io-protocol::keystone::StatusCode`.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum MovieStatus {
    Ok = 0x00,
    UnsupportedVersion = 0x01,
    InvalidParameter = 0x02,
    OutOfRange = 0x03,
    NotSupported = 0x05,
}

/// Backlight / display topology advertised in `0x0070 MovieCapabilities`.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum BacklightTopology {
    RgbMatrix = 1,
    ZoneRgb = 2,
    MonoMatrix = 3,
    GlobalDimming = 4,
    /// Page-packed 1-bit graphic monochrome LCD (e.g. Infinity ErgoDox ST7565R 128x32).
    MonoLcd = 5,
}

/// Wire pixel encoding accepted by `0x0072 MovieChunk`.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum PixelFormat {
    /// 3 bytes per pixel (`[R, G, B]`).
    Rgb8 = 1,
    /// 1 byte per pixel (`0..=255` luminance).
    Mono8 = 2,
    /// 1 byte per vertical 8-pixel LCD column slice (ST7565R GDDRAM page order).
    Mono1BitPage = 5,
}

impl PixelFormat {
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            1 => Some(Self::Rgb8),
            2 => Some(Self::Mono8),
            5 => Some(Self::Mono1BitPage),
            _ => None,
        }
    }

    pub const fn bytes_per_unit(self) -> usize {
        match self {
            Self::Rgb8 => 3,
            Self::Mono8 | Self::Mono1BitPage => 1,
        }
    }
}

/// Native RGB backlight color depth advertised for displays with a per-frame
/// backlight (such as the Infinity ErgoDox ST7565R LCD's 3x16-bit FTM0 PWM).
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum BacklightColorDepth {
    /// No separate RGB backlight channel.
    None = 0,
    /// 24-bit RGB (3 x 8-bit channels).
    Rgb8 = 24,
    /// 48-bit RGB (3 x 16-bit channels, e.g. Infinity ErgoDox FTM0_C0V..C2V PWM).
    Rgb16 = 48,
}

/// Optional per-frame RGB backlight color payload tag appended to `0x0073 MoviePresent`.
///
/// Leaving the trailer omitted keeps the previous backlight color and remains
/// 100% wire-compatible with 5-byte `MoviePresent` packets.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum BacklightColorFormat {
    /// Single 24-bit RGB color (`[r, g, b]`), expanded to 16-bit PWM via `c * 257`.
    Rgb8 = 1,
    /// Single 48-bit RGB color (`[r_lo, r_hi, g_lo, g_hi, b_lo, b_hi]`, native FTM0 PWM).
    Rgb16 = 2,
    /// Independent left + right 24-bit RGB colors (6 bytes) for dual-half LCDs.
    DualRgb8 = 3,
    /// Independent left + right 48-bit RGB colors (12 bytes) for dual-half LCDs.
    DualRgb16 = 4,
}

impl BacklightColorFormat {
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            1 => Some(Self::Rgb8),
            2 => Some(Self::Rgb16),
            3 => Some(Self::DualRgb8),
            4 => Some(Self::DualRgb16),
            _ => None,
        }
    }
}

/// Native 48-bit (3 x 16-bit) RGB backlight color matching Infinity ErgoDox's
/// `FTM0_C0V` (Red), `FTM0_C1V` (Green), and `FTM0_C2V` (Blue) hardware PWM channels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct LcdBacklightColor {
    pub r: u16,
    pub g: u16,
    pub b: u16,
}

impl LcdBacklightColor {
    pub const BLACK: Self = Self { r: 0, g: 0, b: 0 };

    pub const fn new(r: u16, g: u16, b: u16) -> Self {
        Self { r, g, b }
    }

    /// Expand a 24-bit RGB8 color into full-range 48-bit RGB16 (`0x00 -> 0x0000`, `0xFF -> 0xFFFF`).
    pub const fn from_rgb8(r: u8, g: u8, b: u8) -> Self {
        Self {
            r: (r as u16) * 257,
            g: (g as u16) * 257,
            b: (b as u16) * 257,
        }
    }

    /// Convert back to 24-bit RGB8 (top 8 bits per channel).
    pub const fn to_rgb8(self) -> [u8; 3] {
        [
            (self.r >> 8) as u8,
            (self.g >> 8) as u8,
            (self.b >> 8) as u8,
        ]
    }

    /// Scale all three 16-bit channels by an 8-bit session brightness cap (`0..=255`).
    pub const fn scale_u8(self, cap: u8) -> Self {
        Self {
            r: (((self.r as u32) * (cap as u32) + 127) / 255) as u16,
            g: (((self.g as u32) * (cap as u32) + 127) / 255) as u16,
            b: (((self.b as u32) * (cap as u32) + 127) / 255) as u16,
        }
    }
}

/// Static capabilities advertised by a backlit or LCD-equipped board via `0x0070`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct MovieCapabilities {
    pub topology: BacklightTopology,
    pub format: PixelFormat,
    /// Logical LED count for LED matrices, or byte/column count (`width * pages`) for `MonoLcd`.
    pub pixel_count: u16,
    pub max_fps: u8,
    pub max_chunk_bytes: u8,
    pub grid_cols: u8,
    pub grid_rows: u8,
    pub backlight_color_depth: BacklightColorDepth,
}

/// Supported Input Club and Hexgears keyboard movie targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum KeyboardMovieTarget {
    KeystoneFullsize,
    KeystoneTkl,
    Kira,
    HexgearsGemini,
    KType,
    WhiteFox,
    Infinity60Led,
    InfinityErgoDoxBacklight,
    InfinityErgoDoxLcd,
    InfinityErgoDoxLcdDual,
    InfinityErgoDoxLcdBacklight,
}

impl KeyboardMovieTarget {
    /// Returns the verified hardware capability descriptor for this board target.
    pub const fn capabilities(self) -> MovieCapabilities {
        match self {
            Self::KeystoneFullsize => MovieCapabilities {
                topology: BacklightTopology::RgbMatrix,
                format: PixelFormat::Rgb8,
                pixel_count: 115,
                max_fps: 60,
                max_chunk_bytes: MAX_CHUNK_BYTES as u8,
                grid_cols: 22,
                grid_rows: 6,
                backlight_color_depth: BacklightColorDepth::None,
            },
            Self::KeystoneTkl => MovieCapabilities {
                topology: BacklightTopology::RgbMatrix,
                format: PixelFormat::Rgb8,
                pixel_count: 94,
                max_fps: 60,
                max_chunk_bytes: MAX_CHUNK_BYTES as u8,
                grid_cols: 18,
                grid_rows: 6,
                backlight_color_depth: BacklightColorDepth::None,
            },
            Self::Kira => MovieCapabilities {
                topology: BacklightTopology::RgbMatrix,
                format: PixelFormat::Rgb8,
                pixel_count: 125, // 99 keys + 26 underglow
                max_fps: 45,
                max_chunk_bytes: MAX_CHUNK_BYTES as u8,
                grid_cols: 19,
                grid_rows: 6,
                backlight_color_depth: BacklightColorDepth::None,
            },
            Self::HexgearsGemini => MovieCapabilities {
                topology: BacklightTopology::RgbMatrix,
                format: PixelFormat::Rgb8,
                pixel_count: 119, // 87 keys + 32 underglow
                max_fps: 45,
                max_chunk_bytes: MAX_CHUNK_BYTES as u8,
                grid_cols: 17,
                grid_rows: 6,
                backlight_color_depth: BacklightColorDepth::None,
            },
            Self::KType => MovieCapabilities {
                topology: BacklightTopology::RgbMatrix,
                format: PixelFormat::Rgb8,
                pixel_count: 119, // 87 keys + 32 underglow
                max_fps: 30,
                max_chunk_bytes: MAX_CHUNK_BYTES as u8,
                grid_cols: 17,
                grid_rows: 6,
                backlight_color_depth: BacklightColorDepth::None,
            },
            Self::WhiteFox => MovieCapabilities {
                topology: BacklightTopology::MonoMatrix,
                format: PixelFormat::Mono8,
                pixel_count: 68,
                max_fps: 30,
                max_chunk_bytes: MAX_CHUNK_BYTES as u8,
                grid_cols: 16,
                grid_rows: 5,
                backlight_color_depth: BacklightColorDepth::None,
            },
            Self::Infinity60Led => MovieCapabilities {
                topology: BacklightTopology::MonoMatrix,
                format: PixelFormat::Mono8,
                pixel_count: 61,
                max_fps: 30,
                max_chunk_bytes: MAX_CHUNK_BYTES as u8,
                grid_cols: 15,
                grid_rows: 5,
                backlight_color_depth: BacklightColorDepth::None,
            },
            Self::InfinityErgoDoxBacklight => MovieCapabilities {
                topology: BacklightTopology::MonoMatrix,
                format: PixelFormat::Mono8,
                pixel_count: 38,
                max_fps: 30,
                max_chunk_bytes: MAX_CHUNK_BYTES as u8,
                grid_cols: 9,
                grid_rows: 5,
                backlight_color_depth: BacklightColorDepth::None,
            },
            Self::InfinityErgoDoxLcd => MovieCapabilities {
                topology: BacklightTopology::MonoLcd,
                format: PixelFormat::Mono1BitPage,
                pixel_count: 512, // 128 cols x 4 pages (128x32 1-bit ST7565R)
                max_fps: 30,
                max_chunk_bytes: MAX_CHUNK_BYTES as u8,
                grid_cols: 128,
                grid_rows: 32,
                backlight_color_depth: BacklightColorDepth::Rgb16,
            },
            Self::InfinityErgoDoxLcdDual => MovieCapabilities {
                topology: BacklightTopology::MonoLcd,
                format: PixelFormat::Mono1BitPage,
                pixel_count: 1024, // 256 cols x 4 pages (two linked 128x32 halves)
                max_fps: 20,
                max_chunk_bytes: MAX_CHUNK_BYTES as u8,
                grid_cols: 255, // logical dual-half canvas (256x32)
                grid_rows: 32,
                backlight_color_depth: BacklightColorDepth::Rgb16,
            },
            Self::InfinityErgoDoxLcdBacklight => MovieCapabilities {
                topology: BacklightTopology::ZoneRgb,
                format: PixelFormat::Rgb8,
                pixel_count: 1, // RGB LCD backlight per half
                max_fps: 30,
                max_chunk_bytes: MAX_CHUNK_BYTES as u8,
                grid_cols: 1,
                grid_rows: 1,
                backlight_color_depth: BacklightColorDepth::Rgb16,
            },
        }
    }
}

/// Convert RGB8 to BT.601 monochrome luminance (`0..=255`).
#[inline]
pub const fn rgb_to_luma(r: u8, g: u8, b: u8) -> u8 {
    (((r as u32) * 77 + (g as u32) * 150 + (b as u32) * 29) >> 8) as u8
}

/// Scale a channel by an 8-bit brightness cap (`0..=255`).
#[inline]
pub const fn scale_u8(val: u8, cap: u8) -> u8 {
    (((val as u16) * (cap as u16) + 127) / 255) as u8
}

/// Double-buffered LED movie receiver and session state machine (`RgbMatrix`,
/// `ZoneRgb`, `MonoMatrix`, `GlobalDimming`).
pub struct MovieCompositor<const MAX_PIXELS: usize = MAX_MOVIE_PIXELS> {
    pub caps: MovieCapabilities,
    active: bool,
    session_id: u16,
    brightness_cap: u8,
    timeout_ms: u32,
    last_activity_ms: u32,
    staging_frame_id: Option<u16>,
    staged_pixels: u16,
    last_presented_frame_id: Option<u16>,
    staging: [[u8; 3]; MAX_PIXELS],
    presented: [[u8; 3]; MAX_PIXELS],
    frames_presented: u32,
    chunks_rejected: u32,
}

impl<const MAX_PIXELS: usize> MovieCompositor<MAX_PIXELS> {
    pub const fn new(caps: MovieCapabilities) -> Self {
        Self {
            caps,
            active: false,
            session_id: 0,
            brightness_cap: 255,
            timeout_ms: DEFAULT_TIMEOUT_MS,
            last_activity_ms: 0,
            staging_frame_id: None,
            staged_pixels: 0,
            last_presented_frame_id: None,
            staging: [[0; 3]; MAX_PIXELS],
            presented: [[0; 3]; MAX_PIXELS],
            frames_presented: 0,
            chunks_rejected: 0,
        }
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn session_id(&self) -> u16 {
        self.session_id
    }

    pub fn frames_presented(&self) -> u32 {
        self.frames_presented
    }

    pub fn chunks_rejected(&self) -> u32 {
        self.chunks_rejected
    }

    /// Access the currently presented RGB8 frame slice.
    pub fn presented_rgb(&self) -> &[[u8; 3]] {
        let n = (self.caps.pixel_count as usize).min(MAX_PIXELS);
        &self.presented[..n]
    }

    /// Expire an idle movie session cleanly so normal board lighting resumes automatically.
    pub fn tick(&mut self, now_ms: u32) -> bool {
        if self.active && now_ms.wrapping_sub(self.last_activity_ms) >= self.timeout_ms {
            self.stop_internal();
            return true;
        }
        false
    }

    /// Abort movie playback immediately on USB Suspend, disconnect, or DFU entry.
    pub fn on_suspend_or_dfu(&mut self) {
        self.stop_internal();
    }

    fn stop_internal(&mut self) {
        self.active = false;
        self.staging_frame_id = None;
        self.staged_pixels = 0;
        self.last_presented_frame_id = None;
    }

    /// Dispatch a movie HID-IO command (`0x0070..=0x0073`), returning reply length written to `reply`.
    pub fn handle(&mut self, cmd_id: u16, payload: &[u8], now_ms: u32, reply: &mut [u8]) -> usize {
        match cmd_id {
            cmd_id::MOVIE_CAPABILITIES => self.handle_capabilities(payload, reply),
            cmd_id::MOVIE_SESSION => self.handle_session(payload, now_ms, reply),
            cmd_id::MOVIE_CHUNK => self.handle_chunk(payload, now_ms, reply),
            cmd_id::MOVIE_PRESENT => self.handle_present(payload, now_ms, reply),
            _ => {
                reply[0] = MovieStatus::NotSupported as u8;
                1
            }
        }
    }

    fn handle_capabilities(&self, payload: &[u8], reply: &mut [u8]) -> usize {
        if payload.first().copied() != Some(MOVIE_PROTOCOL_VERSION) {
            reply[0] = MovieStatus::UnsupportedVersion as u8;
            reply[1] = MOVIE_PROTOCOL_VERSION;
            return 2;
        }
        reply[0] = MovieStatus::Ok as u8;
        reply[1] = MOVIE_PROTOCOL_VERSION;
        reply[2] = self.caps.topology as u8;
        reply[3] = self.caps.format as u8;
        reply[4..6].copy_from_slice(&self.caps.pixel_count.to_le_bytes());
        reply[6] = self.caps.max_fps;
        reply[7] = self.caps.max_chunk_bytes;
        reply[8] = self.caps.backlight_color_depth as u8;
        9
    }

    fn handle_session(&mut self, payload: &[u8], now_ms: u32, reply: &mut [u8]) -> usize {
        if payload.len() < 2 || payload[0] != MOVIE_PROTOCOL_VERSION {
            reply[0] = MovieStatus::UnsupportedVersion as u8;
            return 1;
        }
        match payload[1] {
            session_subcmd::START => {
                let req_timeout = if payload.len() >= 4 {
                    u32::from(u16::from_le_bytes([payload[2], payload[3]]))
                } else {
                    DEFAULT_TIMEOUT_MS
                };
                let cap = payload.get(4).copied().unwrap_or(255);
                self.timeout_ms = req_timeout.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS);
                self.brightness_cap = cap;
                self.session_id = self.session_id.wrapping_add(1).max(1);
                self.active = true;
                self.last_activity_ms = now_ms;
                self.staging_frame_id = None;
                self.staged_pixels = 0;
                self.last_presented_frame_id = None;
                self.staging = [[0; 3]; MAX_PIXELS];
                self.presented = [[0; 3]; MAX_PIXELS];
                reply[0] = MovieStatus::Ok as u8;
                reply[1..3].copy_from_slice(&self.session_id.to_le_bytes());
                3
            }
            session_subcmd::STOP if payload.len() >= 4 => {
                let sid = u16::from_le_bytes([payload[2], payload[3]]);
                if !self.active || sid != self.session_id {
                    reply[0] = MovieStatus::InvalidParameter as u8;
                    return 1;
                }
                self.stop_internal();
                reply[0] = MovieStatus::Ok as u8;
                1
            }
            session_subcmd::HEARTBEAT if payload.len() >= 4 => {
                let sid = u16::from_le_bytes([payload[2], payload[3]]);
                if !self.active || sid != self.session_id {
                    reply[0] = MovieStatus::InvalidParameter as u8;
                    return 1;
                }
                self.last_activity_ms = now_ms;
                reply[0] = MovieStatus::Ok as u8;
                1
            }
            _ => {
                reply[0] = MovieStatus::InvalidParameter as u8;
                1
            }
        }
    }

    fn handle_chunk(&mut self, payload: &[u8], now_ms: u32, reply: &mut [u8]) -> usize {
        if payload.len() < 9 || payload[0] != MOVIE_PROTOCOL_VERSION {
            self.chunks_rejected = self.chunks_rejected.saturating_add(1);
            reply[0] = MovieStatus::InvalidParameter as u8;
            return 1;
        }
        let sid = u16::from_le_bytes([payload[1], payload[2]]);
        if !self.active || sid != self.session_id {
            self.chunks_rejected = self.chunks_rejected.saturating_add(1);
            reply[0] = MovieStatus::InvalidParameter as u8;
            return 1;
        }
        let frame_id = u16::from_le_bytes([payload[3], payload[4]]);
        let start = u16::from_le_bytes([payload[5], payload[6]]) as usize;
        let count = payload[7] as usize;
        let fmt = match PixelFormat::from_u8(payload[8]) {
            Some(PixelFormat::Rgb8) => PixelFormat::Rgb8,
            Some(PixelFormat::Mono8) => PixelFormat::Mono8,
            _ => {
                self.chunks_rejected = self.chunks_rejected.saturating_add(1);
                reply[0] = MovieStatus::InvalidParameter as u8;
                return 1;
            }
        };

        let max_px = (self.caps.pixel_count as usize).min(MAX_PIXELS);
        let bpp = fmt.bytes_per_unit();
        let data = &payload[9..];
        if count == 0
            || start.saturating_add(count) > max_px
            || data.len() < count * bpp
            || data.len() > self.caps.max_chunk_bytes as usize
        {
            self.chunks_rejected = self.chunks_rejected.saturating_add(1);
            reply[0] = MovieStatus::OutOfRange as u8;
            return 1;
        }

        if self.staging_frame_id != Some(frame_id) {
            self.staging_frame_id = Some(frame_id);
            self.staged_pixels = 0;
        }

        for i in 0..count {
            let rgb = match fmt {
                PixelFormat::Rgb8 => [data[i * 3], data[i * 3 + 1], data[i * 3 + 2]],
                PixelFormat::Mono8 => {
                    let y = data[i];
                    [y, y, y]
                }
                PixelFormat::Mono1BitPage => unreachable!(),
            };
            self.staging[start + i] = rgb;
        }
        self.staged_pixels = self.staged_pixels.saturating_add(count as u16);
        self.last_activity_ms = now_ms;
        reply[0] = MovieStatus::Ok as u8;
        1
    }

    fn handle_present(&mut self, payload: &[u8], now_ms: u32, reply: &mut [u8]) -> usize {
        if payload.len() < 5 || payload[0] != MOVIE_PROTOCOL_VERSION {
            reply[0] = MovieStatus::InvalidParameter as u8;
            return 1;
        }
        let sid = u16::from_le_bytes([payload[1], payload[2]]);
        let frame_id = u16::from_le_bytes([payload[3], payload[4]]);
        if !self.active || sid != self.session_id {
            reply[0] = MovieStatus::InvalidParameter as u8;
            return 1;
        }
        if self.staging_frame_id != Some(frame_id) || self.staged_pixels == 0 {
            reply[0] = MovieStatus::InvalidParameter as u8;
            return 1;
        }
        if self.last_presented_frame_id == Some(frame_id) {
            reply[0] = MovieStatus::Ok as u8;
            return 1;
        }

        let max_px = (self.caps.pixel_count as usize).min(MAX_PIXELS);
        let cap = self.brightness_cap;
        for i in 0..max_px {
            let [r, g, b] = self.staging[i];
            self.presented[i] = [scale_u8(r, cap), scale_u8(g, cap), scale_u8(b, cap)];
        }
        self.last_presented_frame_id = Some(frame_id);
        self.frames_presented = self.frames_presented.saturating_add(1);
        self.last_activity_ms = now_ms;
        reply[0] = MovieStatus::Ok as u8;
        1
    }

    /// Invoke `write_pixel(pixel_index, r, g, b)` for each active pixel in the presented frame.
    pub fn render_mapped(&self, mut write_pixel: impl FnMut(usize, u8, u8, u8)) {
        for (idx, &[r, g, b]) in self.presented_rgb().iter().enumerate() {
            write_pixel(idx, r, g, b);
        }
    }

    /// Render the currently presented movie frame as 8-bit monochrome luminance values.
    pub fn render_mono(&self, out: &mut [u8]) {
        let src = self.presented_rgb();
        let n = out.len().min(src.len());
        for (dst, &[r, g, b]) in out[..n].iter_mut().zip(src[..n].iter()) {
            *dst = rgb_to_luma(r, g, b);
        }
    }
}

/// Infinity ErgoDox ST7565R single-half LCD framebuffer size (`128 cols x 4 pages = 512 bytes`).
pub const ST7565_HALF_BYTES: usize = 128 * 4;
/// Infinity ErgoDox ST7565R dual-half LCD framebuffer size (`256 cols x 4 pages = 1024 bytes`).
pub const ST7565_DUAL_BYTES: usize = 256 * 4;

/// Double-buffered `no_std` HID-IO movie compositor for the Infinity ErgoDox
/// `ST7565R` monochrome graphic LCD (128x32 per half = 512 bytes, or 256x32
/// dual-half = 1024 bytes).
///
/// Each byte in the framebuffer corresponds directly to an 8-pixel vertical
/// column slice (`bit 0` = top row of the page, `bit 7` = bottom row), matching
/// the ST7565R GDDRAM page layout for zero-copy SPI page writes.
pub struct St7565LcdCompositor<const BYTES: usize = ST7565_HALF_BYTES> {
    pub caps: MovieCapabilities,
    active: bool,
    session_id: u16,
    brightness_cap: u8,
    timeout_ms: u32,
    last_activity_ms: u32,
    staging_frame_id: Option<u16>,
    staged_bytes: u16,
    last_presented_frame_id: Option<u16>,
    staging: [u8; BYTES],
    presented: [u8; BYTES],
    presented_backlight: [LcdBacklightColor; 2],
    frames_presented: u32,
    chunks_rejected: u32,
}

impl St7565LcdCompositor<ST7565_HALF_BYTES> {
    /// Construct a compositor for one Infinity ErgoDox ST7565R half (128x32).
    pub const fn infinity_ergodox_half() -> Self {
        Self::new(KeyboardMovieTarget::InfinityErgoDoxLcd.capabilities())
    }
}

impl St7565LcdCompositor<ST7565_DUAL_BYTES> {
    /// Construct a compositor for a linked dual-half Infinity ErgoDox LCD canvas (256x32).
    pub const fn infinity_ergodox_dual() -> Self {
        Self::new(KeyboardMovieTarget::InfinityErgoDoxLcdDual.capabilities())
    }
}

impl<const BYTES: usize> St7565LcdCompositor<BYTES> {
    pub const fn new(caps: MovieCapabilities) -> Self {
        Self {
            caps,
            active: false,
            session_id: 0,
            brightness_cap: 255,
            timeout_ms: DEFAULT_TIMEOUT_MS,
            last_activity_ms: 0,
            staging_frame_id: None,
            staged_bytes: 0,
            last_presented_frame_id: None,
            staging: [0u8; BYTES],
            presented: [0u8; BYTES],
            presented_backlight: [LcdBacklightColor::BLACK; 2],
            frames_presented: 0,
            chunks_rejected: 0,
        }
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn frames_presented(&self) -> u32 {
        self.frames_presented
    }

    pub fn chunks_rejected(&self) -> u32 {
        self.chunks_rejected
    }

    /// Raw ST7565R GDDRAM framebuffer (`4 pages x width bytes`).
    pub fn framebuffer(&self) -> &[u8; BYTES] {
        &self.presented
    }

    /// Current atomically presented primary/left LCD RGB backlight color
    /// (native 48-bit RGB16 matching Infinity ErgoDox `FTM0_C0V..C2V`).
    pub const fn backlight_color(&self) -> LcdBacklightColor {
        self.presented_backlight[0]
    }

    /// Current atomically presented right-half LCD RGB backlight color for
    /// dual-half split ErgoDox sessions (mirrors primary when single-color updates are used).
    pub const fn right_backlight_color(&self) -> LcdBacklightColor {
        self.presented_backlight[1]
    }

    /// Encode a `0x0073 MoviePresent` payload carrying a per-frame 24-bit RGB8 backlight color.
    pub fn encode_present_rgb8(sid: u16, frame_id: u16, r: u8, g: u8, b: u8) -> [u8; 9] {
        let [s0, s1] = sid.to_le_bytes();
        let [f0, f1] = frame_id.to_le_bytes();
        [
            MOVIE_PROTOCOL_VERSION,
            s0,
            s1,
            f0,
            f1,
            BacklightColorFormat::Rgb8 as u8,
            r,
            g,
            b,
        ]
    }

    /// Encode a `0x0073 MoviePresent` payload carrying a native 48-bit RGB16 backlight color.
    pub fn encode_present_rgb16(sid: u16, frame_id: u16, color: LcdBacklightColor) -> [u8; 12] {
        let [s0, s1] = sid.to_le_bytes();
        let [f0, f1] = frame_id.to_le_bytes();
        let [r0, r1] = color.r.to_le_bytes();
        let [g0, g1] = color.g.to_le_bytes();
        let [b0, b1] = color.b.to_le_bytes();
        [
            MOVIE_PROTOCOL_VERSION,
            s0,
            s1,
            f0,
            f1,
            BacklightColorFormat::Rgb16 as u8,
            r0,
            r1,
            g0,
            g1,
            b0,
            b1,
        ]
    }

    /// Encode a `0x0073 MoviePresent` payload carrying independent left & right 48-bit RGB16
    /// backlight colors for dual-half Infinity ErgoDox LCD sessions.
    pub fn encode_present_dual_rgb16(
        sid: u16,
        frame_id: u16,
        left: LcdBacklightColor,
        right: LcdBacklightColor,
    ) -> [u8; 18] {
        let [s0, s1] = sid.to_le_bytes();
        let [f0, f1] = frame_id.to_le_bytes();
        let [lr0, lr1] = left.r.to_le_bytes();
        let [lg0, lg1] = left.g.to_le_bytes();
        let [lb0, lb1] = left.b.to_le_bytes();
        let [rr0, rr1] = right.r.to_le_bytes();
        let [rg0, rg1] = right.g.to_le_bytes();
        let [rb0, rb1] = right.b.to_le_bytes();
        [
            MOVIE_PROTOCOL_VERSION,
            s0,
            s1,
            f0,
            f1,
            BacklightColorFormat::DualRgb16 as u8,
            lr0,
            lr1,
            lg0,
            lg1,
            lb0,
            lb1,
            rr0,
            rr1,
            rg0,
            rg1,
            rb0,
            rb1,
        ]
    }

    /// Return one horizontal ST7565R page (`page` in `0..4`, width `BYTES / 4`).
    pub fn page(&self, page: usize) -> Option<&[u8]> {
        let width = BYTES / 4;
        if page < 4 {
            Some(&self.presented[page * width..(page + 1) * width])
        } else {
            None
        }
    }

    /// Pack a row-major 8-bit grayscale image (`width x 32`) into ST7565R 1-bit
    /// page order using a 2x2 ordered Bayer threshold matrix.
    pub fn pack_grayscale_bayer(width: usize, gray: &[u8], out: &mut [u8]) {
        const BAYER2X2: [[u8; 2]; 2] = [[64, 192], [160, 96]];
        let pages = 4usize;
        let needed = width * pages;
        if gray.len() < width * 32 || out.len() < needed {
            return;
        }
        for page in 0..pages {
            for x in 0..width {
                let mut col_byte = 0u8;
                for bit in 0..8 {
                    let y = page * 8 + bit;
                    let luma = gray[y * width + x];
                    if luma >= BAYER2X2[y & 1][x & 1] {
                        col_byte |= 1 << bit;
                    }
                }
                out[page * width + x] = col_byte;
            }
        }
    }

    pub fn tick(&mut self, now_ms: u32) -> bool {
        if self.active && now_ms.wrapping_sub(self.last_activity_ms) >= self.timeout_ms {
            self.on_suspend_or_dfu();
            return true;
        }
        false
    }

    pub fn on_suspend_or_dfu(&mut self) {
        self.active = false;
        self.staging_frame_id = None;
        self.staged_bytes = 0;
        self.last_presented_frame_id = None;
        self.presented_backlight = [LcdBacklightColor::BLACK; 2];
    }

    /// Dispatch a movie HID-IO command (`0x0070..=0x0073`) for an ST7565R LCD target.
    pub fn handle(&mut self, cmd_id: u16, payload: &[u8], now_ms: u32, reply: &mut [u8]) -> usize {
        match cmd_id {
            cmd_id::MOVIE_CAPABILITIES => {
                if payload.first().copied() != Some(MOVIE_PROTOCOL_VERSION) {
                    reply[0] = MovieStatus::UnsupportedVersion as u8;
                    reply[1] = MOVIE_PROTOCOL_VERSION;
                    return 2;
                }
                reply[0] = MovieStatus::Ok as u8;
                reply[1] = MOVIE_PROTOCOL_VERSION;
                reply[2] = self.caps.topology as u8;
                reply[3] = self.caps.format as u8;
                reply[4..6].copy_from_slice(&(BYTES as u16).to_le_bytes());
                reply[6] = self.caps.max_fps;
                reply[7] = self.caps.max_chunk_bytes;
                8
            }
            cmd_id::MOVIE_SESSION => {
                if payload.len() < 2 || payload[0] != MOVIE_PROTOCOL_VERSION {
                    reply[0] = MovieStatus::UnsupportedVersion as u8;
                    return 1;
                }
                match payload[1] {
                    session_subcmd::START => {
                        let req_timeout = if payload.len() >= 4 {
                            u32::from(u16::from_le_bytes([payload[2], payload[3]]))
                        } else {
                            DEFAULT_TIMEOUT_MS
                        };
                        self.timeout_ms = req_timeout.clamp(MIN_TIMEOUT_MS, MAX_TIMEOUT_MS);
                        self.brightness_cap = payload.get(4).copied().unwrap_or(255);
                        self.session_id = self.session_id.wrapping_add(1).max(1);
                        self.active = true;
                        self.last_activity_ms = now_ms;
                        self.staging_frame_id = None;
                        self.staged_bytes = 0;
                        self.last_presented_frame_id = None;
                        self.staging = [0u8; BYTES];
                        self.presented = [0u8; BYTES];
                        self.presented_backlight = [LcdBacklightColor::BLACK; 2];
                        reply[0] = MovieStatus::Ok as u8;
                        reply[1..3].copy_from_slice(&self.session_id.to_le_bytes());
                        3
                    }
                    session_subcmd::STOP if payload.len() >= 4 => {
                        let sid = u16::from_le_bytes([payload[2], payload[3]]);
                        if !self.active || sid != self.session_id {
                            reply[0] = MovieStatus::InvalidParameter as u8;
                            return 1;
                        }
                        self.on_suspend_or_dfu();
                        reply[0] = MovieStatus::Ok as u8;
                        1
                    }
                    session_subcmd::HEARTBEAT if payload.len() >= 4 => {
                        let sid = u16::from_le_bytes([payload[2], payload[3]]);
                        if !self.active || sid != self.session_id {
                            reply[0] = MovieStatus::InvalidParameter as u8;
                            return 1;
                        }
                        self.last_activity_ms = now_ms;
                        reply[0] = MovieStatus::Ok as u8;
                        1
                    }
                    _ => {
                        reply[0] = MovieStatus::InvalidParameter as u8;
                        1
                    }
                }
            }
            cmd_id::MOVIE_CHUNK => {
                if payload.len() < 9 || payload[0] != MOVIE_PROTOCOL_VERSION {
                    self.chunks_rejected = self.chunks_rejected.saturating_add(1);
                    reply[0] = MovieStatus::InvalidParameter as u8;
                    return 1;
                }
                let sid = u16::from_le_bytes([payload[1], payload[2]]);
                if !self.active || sid != self.session_id {
                    self.chunks_rejected = self.chunks_rejected.saturating_add(1);
                    reply[0] = MovieStatus::InvalidParameter as u8;
                    return 1;
                }
                let frame_id = u16::from_le_bytes([payload[3], payload[4]]);
                let start = u16::from_le_bytes([payload[5], payload[6]]) as usize;
                let count = payload[7] as usize;
                if payload[8] != PixelFormat::Mono1BitPage as u8 {
                    self.chunks_rejected = self.chunks_rejected.saturating_add(1);
                    reply[0] = MovieStatus::InvalidParameter as u8;
                    return 1;
                }
                let data = &payload[9..];
                if count == 0
                    || start.saturating_add(count) > BYTES
                    || data.len() < count
                    || data.len() > self.caps.max_chunk_bytes as usize
                {
                    self.chunks_rejected = self.chunks_rejected.saturating_add(1);
                    reply[0] = MovieStatus::OutOfRange as u8;
                    return 1;
                }
                if self.staging_frame_id != Some(frame_id) {
                    self.staging_frame_id = Some(frame_id);
                    self.staged_bytes = 0;
                }
                self.staging[start..start + count].copy_from_slice(&data[..count]);
                self.staged_bytes = self.staged_bytes.saturating_add(count as u16);
                self.last_activity_ms = now_ms;
                reply[0] = MovieStatus::Ok as u8;
                1
            }
            cmd_id::MOVIE_PRESENT => {
                if payload.len() < 5 || payload[0] != MOVIE_PROTOCOL_VERSION {
                    reply[0] = MovieStatus::InvalidParameter as u8;
                    return 1;
                }
                let sid = u16::from_le_bytes([payload[1], payload[2]]);
                let frame_id = u16::from_le_bytes([payload[3], payload[4]]);
                if !self.active || sid != self.session_id {
                    reply[0] = MovieStatus::InvalidParameter as u8;
                    return 1;
                }
                if self.staging_frame_id != Some(frame_id) || self.staged_bytes == 0 {
                    reply[0] = MovieStatus::InvalidParameter as u8;
                    return 1;
                }
                // Optional trailing per-frame RGB backlight color (`Rgb8`, `Rgb16`, `DualRgb8`, `DualRgb16`).
                let next_backlight = if payload.len() > 5 {
                    let Some(fmt) = BacklightColorFormat::from_u8(payload[5]) else {
                        reply[0] = MovieStatus::InvalidParameter as u8;
                        return 1;
                    };
                    let color_bytes = &payload[6..];
                    match fmt {
                        BacklightColorFormat::Rgb8 if color_bytes.len() >= 3 => {
                            let c = LcdBacklightColor::from_rgb8(
                                color_bytes[0],
                                color_bytes[1],
                                color_bytes[2],
                            )
                            .scale_u8(self.brightness_cap);
                            Some([c, c])
                        }
                        BacklightColorFormat::Rgb16 if color_bytes.len() >= 6 => {
                            let c = LcdBacklightColor::new(
                                u16::from_le_bytes([color_bytes[0], color_bytes[1]]),
                                u16::from_le_bytes([color_bytes[2], color_bytes[3]]),
                                u16::from_le_bytes([color_bytes[4], color_bytes[5]]),
                            )
                            .scale_u8(self.brightness_cap);
                            Some([c, c])
                        }
                        BacklightColorFormat::DualRgb8 if color_bytes.len() >= 6 => {
                            let left = LcdBacklightColor::from_rgb8(
                                color_bytes[0],
                                color_bytes[1],
                                color_bytes[2],
                            )
                            .scale_u8(self.brightness_cap);
                            let right = LcdBacklightColor::from_rgb8(
                                color_bytes[3],
                                color_bytes[4],
                                color_bytes[5],
                            )
                            .scale_u8(self.brightness_cap);
                            Some([left, right])
                        }
                        BacklightColorFormat::DualRgb16 if color_bytes.len() >= 12 => {
                            let left = LcdBacklightColor::new(
                                u16::from_le_bytes([color_bytes[0], color_bytes[1]]),
                                u16::from_le_bytes([color_bytes[2], color_bytes[3]]),
                                u16::from_le_bytes([color_bytes[4], color_bytes[5]]),
                            )
                            .scale_u8(self.brightness_cap);
                            let right = LcdBacklightColor::new(
                                u16::from_le_bytes([color_bytes[6], color_bytes[7]]),
                                u16::from_le_bytes([color_bytes[8], color_bytes[9]]),
                                u16::from_le_bytes([color_bytes[10], color_bytes[11]]),
                            )
                            .scale_u8(self.brightness_cap);
                            Some([left, right])
                        }
                        _ => {
                            reply[0] = MovieStatus::InvalidParameter as u8;
                            return 1;
                        }
                    }
                } else {
                    None
                };
                if self.last_presented_frame_id != Some(frame_id) {
                    self.presented = self.staging;
                    if let Some(colors) = next_backlight {
                        self.presented_backlight = colors;
                    }
                    self.last_presented_frame_id = Some(frame_id);
                    self.frames_presented = self.frames_presented.saturating_add(1);
                }
                self.last_activity_ms = now_ms;
                reply[0] = MovieStatus::Ok as u8;
                1
            }
            _ => {
                reply[0] = MovieStatus::NotSupported as u8;
                1
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_input_club_and_hexgears_targets_expose_valid_capabilities() {
        let targets = [
            KeyboardMovieTarget::KeystoneFullsize,
            KeyboardMovieTarget::KeystoneTkl,
            KeyboardMovieTarget::Kira,
            KeyboardMovieTarget::HexgearsGemini,
            KeyboardMovieTarget::KType,
            KeyboardMovieTarget::WhiteFox,
            KeyboardMovieTarget::Infinity60Led,
            KeyboardMovieTarget::InfinityErgoDoxBacklight,
            KeyboardMovieTarget::InfinityErgoDoxLcd,
            KeyboardMovieTarget::InfinityErgoDoxLcdDual,
            KeyboardMovieTarget::InfinityErgoDoxLcdBacklight,
        ];
        for t in targets {
            let c = t.capabilities();
            assert!(c.pixel_count > 0);
            assert!(c.max_fps > 0);
            assert_eq!(c.max_chunk_bytes as usize, MAX_CHUNK_BYTES);
        }
        assert_eq!(
            KeyboardMovieTarget::Kira.capabilities().pixel_count,
            99 + 26
        );
        assert_eq!(
            KeyboardMovieTarget::HexgearsGemini
                .capabilities()
                .pixel_count,
            87 + 32
        );
        assert_eq!(
            KeyboardMovieTarget::InfinityErgoDoxLcd
                .capabilities()
                .topology,
            BacklightTopology::MonoLcd
        );
    }

    #[test]
    fn led_compositor_stages_presents_maps_and_expires_cleanly() {
        let mut comp = MovieCompositor::<128>::new(KeyboardMovieTarget::KeystoneTkl.capabilities());
        let mut reply = [0u8; 16];

        assert_eq!(
            comp.handle(cmd_id::MOVIE_CAPABILITIES, &[1], 0, &mut reply),
            9
        );
        assert_eq!(reply[8], BacklightColorDepth::None as u8);
        assert_eq!(reply[0], MovieStatus::Ok as u8);
        assert_eq!(u16::from_le_bytes([reply[4], reply[5]]), 94);

        let n = comp.handle(
            cmd_id::MOVIE_SESSION,
            &[1, session_subcmd::START, 0xF4, 0x01, 128],
            100,
            &mut reply,
        );
        assert_eq!((n, reply[0]), (3, MovieStatus::Ok as u8));
        let sid = u16::from_le_bytes([reply[1], reply[2]]);
        assert!(comp.is_active());

        let mut chunk = [0u8; 15];
        chunk[0] = 1;
        chunk[1..3].copy_from_slice(&sid.to_le_bytes());
        chunk[3..5].copy_from_slice(&1u16.to_le_bytes());
        chunk[5..7].copy_from_slice(&0u16.to_le_bytes());
        chunk[7] = 2;
        chunk[8] = PixelFormat::Rgb8 as u8;
        chunk[9..15].copy_from_slice(&[255, 0, 0, 0, 0, 255]);
        assert_eq!(comp.handle(cmd_id::MOVIE_CHUNK, &chunk, 110, &mut reply), 1);
        assert_eq!(reply[0], MovieStatus::Ok as u8);

        let mut pres = [1, 0, 0, 1, 0];
        pres[1..3].copy_from_slice(&sid.to_le_bytes());
        assert_eq!(
            comp.handle(cmd_id::MOVIE_PRESENT, &pres, 120, &mut reply),
            1
        );
        assert_eq!(reply[0], MovieStatus::Ok as u8);
        assert_eq!(comp.frames_presented(), 1);

        let mut seen = [[0u8; 3]; 2];
        comp.render_mapped(|idx, r, g, b| {
            if idx < 2 {
                seen[idx] = [r, g, b];
            }
        });
        assert_eq!(seen[0], [128, 0, 0]);
        assert_eq!(seen[1], [0, 0, 128]);

        let mut mono = [0u8; 2];
        comp.render_mono(&mut mono);
        assert!(mono[0] > mono[1]);

        assert!(!comp.tick(619));
        assert!(comp.tick(620));
        assert!(!comp.is_active());
    }

    #[test]
    fn led_compositor_rejects_invalid_and_handles_stop_heartbeat() {
        let mut comp = MovieCompositor::<128>::new(KeyboardMovieTarget::WhiteFox.capabilities());
        let mut reply = [0u8; 16];
        comp.handle(
            cmd_id::MOVIE_SESSION,
            &[1, session_subcmd::START, 0xE8, 0x03, 255],
            0,
            &mut reply,
        );
        let sid = u16::from_le_bytes([reply[1], reply[2]]);
        assert_eq!(comp.session_id(), sid);

        // Out-of-bounds rejected
        let bad = [1, sid as u8, (sid >> 8) as u8, 1, 0, 67, 0, 2, 2, 100, 100];
        comp.handle(cmd_id::MOVIE_CHUNK, &bad, 10, &mut reply);
        assert_eq!(reply[0], MovieStatus::OutOfRange as u8);
        assert_eq!(comp.chunks_rejected(), 1);

        // Heartbeat & Stop
        comp.handle(
            cmd_id::MOVIE_SESSION,
            &[1, session_subcmd::HEARTBEAT, sid as u8, (sid >> 8) as u8],
            20,
            &mut reply,
        );
        assert_eq!(reply[0], MovieStatus::Ok as u8);
        comp.handle(
            cmd_id::MOVIE_SESSION,
            &[1, session_subcmd::STOP, sid as u8, (sid >> 8) as u8],
            30,
            &mut reply,
        );
        assert_eq!(reply[0], MovieStatus::Ok as u8);
        assert!(!comp.is_active());
        comp.handle(0x9999, &[], 40, &mut reply);
        assert_eq!(reply[0], MovieStatus::NotSupported as u8);
        comp.on_suspend_or_dfu();
    }

    #[test]
    fn infinity_ergodox_st7565_lcd_compositor_streams_pages_and_dithers() {
        let mut lcd = St7565LcdCompositor::infinity_ergodox_half();
        let mut reply = [0u8; 16];

        assert_eq!(
            lcd.handle(cmd_id::MOVIE_CAPABILITIES, &[1], 0, &mut reply),
            8
        );
        assert_eq!(reply[0], MovieStatus::Ok as u8);
        assert_eq!(reply[2], BacklightTopology::MonoLcd as u8);
        assert_eq!(reply[3], PixelFormat::Mono1BitPage as u8);
        assert_eq!(u16::from_le_bytes([reply[4], reply[5]]), 512);

        assert_eq!(
            lcd.handle(
                cmd_id::MOVIE_SESSION,
                &[1, session_subcmd::START, 0xF4, 0x01, 255],
                10,
                &mut reply,
            ),
            3
        );
        let sid = u16::from_le_bytes([reply[1], reply[2]]);
        assert!(lcd.is_active());

        // Pack a 128x32 grayscale gradient into 512 ST7565R page bytes
        let mut gray = [0u8; 128 * 32];
        for y in 0..32 {
            for x in 0..128 {
                gray[y * 128 + x] = (x * 2) as u8;
            }
        }
        let mut packed = [0u8; ST7565_HALF_BYTES];
        St7565LcdCompositor::<ST7565_HALF_BYTES>::pack_grayscale_bayer(128, &gray, &mut packed);
        assert_eq!(packed[0], 0x00); // left edge dark
        assert_eq!(packed[127], 0xFF); // right edge fully lit

        // Stream full 512-byte LCD frame in 48-byte chunks
        let mut off = 0usize;
        while off < ST7565_HALF_BYTES {
            let len = (ST7565_HALF_BYTES - off).min(MAX_CHUNK_BYTES);
            let mut pkt = [0u8; 9 + MAX_CHUNK_BYTES];
            pkt[0] = 1;
            pkt[1..3].copy_from_slice(&sid.to_le_bytes());
            pkt[3..5].copy_from_slice(&1u16.to_le_bytes());
            pkt[5..7].copy_from_slice(&(off as u16).to_le_bytes());
            pkt[7] = len as u8;
            pkt[8] = PixelFormat::Mono1BitPage as u8;
            pkt[9..9 + len].copy_from_slice(&packed[off..off + len]);
            lcd.handle(cmd_id::MOVIE_CHUNK, &pkt[..9 + len], 20, &mut reply);
            assert_eq!(reply[0], MovieStatus::Ok as u8);
            off += len;
        }

        // Present atomically
        lcd.handle(
            cmd_id::MOVIE_PRESENT,
            &[1, sid as u8, (sid >> 8) as u8, 1, 0],
            30,
            &mut reply,
        );
        assert_eq!(reply[0], MovieStatus::Ok as u8);
        assert_eq!(lcd.frames_presented(), 1);
        assert_eq!(lcd.framebuffer(), &packed);
        assert_eq!(lcd.page(0).unwrap().len(), 128);
        assert_eq!(lcd.page(3).unwrap()[127], 0xFF);
        assert!(lcd.page(4).is_none());

        // Reject wrong format & out-of-bounds
        let bad_fmt = [1, sid as u8, (sid >> 8) as u8, 2, 0, 0, 0, 1, 1, 0xAA];
        lcd.handle(cmd_id::MOVIE_CHUNK, &bad_fmt, 40, &mut reply);
        assert_eq!(reply[0], MovieStatus::InvalidParameter as u8);
        assert_eq!(lcd.chunks_rejected(), 1);

        // Dual-half constructor & timeout restore
        let dual = St7565LcdCompositor::infinity_ergodox_dual();
        assert_eq!(dual.page(0).unwrap().len(), 256);
        assert!(lcd.tick(600));
        assert!(!lcd.is_active());
    }

    #[test]
    fn infinity_ergodox_lcd_updates_rgb8_and_rgb16_backlight_atomically_per_frame() {
        let mut lcd = St7565LcdCompositor::infinity_ergodox_half();
        let mut reply = [0u8; 16];

        // Start session at full brightness
        lcd.handle(
            cmd_id::MOVIE_SESSION,
            &[1, session_subcmd::START, 0xF4, 0x01, 255],
            0,
            &mut reply,
        );
        let sid = u16::from_le_bytes([reply[1], reply[2]]);
        assert_eq!(lcd.backlight_color(), LcdBacklightColor::BLACK);

        // Frame 1 with 24-bit RGB8 backlight color (cyan: R=0, G=128, B=255)
        let chunk1 = [
            1,
            sid as u8,
            (sid >> 8) as u8,
            1,
            0,
            0,
            0,
            2,
            PixelFormat::Mono1BitPage as u8,
            0xAA,
            0x55,
        ];
        lcd.handle(cmd_id::MOVIE_CHUNK, &chunk1, 10, &mut reply);
        assert_eq!(reply[0], MovieStatus::Ok as u8);
        let pres1 =
            St7565LcdCompositor::<ST7565_HALF_BYTES>::encode_present_rgb8(sid, 1, 0, 128, 255);
        lcd.handle(cmd_id::MOVIE_PRESENT, &pres1, 20, &mut reply);
        assert_eq!(reply[0], MovieStatus::Ok as u8);
        assert_eq!(
            lcd.backlight_color(),
            LcdBacklightColor::from_rgb8(0, 128, 255)
        );
        assert_eq!(lcd.backlight_color().to_rgb8(), [0, 128, 255]);

        // Frame 2 with native 48-bit RGB16 FTM0 PWM values (0x0FFF, 0x1444, 0x0032)
        let chunk2 = [
            1,
            sid as u8,
            (sid >> 8) as u8,
            2,
            0,
            0,
            0,
            1,
            PixelFormat::Mono1BitPage as u8,
            0xFF,
        ];
        lcd.handle(cmd_id::MOVIE_CHUNK, &chunk2, 30, &mut reply);
        let ftm = LcdBacklightColor::new(0x0FFF, 0x1444, 0x0032);
        let pres2 = St7565LcdCompositor::<ST7565_HALF_BYTES>::encode_present_rgb16(sid, 2, ftm);
        lcd.handle(cmd_id::MOVIE_PRESENT, &pres2, 40, &mut reply);
        assert_eq!(reply[0], MovieStatus::Ok as u8);
        assert_eq!(lcd.backlight_color(), ftm);

        // Dual-half independent left/right RGB16 + DualRgb8 + invalid format error check
        let mut dual = St7565LcdCompositor::infinity_ergodox_dual();
        dual.handle(
            cmd_id::MOVIE_SESSION,
            &[1, session_subcmd::START, 0xF4, 0x01, 255],
            0,
            &mut reply,
        );
        let dsid = u16::from_le_bytes([reply[1], reply[2]]);
        let dchunk = [
            1,
            dsid as u8,
            (dsid >> 8) as u8,
            1,
            0,
            0,
            0,
            1,
            PixelFormat::Mono1BitPage as u8,
            0xF0,
        ];
        dual.handle(cmd_id::MOVIE_CHUNK, &dchunk, 10, &mut reply);
        let left_c = LcdBacklightColor::new(0xFFFF, 0x0000, 0x2000);
        let right_c = LcdBacklightColor::new(0x0000, 0x8000, 0xFFFF);
        let dpres = St7565LcdCompositor::<ST7565_DUAL_BYTES>::encode_present_dual_rgb16(
            dsid, 1, left_c, right_c,
        );
        dual.handle(cmd_id::MOVIE_PRESENT, &dpres, 20, &mut reply);
        assert_eq!(reply[0], MovieStatus::Ok as u8);
        assert_eq!(dual.backlight_color(), left_c);
        assert_eq!(dual.right_backlight_color(), right_c);

        // Frame 2 with DualRgb8
        let dchunk2 = [
            1,
            dsid as u8,
            (dsid >> 8) as u8,
            2,
            0,
            0,
            0,
            1,
            PixelFormat::Mono1BitPage as u8,
            0x0F,
        ];
        dual.handle(cmd_id::MOVIE_CHUNK, &dchunk2, 25, &mut reply);
        let dpres2 = [
            1,
            dsid as u8,
            (dsid >> 8) as u8,
            2,
            0,
            BacklightColorFormat::DualRgb8 as u8,
            255,
            0,
            0,
            0,
            255,
            0,
        ];
        dual.handle(cmd_id::MOVIE_PRESENT, &dpres2, 30, &mut reply);
        assert_eq!(reply[0], MovieStatus::Ok as u8);
        assert_eq!(dual.backlight_color().to_rgb8(), [255, 0, 0]);
        assert_eq!(dual.right_backlight_color().to_rgb8(), [0, 255, 0]);

        // Bad color format rejected cleanly
        let bad_pres = [1, dsid as u8, (dsid >> 8) as u8, 2, 0, 99];
        dual.handle(cmd_id::MOVIE_PRESENT, &bad_pres, 35, &mut reply);
        assert_eq!(reply[0], MovieStatus::InvalidParameter as u8);

        // Timeout restores backlight to BLACK
        assert!(dual.tick(600));
        assert_eq!(dual.backlight_color(), LcdBacklightColor::BLACK);
        assert_eq!(dual.right_backlight_color(), LcdBacklightColor::BLACK);
    }
}
