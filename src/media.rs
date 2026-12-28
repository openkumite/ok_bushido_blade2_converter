//! Sound banks (SPU ADPCM), the XA streams' channels, and ffmpeg for the final encodes.
use crate::disc::*;
use anyhow::{Context, Result, bail};
pub use ok_converter_common::psx::Pcm;
use ok_converter_common::psx::decode_xa;
use std::{
    collections::BTreeMap,
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
};

const K0: [i32; 5] = [0, 60, 115, 98, 122];
const K1: [i32; 5] = [0, 0, -52, -55, -60];

fn step(nibble: u8, shift: u32, filter: usize, h: &mut [i32; 2]) -> i16 {
    let s = ((nibble as i32) << 28 >> 16) >> shift;
    let v = (s + ((h[0] * K0[filter] + h[1] * K1[filter] + 32) >> 6)).clamp(-32768, 32767);
    *h = [v, h[0]];
    v as i16
}

/// Every interleaved audio stream of an XA file, by (file, channel) number.
pub fn xa(sectors: &[u8]) -> Result<Vec<((u8, u8), Pcm)>> {
    let mut streams: BTreeMap<(u8, u8), Vec<Vec<u8>>> = BTreeMap::new();
    // (byte 18 bit 2: an audio sector)
    for s in sectors.as_chunks::<2352>().0.iter().filter(|s| s[18] & 4 != 0) {
        streams.entry((s[16], s[17])).or_default().push(s.to_vec());
    }
    streams.into_iter().map(|(k, s)| Ok((k, decode_xa(&s)?))).collect()
}

fn vag(d: &[u8]) -> Vec<i16> {
    let (mut out, mut h) = (Vec::new(), [0; 2]);
    for b in d.as_chunks::<16>().0 {
        let (shift, filter) = ((b[0] & 15).min(12) as u32, (b[0] >> 4).min(4) as usize);
        for i in 0..28 {
            let v = b[2 + i / 2];
            out.push(step(if i % 2 == 0 { v & 15 } else { v >> 4 }, shift, filter, &mut h));
        }
        if b[1] & 1 != 0 {
            break;
        }
    }
    out
}

/// A sample of a sound bank. `raw` tells copies in other files apart.
pub struct Sample<'a> {
    pub bank: usize,
    pub number: usize,
    pub raw: &'a [u8],
    pub pcm: Pcm,
}

/// Every sample of every sound bank found in a file, silent ones left out.
pub fn banks(d: &[u8]) -> Result<Vec<Sample<'_>>> {
    let mut out = Vec::new();
    let heads: Vec<usize> = d.windows(4).enumerate().filter(|(_, w)| w == b"pBAV").map(|(i, _)| i).collect();
    for (bank, &p) in heads.iter().enumerate() {
        // The bank's small directory sits just before the VAB: [0x10, VAB, samples, end]
        let base = (1..=0x80)
            .filter_map(|k| p.checked_sub(k * 4))
            .find(|&b| u32_at(d, b).ok() == Some(0x10) && u32_at(d, b + 4).ok() == Some(p - b));
        let mut at = base.context("sound bank without a directory")?;
        at += u32_at(d, at + 8)?;
        let programs = u16_at(d, p + 18)? as usize;
        let count = u16_at(d, p + 22)? as usize;
        let sizes = p + 0x820 + programs * 0x200;
        for i in 1..=count {
            let n = u16_at(d, sizes + i * 2)? as usize * 8;
            let raw = d.get(at..at + n).context("sample outside the file")?;
            at += n;
            // Pitch comes from the first tone that uses the sample; one-key tones say which key.
            let mut rate = 22050.;
            for t in 0..programs * 16 {
                let e = d.get(p + 0x820 + t * 32..p + 0x840 + t * 32).context("sound bank cut short")?;
                if i16_at(e, 22)? as usize == i {
                    let key = if e[6] == e[7] { e[6] as f32 } else { 60. };
                    rate = 44100. * 2f32.powf((key - e[4] as f32 - e[5] as f32 / 128.) / 12.);
                    break;
                }
            }
            let data = vag(raw);
            if data.iter().any(|&x| x != 0) {
                let pcm = Pcm { rate: rate.clamp(4000., 48000.) as u32, channels: 1, samples: data };
                out.push(Sample { bank, number: i, raw, pcm });
            }
        }
    }
    Ok(out)
}

pub fn has_ffmpeg() -> bool {
    Command::new("ffmpeg").arg("-version").output().is_ok_and(|o| o.status.success())
}

/// A temporary file, removed when dropped.
struct Temp(PathBuf);
impl Temp {
    fn new(ext: &str) -> Temp {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        Temp(std::env::temp_dir().join(format!("ok_bushido_blade2_{}_{n}.{ext}", std::process::id())))
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Runs ffmpeg with `input` on its stdin and returns the file it makes (it cannot write MP4 to a pipe).
fn ffmpeg(args: &str, input: &[u8], ext: &str) -> Result<Vec<u8>> {
    let out = Temp::new(ext);
    let mut c = Command::new("ffmpeg")
        .args(["-v", "error", "-y"])
        .args(args.split(' '))
        .args(["-movflags", "+faststart"])
        .arg(&out.0)
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("cannot run ffmpeg")?;
    if let Some(mut i) = c.stdin.take() {
        // a write error means ffmpeg quit; its own message below says why
        let _ = i.write_all(input);
    }
    let o = c.wait_with_output()?;
    if !o.status.success() {
        bail!("ffmpeg: {}", String::from_utf8_lossy(&o.stderr).trim());
    }
    Ok(std::fs::read(&out.0)?)
}

pub fn m4a(p: &Pcm) -> Result<Vec<u8>> {
    let bytes: Vec<u8> = p.samples.iter().flat_map(|x| x.to_le_bytes()).collect();
    let kbps = if p.channels == 2 { 160 } else { 96 };
    // AAC only has fixed rates; 44.1 kHz covers everything the PS1 can play
    let args = format!("-f s16le -ar {} -ac {} -i - -ar 44100 -c:a aac -b:a {kbps}k", p.rate, p.channels);
    ffmpeg(&args, &bytes, "m4a")
}

/// A movie, from its raw sectors.
pub fn mp4(sectors: &[u8]) -> Result<Vec<u8>> {
    // ffmpeg guesses 15 fps; the sector timing (3320 frames in 16618 sectors at 150/s) gives 30
    let args = "-r 30 -f psxstr -i - -c:v libx264 -crf 16 -preset slow -pix_fmt yuv420p -c:a aac -b:a 160k";
    ffmpeg(args, sectors, "mp4")
}
