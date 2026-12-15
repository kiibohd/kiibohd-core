// Copyright 2026 Input Club / Kiibohd Contributors
//
// Licensed under the Apache License, Version 2.0, <LICENSE-APACHE or
// http://apache.org/licenses/LICENSE-2.0> or the MIT license <LICENSE-MIT or
// http://opensource.org/licenses/MIT>, at your option. This file may not be
// copied, modified, or distributed except according to those terms.

//! Fixed-point `no_std` keyboard audio synthesizer, HID-IO host PCM audio
//! streamer, and optional SAM4S `DACC` (`PB13` / `DAC0`) PDC driver.
//!
//! Designed for piezo buzzers (such as the Murata `PKMCS0909E4000-R1` on
//! Keystone) and 12-bit DAC outputs running at 44.1 kHz. Features:
//! - Default **muted** local key sounds (`AudioConfig::default().muted == true`).
//! - 4 original percussive presets (`QuietTactile`, `SharpClick`, `SoftClack`,
//!   `BeamSpring`) + `Off`.
//! - 4-voice polyphony with oldest-voice stealing and soft-clipping.
//! - Live **HID-IO host-streamed PCM playback** (`PcmU8` / `PcmS8` at
//!   11.025 kHz, 22.05 kHz, or 44.1 kHz with fixed-point linear upsampling)
//!   mixed smoothly with local voices so host applications can stream
//!   arbitrary clips, chimes, or event-triggered audio.
//! - Smooth DC operating-point ramp to 0 when idle, muted, suspended, or
//!   entering DFU (zero piezo DC bias and click-free transitions).

#![no_std]

#[cfg(feature = "sam4s-dacc")]
pub mod sam4_dacc;

pub const SAMPLE_RATE_HZ: u32 = 44_100;
pub const MAX_VOICES: usize = 4;
pub const DAC_MID_SCALE: u16 = 2048;
pub const DAC_MAX_SCALE: u16 = 4095;
/// Capacity in bytes of the lock-free host PCM streaming ring buffer
/// (~185 ms at 11.025 kHz 8-bit PCM, ~93 ms at 22.05 kHz).
pub const HOST_STREAM_BUF_LEN: usize = 2048;

/// Built-in percussive key-sound preset.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum AudioPreset {
    Off = 0,
    /// Subtle, short damped tactile thump (~6 ms).
    QuietTactile = 1,
    /// Crisp high-frequency click around piezo 4 kHz resonance (~8 ms).
    SharpClick = 2,
    /// Lower, warmer damped body clack (~11 ms).
    SoftClack = 3,
    /// Two-part beam-spring-inspired metallic snap + brief secondary ping (~16 ms).
    BeamSpring = 4,
}

impl AudioPreset {
    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::QuietTactile,
            2 => Self::SharpClick,
            3 => Self::SoftClack,
            4 => Self::BeamSpring,
            _ => Self::Off,
        }
    }
}

/// Wire sample encoding for host-streamed HID-IO audio chunks.
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum AudioStreamFormat {
    /// Unsigned 8-bit PCM (`0..=255`, centered at `128`).
    PcmU8 = 1,
    /// Signed 8-bit PCM (`-128..=127`, centered at `0`).
    PcmS8 = 2,
}

impl AudioStreamFormat {
    pub const fn from_u8(v: u8) -> Option<Self> {
        match v {
            1 => Some(Self::PcmU8),
            2 => Some(Self::PcmS8),
            _ => None,
        }
    }
}

/// Errors returned when starting a host PCM audio stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum AudioStreamError {
    /// Sample rate must be 11025, 22050, or 44100 Hz.
    UnsupportedSampleRate,
    /// Output is suspended (e.g. USB suspend or DFU).
    Suspended,
}

/// Live telemetry snapshot for host-streamed HID-IO audio.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct AudioStreamStatus {
    pub active: bool,
    pub sample_rate_hz: u16,
    pub format: AudioStreamFormat,
    pub gain: u8,
    pub queued_bytes: u16,
    pub free_bytes: u16,
    pub overflows: u16,
    pub underruns: u16,
}

/// Configuration for local percussive key sounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioConfig {
    pub muted: bool,
    pub volume: u8,
    pub preset: AudioPreset,
    pub upstroke: bool,
}

impl Default for AudioConfig {
    fn default() -> Self {
        Self {
            muted: true,
            volume: 64,
            preset: AudioPreset::QuietTactile,
            upstroke: false,
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Voice {
    active: bool,
    preset: AudioPreset,
    sample_idx: u16,
    duration: u16,
    phase: u32,
    phase_inc: u32,
    phase2: u32,
    phase2_inc: u32,
    gain: i32,
    lfsr: u32,
    age: u32,
}

impl Voice {
    const fn inactive() -> Self {
        Self {
            active: false,
            preset: AudioPreset::Off,
            sample_idx: 0,
            duration: 0,
            phase: 0,
            phase_inc: 0,
            phase2: 0,
            phase2_inc: 0,
            gain: 0,
            lfsr: 0xACE1,
            age: 0,
        }
    }

    fn next_sample(&mut self) -> i32 {
        if !self.active {
            return 0;
        }
        let i = self.sample_idx;
        if i >= self.duration {
            self.active = false;
            return 0;
        }
        self.sample_idx += 1;

        let mut x = self.lfsr;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.lfsr = x;
        let noise = ((x & 0xFFFF) as i32) - 32768;

        let osc1 = triangle_from_phase(self.phase);
        self.phase = self.phase.wrapping_add(self.phase_inc);
        let osc2 = triangle_from_phase(self.phase2);
        self.phase2 = self.phase2.wrapping_add(self.phase2_inc);

        let rem = (self.duration - i) as i32;
        let dur = self.duration.max(1) as i32;
        let env_lin = (rem * 256) / dur;
        let mut env = (env_lin * env_lin) >> 8;
        if i < 16 {
            env = (env * (i as i32 + 1)) / 16;
        }

        let raw = match self.preset {
            AudioPreset::Off => 0,
            AudioPreset::QuietTactile => {
                let click = if i < 40 { noise >> 3 } else { 0 };
                ((osc1 * 3 + osc2) >> 2) + click
            }
            AudioPreset::SharpClick => {
                let snap = if i < 64 { noise >> 2 } else { 0 };
                osc1 + (osc2 >> 1) + snap
            }
            AudioPreset::SoftClack => {
                let thud = if i < 50 { noise >> 3 } else { 0 };
                osc1 + (osc2 >> 2) + thud
            }
            AudioPreset::BeamSpring => {
                if i < 180 {
                    let snap = if i < 48 { noise >> 2 } else { 0 };
                    osc1 + snap
                } else if i < 220 {
                    osc2 >> 2
                } else {
                    let sec_rem = (self.duration - i) as i32;
                    let sec_dur = (self.duration - 220).max(1) as i32;
                    let sec_env = (sec_rem * 256) / sec_dur;
                    env = (sec_env * sec_env) >> 8;
                    let ping = if i < 252 { noise >> 3 } else { 0 };
                    ((osc2 * 3 + osc1) >> 2) + ping
                }
            }
        };

        let shaped = (raw * env) >> 11;
        (shaped * self.gain) >> 8
    }
}

/// Bounded ring-buffered host PCM audio stream with integer linear upsampling to 44.1 kHz.
struct HostPcmStream {
    active: bool,
    format: AudioStreamFormat,
    sample_rate_hz: u16,
    /// Upsample ratio into 44.1 kHz output: 1 (44.1k), 2 (22.05k), or 4 (11.025k).
    upsample: u8,
    sub_step: u8,
    gain: u8,
    prev_sample: i32,
    curr_sample: i32,
    buf: [u8; HOST_STREAM_BUF_LEN],
    read_idx: usize,
    write_idx: usize,
    len: usize,
    overflows: u16,
    underruns: u16,
}

impl HostPcmStream {
    const fn new() -> Self {
        Self {
            active: false,
            format: AudioStreamFormat::PcmU8,
            sample_rate_hz: 11_025,
            upsample: 4,
            sub_step: 0,
            gain: 180,
            prev_sample: 0,
            curr_sample: 0,
            buf: [0u8; HOST_STREAM_BUF_LEN],
            read_idx: 0,
            write_idx: 0,
            len: 0,
            overflows: 0,
            underruns: 0,
        }
    }

    fn start(
        &mut self,
        sample_rate_hz: u16,
        format: AudioStreamFormat,
        gain: u8,
    ) -> Result<(), AudioStreamError> {
        let upsample = match sample_rate_hz {
            11_025 => 4,
            22_050 => 2,
            44_100 => 1,
            _ => return Err(AudioStreamError::UnsupportedSampleRate),
        };
        self.active = true;
        self.format = format;
        self.sample_rate_hz = sample_rate_hz;
        self.upsample = upsample;
        self.sub_step = upsample; // fetch first sample immediately on render
        self.gain = gain;
        self.prev_sample = 0;
        self.curr_sample = 0;
        self.read_idx = 0;
        self.write_idx = 0;
        self.len = 0;
        self.overflows = 0;
        self.underruns = 0;
        Ok(())
    }

    fn stop(&mut self) {
        self.active = false;
        self.read_idx = 0;
        self.write_idx = 0;
        self.len = 0;
        self.prev_sample = 0;
        self.curr_sample = 0;
    }

    fn push(&mut self, samples: &[u8]) -> usize {
        if !self.active {
            return 0;
        }
        let mut accepted = 0usize;
        for &b in samples {
            if self.len >= HOST_STREAM_BUF_LEN {
                self.overflows = self.overflows.saturating_add(1);
                break;
            }
            self.buf[self.write_idx] = b;
            self.write_idx = (self.write_idx + 1) % HOST_STREAM_BUF_LEN;
            self.len += 1;
            accepted += 1;
        }
        accepted
    }

    fn has_audio(&self) -> bool {
        self.active && (self.len > 0 || self.sub_step < self.upsample)
    }

    fn status(&self) -> AudioStreamStatus {
        AudioStreamStatus {
            active: self.active,
            sample_rate_hz: self.sample_rate_hz,
            format: self.format,
            gain: self.gain,
            queued_bytes: self.len as u16,
            free_bytes: (HOST_STREAM_BUF_LEN - self.len) as u16,
            overflows: self.overflows,
            underruns: self.underruns,
        }
    }

    #[inline]
    fn decode_byte(&self, b: u8) -> i32 {
        let centered = match self.format {
            AudioStreamFormat::PcmU8 => i32::from(b) - 128,
            AudioStreamFormat::PcmS8 => i32::from(b as i8),
        };
        // Scale -128..=+127 into roughly -2048..=+2032 before gain scaling.
        centered * 16
    }

    fn next_sample(&mut self) -> i32 {
        if !self.active {
            return 0;
        }
        if self.sub_step >= self.upsample {
            if self.len == 0 {
                if self.curr_sample != 0 {
                    self.underruns = self.underruns.saturating_add(1);
                    self.prev_sample = self.curr_sample;
                    self.curr_sample = 0;
                }
                return 0;
            }
            let raw = self.buf[self.read_idx];
            self.read_idx = (self.read_idx + 1) % HOST_STREAM_BUF_LEN;
            self.len -= 1;
            self.prev_sample = self.curr_sample;
            self.curr_sample = self.decode_byte(raw);
            self.sub_step = 0;
        }
        self.sub_step += 1;
        let interp = if self.upsample == 1 {
            self.curr_sample
        } else {
            let num = i32::from(self.sub_step);
            let den = i32::from(self.upsample);
            self.prev_sample + ((self.curr_sample - self.prev_sample) * num) / den
        };
        (interp * i32::from(self.gain)) >> 8
    }
}

#[inline]
fn triangle_from_phase(phase: u32) -> i32 {
    let top = (phase >> 16) as i32;
    if top < 32768 {
        top - 16384
    } else {
        49151 - top
    }
}

#[inline]
const fn phase_inc_hz(hz: u32) -> u32 {
    (((hz as u64) << 32) / (SAMPLE_RATE_HZ as u64)) as u32
}

/// Polyphonic percussive + host-streamed audio renderer producing 12-bit DAC samples (`0..=4095`).
pub struct AudioEngine {
    pub config: AudioConfig,
    voices: [Voice; MAX_VOICES],
    stream: HostPcmStream,
    clock: u32,
    dc_level: u16,
    suspended: bool,
    underrun_count: u32,
}

impl Default for AudioEngine {
    fn default() -> Self {
        Self::new(AudioConfig::default())
    }
}

impl AudioEngine {
    pub const fn new(config: AudioConfig) -> Self {
        Self {
            config,
            voices: [Voice::inactive(); MAX_VOICES],
            stream: HostPcmStream::new(),
            clock: 0,
            dc_level: 0,
            suspended: false,
            underrun_count: 0,
        }
    }

    pub fn set_config(&mut self, config: AudioConfig) {
        self.config = config;
        if config.muted || config.preset == AudioPreset::Off {
            self.silence_voices();
        }
    }

    pub fn set_suspended(&mut self, suspended: bool) {
        self.suspended = suspended;
        if suspended {
            self.silence_all();
        }
    }

    pub fn silence_voices(&mut self) {
        for v in &mut self.voices {
            v.active = false;
        }
    }

    pub fn silence_all(&mut self) {
        self.silence_voices();
        self.stream.stop();
    }

    pub fn is_idle(&self) -> bool {
        self.dc_level == 0 && !self.voices.iter().any(|v| v.active) && !self.stream.has_audio()
    }

    pub fn note_underrun(&mut self) {
        self.underrun_count = self.underrun_count.saturating_add(1);
    }

    pub fn underruns(&self) -> u32 {
        self.underrun_count
    }

    /// Start (or reset) a host-streamed PCM audio session over HID-IO.
    pub fn start_host_stream(
        &mut self,
        sample_rate_hz: u16,
        format: AudioStreamFormat,
        gain: u8,
    ) -> Result<(), AudioStreamError> {
        if self.suspended {
            return Err(AudioStreamError::Suspended);
        }
        self.stream.start(sample_rate_hz, format, gain)
    }

    /// Append host-streamed PCM sample bytes into the streaming ring buffer.
    /// Returns the number of bytes accepted.
    pub fn push_host_audio(&mut self, samples: &[u8]) -> usize {
        if self.suspended {
            return 0;
        }
        self.stream.push(samples)
    }

    /// Stop an active host-streamed PCM audio session immediately.
    pub fn stop_host_stream(&mut self) {
        self.stream.stop();
    }

    /// Inspect current host PCM stream buffer fill and error counters.
    pub fn host_stream_status(&self) -> AudioStreamStatus {
        self.stream.status()
    }

    /// Trigger a key sound from a confirmed physical switch transition (`down = true` for press,
    /// `down = false` for release). Respects mute, suspend, and `upstroke` configuration.
    pub fn trigger_transition(&mut self, down: bool) {
        if self.suspended || self.config.muted || self.config.volume == 0 {
            return;
        }
        if !down && !self.config.upstroke {
            return;
        }
        let preset = self.config.preset;
        if preset == AudioPreset::Off {
            return;
        }
        let vol = if down {
            self.config.volume
        } else {
            (u16::from(self.config.volume) * 3 / 5) as u8
        };
        self.spawn_voice(preset, vol, !down);
    }

    /// Preview a specific preset (e.g., from HID-IO `0x0065` preview command), even if muted.
    pub fn preview_preset(&mut self, preset: AudioPreset) {
        if self.suspended || preset == AudioPreset::Off {
            return;
        }
        let vol = self.config.volume.max(80);
        self.spawn_voice(preset, vol, false);
    }

    fn spawn_voice(&mut self, preset: AudioPreset, volume: u8, is_upstroke: bool) {
        self.clock = self.clock.wrapping_add(1);
        let mut slot = 0usize;
        let mut oldest_age = u32::MAX;
        for (idx, v) in self.voices.iter().enumerate() {
            if !v.active {
                slot = idx;
                break;
            }
            if v.age < oldest_age {
                oldest_age = v.age;
                slot = idx;
            }
        }

        let pitch_shift = if is_upstroke { 280 } else { 0 };
        let (dur, f1, f2) = match preset {
            AudioPreset::Off => return,
            AudioPreset::QuietTactile => (265, 1650 + pitch_shift, 3100 + pitch_shift),
            AudioPreset::SharpClick => (350, 3950 + pitch_shift, 5200 + pitch_shift),
            AudioPreset::SoftClack => (480, 1180 + pitch_shift, 2240 + pitch_shift),
            AudioPreset::BeamSpring => (710, 3400 + pitch_shift, 4350 + pitch_shift),
        };

        self.voices[slot] = Voice {
            active: true,
            preset,
            sample_idx: 0,
            duration: dur,
            phase: 0,
            phase_inc: phase_inc_hz(f1),
            phase2: 0,
            phase2_inc: phase_inc_hz(f2),
            gain: i32::from(volume),
            lfsr: 0xACE1 ^ self.clock.wrapping_mul(0x9E37_79B9) | 1,
            age: self.clock,
        };
    }

    /// Render `out.len()` 12-bit unsigned DAC half-words (`0..=4095`).
    /// Returns `true` if audio is still active or ramping DC level, `false` when completely quiet.
    pub fn render_block(&mut self, out: &mut [u16]) -> bool {
        let mut any_active = false;
        for sample in out.iter_mut() {
            let voices_live = self.voices.iter().any(|v| v.active);
            let stream_live = self.stream.has_audio();
            if voices_live || stream_live {
                any_active = true;
                if self.dc_level < DAC_MID_SCALE {
                    self.dc_level = self.dc_level.saturating_add(32).min(DAC_MID_SCALE);
                }
                let mut mix = 0i32;
                for v in &mut self.voices {
                    mix += v.next_sample();
                }
                if stream_live {
                    mix += self.stream.next_sample();
                }
                let clamped = mix.clamp(-2047, 2047);
                let dac_val =
                    (i32::from(self.dc_level) + clamped).clamp(0, i32::from(DAC_MAX_SCALE));
                *sample = dac_val as u16;
            } else if self.dc_level > 0 {
                any_active = true;
                self.dc_level = self.dc_level.saturating_sub(32);
                *sample = self.dc_level;
            } else {
                *sample = 0;
            }
        }
        any_active
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_is_muted_and_renders_exact_silence() {
        let mut eng = AudioEngine::default();
        assert!(eng.config.muted);
        eng.trigger_transition(true);
        let mut buf = [0xFFFFu16; 256];
        assert!(!eng.render_block(&mut buf));
        assert!(buf.iter().all(|&s| s == 0));
        assert!(eng.is_idle());
    }

    #[test]
    fn all_four_presets_produce_distinct_bounded_waveforms_and_drain_to_zero() {
        let mut energies = [0u64; 4];
        for (idx, preset) in [
            AudioPreset::QuietTactile,
            AudioPreset::SharpClick,
            AudioPreset::SoftClack,
            AudioPreset::BeamSpring,
        ]
        .iter()
        .enumerate()
        {
            assert_eq!(AudioPreset::from_u8(*preset as u8), *preset);
            let mut eng = AudioEngine::new(AudioConfig {
                muted: false,
                volume: 180,
                preset: *preset,
                upstroke: false,
            });
            eng.trigger_transition(true);
            let mut total_energy = 0u64;
            let mut blocks = 0;
            let mut buf = [0u16; 256];
            while eng.render_block(&mut buf) {
                blocks += 1;
                assert!(blocks < 40, "preset {:?} failed to decay cleanly", preset);
                for &s in &buf {
                    assert!(s <= DAC_MAX_SCALE);
                    total_energy += s.abs_diff(DAC_MID_SCALE) as u64;
                }
            }
            assert!(eng.is_idle());
            assert_eq!(buf[buf.len() - 1], 0);
            assert!(total_energy > 50_000, "preset {:?} too quiet", preset);
            energies[idx] = total_energy;
        }
        assert_eq!(AudioPreset::from_u8(99), AudioPreset::Off);
        assert_ne!(energies[0], energies[1]);
        assert_ne!(energies[1], energies[2]);
        assert_ne!(energies[2], energies[3]);
    }

    #[test]
    fn burst_chords_cap_polyphony_without_clipping_wrap_and_mute_ramps_smoothly() {
        let mut eng = AudioEngine::new(AudioConfig {
            muted: false,
            volume: 255,
            preset: AudioPreset::BeamSpring,
            upstroke: true,
        });
        for _ in 0..8 {
            eng.trigger_transition(true);
            eng.trigger_transition(false);
        }
        let mut buf = [0u16; 256];
        assert!(eng.render_block(&mut buf));
        assert!(buf.iter().all(|&s| s <= DAC_MAX_SCALE));

        eng.set_config(AudioConfig {
            muted: true,
            ..eng.config
        });
        let mut prev = buf[255];
        let mut drained = false;
        for _ in 0..10 {
            let active = eng.render_block(&mut buf);
            for &s in &buf {
                assert!(s.abs_diff(prev) <= 2100);
                prev = s;
            }
            if !active {
                drained = true;
                break;
            }
        }
        assert!(drained && eng.is_idle() && prev == 0);
        eng.note_underrun();
        assert_eq!(eng.underruns(), 1);
    }

    #[test]
    fn host_pcm_stream_upsamples_mixes_and_drains_cleanly() {
        assert_eq!(
            AudioStreamFormat::from_u8(1),
            Some(AudioStreamFormat::PcmU8)
        );
        assert_eq!(
            AudioStreamFormat::from_u8(2),
            Some(AudioStreamFormat::PcmS8)
        );
        assert_eq!(AudioStreamFormat::from_u8(9), None);

        let mut eng = AudioEngine::default(); // local keyclicks muted
        assert_eq!(
            eng.start_host_stream(8_000, AudioStreamFormat::PcmU8, 200),
            Err(AudioStreamError::UnsupportedSampleRate)
        );
        // Start 11.025 kHz unsigned 8-bit PCM stream
        eng.start_host_stream(11_025, AudioStreamFormat::PcmU8, 220)
            .unwrap();
        let mut square = [0u8; 64];
        for (i, s) in square.iter_mut().enumerate() {
            *s = if (i / 4) % 2 == 0 { 220 } else { 36 };
        }
        assert_eq!(eng.push_host_audio(&square), 64);
        let st = eng.host_stream_status();
        assert!(st.active && st.queued_bytes == 64 && st.overflows == 0);

        // 64 samples @ 11.025 kHz = 256 samples @ 44.1 kHz
        let mut out = [0u16; 256];
        assert!(eng.render_block(&mut out));
        assert!(out.iter().all(|&s| s <= DAC_MAX_SCALE));
        assert!(out.iter().any(|&s| s > DAC_MID_SCALE + 200));
        assert!(out.iter().any(|&s| s < DAC_MID_SCALE - 200));

        // Drains cleanly to 0 DC once stream buffer empties
        let mut drained = false;
        for _ in 0..8 {
            if !eng.render_block(&mut out) {
                drained = true;
                break;
            }
        }
        assert!(drained && eng.is_idle() && out[255] == 0);

        // Signed 8-bit 44.1 kHz + overflow tracking + suspend handling
        eng.start_host_stream(44_100, AudioStreamFormat::PcmS8, 200)
            .unwrap();
        let big = [64u8; HOST_STREAM_BUF_LEN + 10];
        assert_eq!(eng.push_host_audio(&big), HOST_STREAM_BUF_LEN);
        assert_eq!(eng.host_stream_status().overflows, 1);
        assert!(eng.render_block(&mut out));

        eng.set_suspended(true);
        assert!(!eng.host_stream_status().active);
        assert_eq!(
            eng.start_host_stream(22_050, AudioStreamFormat::PcmU8, 128),
            Err(AudioStreamError::Suspended)
        );
        assert_eq!(eng.push_host_audio(&[128, 200]), 0);
        eng.set_suspended(false);
        eng.preview_preset(AudioPreset::SharpClick);
        assert!(eng.render_block(&mut out));
        eng.stop_host_stream();
    }
}
