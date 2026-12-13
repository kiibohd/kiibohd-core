use crate::KllState;
use kll_core::pixel::PixelChannel;
use std::io::{self, Write};

pub(super) fn write_rust(mut out: impl Write, layer: Option<&KllState<'_>>) -> io::Result<()> {
    let mut pixels: Vec<_> = layer
        .into_iter()
        .flat_map(|layer| &layer.pixelmap)
        .collect();
    pixels.sort_unstable_by_key(|(&index, _)| index);
    writeln!(out, "/// Physical pixel channels in KLL declaration order.")?;
    writeln!(
        out,
        "pub const PIXEL_MAP: &[kll_core::pixel::PixelMapEntry<'static>] = &["
    )?;
    for (&index, pixel) in pixels {
        let index = checked_u16(index, "pixel")?;
        let scancode = pixel
            .scancode
            .map(|code| checked_u16(code, "scancode"))
            .transpose()?;
        writeln!(out, "    kll_core::pixel::PixelMapEntry {{ index: {index}, scancode: {scancode:?}, channels: &[")?;
        for &(channel, bits) in &pixel.channels {
            let channel = PixelChannel {
                index: checked_u16(channel, "channel")?,
                bits: u8::try_from(bits)
                    .ok()
                    .filter(|bits| *bits > 0)
                    .ok_or_else(|| invalid("pixel channel width must be 1..=255"))?,
            };
            let PixelChannel { index, bits } = channel;
            writeln!(
                out,
                "        kll_core::pixel::PixelChannel {{ index: {index}, bits: {bits} }},"
            )?;
        }
        writeln!(out, "    ] }},")?;
    }
    writeln!(out, "];")
}

fn checked_u16(value: usize, field: &str) -> io::Result<u16> {
    u16::try_from(value).map_err(|_| invalid(format!("{field} index {value} exceeds 65535")))
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::KllFile;
    use std::str::FromStr;

    #[test]
    fn emits_key_and_underglow_pixels_in_sorted_pixel_and_authored_channel_order() {
        let source = "P[9](40:8, 3:12, 22:8) : None;\nP[2-3](8:4) : S13;\n";
        let state = KllFile::from_str(source).unwrap().into_struct();
        assert_eq!(state.pixelmap[&9].channels, [(40, 8), (3, 12), (22, 8)]);
        let mut output = Vec::new();
        write_rust(&mut output, Some(&state)).unwrap();
        let output = String::from_utf8(output).unwrap();
        let start = |key: &str| output.find(key).unwrap();
        assert!(start("index: 2, scancode: Some(13)") < start("index: 3, scancode: Some(13)"));
        assert!(start("index: 3, scancode: Some(13)") < start("index: 9, scancode: None"));
        assert!(start("index: 40, bits: 8") < start("index: 3, bits: 12"));
        assert!(start("index: 3, bits: 12") < start("index: 22, bits: 8"));
    }

    #[test]
    fn rejects_unrepresentable_channel_fields() {
        for source in ["P[1](2:0) : None;\n", "P[1](65536:8) : None;\n"] {
            let state = KllFile::from_str(source).unwrap().into_struct();
            assert_eq!(
                write_rust(Vec::new(), Some(&state)).unwrap_err().kind(),
                io::ErrorKind::InvalidInput
            );
        }
    }
}
