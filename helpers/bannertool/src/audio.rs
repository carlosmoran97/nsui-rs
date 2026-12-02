//! CWAV and RIFF/PCM conversion translated from bannertool's cwav.cpp/wav.cpp.
use anyhow::{Context, Result, ensure};

const MAX_AUDIO_BYTES: usize = 64 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct PcmAudio {
    pub channels: u16,
    pub sample_rate: u32,
    pub bits_per_sample: u16,
    pub interleaved: Vec<u8>,
}
impl PcmAudio {
    pub fn frames(&self) -> usize {
        self.interleaved.len() / self.channels as usize / (self.bits_per_sample as usize / 8)
    }
    fn validate(&self) -> Result<()> {
        ensure!(
            (1..=8).contains(&self.channels),
            "CWAV supports 1–8 channels"
        );
        ensure!(
            (1..=384_000).contains(&self.sample_rate),
            "Invalid audio sample rate"
        );
        ensure!(
            matches!(self.bits_per_sample, 8 | 16),
            "CWAV requires 8- or 16-bit PCM"
        );
        ensure!(
            self.interleaved.len() <= MAX_AUDIO_BYTES,
            "Audio exceeds the 64 MiB limit"
        );
        ensure!(
            self.interleaved
                .len()
                .is_multiple_of(self.channels as usize * (self.bits_per_sample as usize / 8)),
            "Audio ends in a partial sample frame"
        );
        Ok(())
    }
}
pub fn decode(bytes: &[u8]) -> Result<PcmAudio> {
    ensure!(
        bytes.len() <= MAX_AUDIO_BYTES,
        "Audio exceeds the 64 MiB limit"
    );
    if bytes.starts_with(b"OggS") {
        return crate::vorbis::decode(bytes);
    }
    ensure!(
        bytes.get(..4) == Some(b"RIFF") && bytes.get(8..12) == Some(b"WAVE"),
        "Expected a RIFF/WAVE audio file"
    );
    let declared = read32(bytes, 4)? as usize + 8;
    ensure!(declared <= bytes.len(), "Truncated RIFF/WAVE file");
    let mut at = 12;
    let mut fmt = None;
    let mut data = None;
    while at + 8 <= declared {
        let kind = &bytes[at..at + 4];
        let length = read32(bytes, at + 4)? as usize;
        let end = (at + 8)
            .checked_add(length)
            .context("WAV chunk length overflow")?;
        ensure!(end <= declared, "Truncated WAV chunk");
        let chunk = &bytes[at + 8..end];
        match kind {
            b"fmt " => {
                ensure!(fmt.is_none(), "Duplicate WAV fmt chunk");
                fmt = Some(chunk);
            }
            b"data" => {
                ensure!(data.is_none(), "Duplicate WAV data chunk");
                data = Some(chunk);
            }
            _ => {}
        }
        at = end + (length & 1);
    }
    let fmt = fmt.context("WAV is missing its fmt chunk")?;
    let data = data.context("WAV is missing its data chunk")?;
    ensure!(fmt.len() >= 16, "Truncated WAV format");
    let mut format = read16(fmt, 0)?;
    let channels = read16(fmt, 2)?;
    let sample_rate = read32(fmt, 4)?;
    let bits = read16(fmt, 14)?;
    if format == 0xfffe {
        ensure!(
            fmt.len() >= 40 && read16(fmt, 16)? >= 22,
            "Truncated extensible WAV format"
        );
        ensure!(
            fmt[26..40] == [0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xaa, 0, 0x38, 0x9b, 0x71],
            "Unsupported extensible WAV subtype"
        );
        format = read16(fmt, 24)?;
    }
    ensure!((1..=8).contains(&channels), "WAV must have 1–8 channels");
    ensure!(
        matches!((format, bits), (1, 8 | 16 | 24 | 32) | (3, 32 | 64)),
        "Only integer PCM or IEEE float WAV is supported"
    );
    let sample_bytes = bits as usize / 8;
    let block = channels as usize * sample_bytes;
    ensure!(
        read16(fmt, 12)? as usize == block && data.len().is_multiple_of(block),
        "WAV block alignment does not match its samples"
    );
    let (bits_per_sample, interleaved) = match (format, bits) {
        (1, 8 | 16) => (bits, data.to_vec()),
        (1, 24) => (
            16,
            data.chunks_exact(3).flat_map(|b| [b[1], b[2]]).collect(),
        ),
        (1, 32) => (
            16,
            data.chunks_exact(4).flat_map(|b| [b[2], b[3]]).collect(),
        ),
        (3, 32) => (
            16,
            data.chunks_exact(4)
                .flat_map(|b| {
                    float_sample(f32::from_le_bytes(b.try_into().unwrap()) as f64).to_le_bytes()
                })
                .collect(),
        ),
        (3, 64) => (
            16,
            data.chunks_exact(8)
                .flat_map(|b| float_sample(f64::from_le_bytes(b.try_into().unwrap())).to_le_bytes())
                .collect(),
        ),
        _ => unreachable!(),
    };
    let audio = PcmAudio {
        channels,
        sample_rate,
        bits_per_sample,
        interleaved,
    };
    audio.validate()?;
    Ok(audio)
}
fn float_sample(f: f64) -> i16 {
    if f.is_nan() {
        0
    } else {
        (f.clamp(-1., 1.) * 32768.).round().clamp(-32768., 32767.) as i16
    }
}

pub fn cwav(audio: &PcmAudio, looping: bool, loop_start: u32, loop_end: u32) -> Result<Vec<u8>> {
    audio.validate()?;
    let frames = audio.frames();
    let end = if loop_end == 0 {
        frames
    } else {
        loop_end as usize
    };
    ensure!(
        end <= frames && loop_start as usize <= end,
        "CWAV loop points are outside the audio"
    );
    ensure!(
        !looping || (loop_start as usize) < end,
        "A CWAV loop must contain at least one frame"
    );
    let channels = audio.channels as usize;
    let header_size = 0x40;
    let info_size = align32(0x20 + channels * (8 + 20));
    let data_size = 0x20 + audio.interleaved.len();
    let data_at = header_size + info_size;
    let file_size = data_at + data_size;
    let mut output = vec![0; file_size];
    output[..4].copy_from_slice(b"CWAV");
    put16(&mut output, 4, 0xfeff);
    put16(&mut output, 6, header_size as u16);
    put32(&mut output, 8, 0x0201_0000);
    put32(&mut output, 12, file_size as u32);
    put16(&mut output, 16, 2);
    reference(&mut output, 20, 0x7000, header_size as u32);
    put32(&mut output, 28, info_size as u32);
    reference(&mut output, 32, 0x7001, data_at as u32);
    put32(&mut output, 40, data_size as u32);
    let info = header_size;
    output[info..info + 4].copy_from_slice(b"INFO");
    put32(&mut output, info + 4, info_size as u32);
    output[info + 8] = u8::from(audio.bits_per_sample == 16);
    output[info + 9] = u8::from(looping);
    put32(&mut output, info + 12, audio.sample_rate);
    put32(&mut output, info + 16, loop_start);
    put32(&mut output, info + 20, end as u32);
    put32(&mut output, info + 28, channels as u32);
    let bytes_per_channel = audio.interleaved.len() / channels;
    for channel in 0..channels {
        reference(
            &mut output,
            info + 32 + channel * 8,
            0x7100,
            (4 + channels * 8 + channel * 20) as u32,
        );
        let chan = info + 32 + channels * 8 + channel * 20;
        reference(
            &mut output,
            chan,
            0x1f00,
            (24 + channel * bytes_per_channel) as u32,
        );
        reference(&mut output, chan + 8, 0, 0xffff_ffff);
    }
    output[data_at..data_at + 4].copy_from_slice(b"DATA");
    put32(&mut output, data_at + 4, data_size as u32);
    let bytes_per_sample = audio.bits_per_sample as usize / 8;
    for frame in 0..frames {
        for channel in 0..channels {
            let src = (frame * channels + channel) * bytes_per_sample;
            let dst = data_at + 32 + channel * bytes_per_channel + frame * bytes_per_sample;
            output[dst..dst + bytes_per_sample]
                .copy_from_slice(&audio.interleaved[src..src + bytes_per_sample]);
        }
    }
    Ok(output)
}

pub fn validate_cwav(bytes: &[u8]) -> Result<()> {
    ensure!(
        bytes.len() >= 0x40 && bytes.starts_with(b"CWAV"),
        "Invalid CWAV header"
    );
    ensure!(
        read16(bytes, 4)? == 0xfeff,
        "Only little-endian CWAV is supported"
    );
    ensure!(
        read32(bytes, 12)? as usize == bytes.len(),
        "CWAV declared size differs from its file size"
    );
    let info = read32(bytes, 24)? as usize;
    let data = read32(bytes, 36)? as usize;
    ensure!(
        bytes.get(info..info + 4) == Some(b"INFO") && bytes.get(data..data + 4) == Some(b"DATA"),
        "CWAV block references are invalid"
    );
    ensure!(
        info.checked_add(read32(bytes, 28)? as usize)
            .is_some_and(|n| n <= bytes.len())
            && data
                .checked_add(read32(bytes, 40)? as usize)
                .is_some_and(|n| n <= bytes.len()),
        "Truncated CWAV blocks"
    );
    Ok(())
}
pub(crate) fn put16(b: &mut [u8], o: usize, n: u16) {
    b[o..o + 2].copy_from_slice(&n.to_le_bytes());
}
pub(crate) fn put32(b: &mut [u8], o: usize, n: u32) {
    b[o..o + 4].copy_from_slice(&n.to_le_bytes());
}
pub(crate) fn read16(b: &[u8], o: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(
        b.get(o..o + 2)
            .context("Truncated 16-bit field")?
            .try_into()?,
    ))
}
pub(crate) fn read32(b: &[u8], o: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        b.get(o..o + 4)
            .context("Truncated 32-bit field")?
            .try_into()?,
    ))
}
fn reference(b: &mut [u8], o: usize, kind: u16, offset: u32) {
    put16(b, o, kind);
    put32(b, o + 4, offset);
}
fn align32(n: usize) -> usize {
    (n + 31) & !31
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stereo_deinterleaving_and_loop_fields() {
        let audio = PcmAudio {
            channels: 2,
            sample_rate: 22050,
            bits_per_sample: 16,
            interleaved: [1i16, 10, 2, 20, 3, 30]
                .into_iter()
                .flat_map(i16::to_le_bytes)
                .collect(),
        };
        let b = cwav(&audio, true, 1, 3).unwrap();
        validate_cwav(&b).unwrap();
        assert_eq!(read32(&b, 0x40 + 16).unwrap(), 1);
        let data = read32(&b, 36).unwrap() as usize + 32;
        assert_eq!(
            &b[data..data + 12],
            &[1i16, 2, 3, 10, 20, 30]
                .into_iter()
                .flat_map(i16::to_le_bytes)
                .collect::<Vec<_>>()
        );
        assert!(cwav(&audio, true, 3, 3).is_err());
    }
}
