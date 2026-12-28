//! Motion files (.BBM): clip tables plus a bit-packed pose stream.
use crate::disc::{Exe, i16_at, u16_at, u32_at};
use anyhow::{Context, Result, bail};

pub type Pose = [i16; 66];

pub struct Clip {
    pub name: String,
    pub frames: Vec<Pose>,
}

struct Bits<'a> {
    d: &'a [u8],
    at: usize,
}
impl Bits<'_> {
    fn get(&mut self, n: usize) -> Result<i32> {
        let mut v = 0;
        for _ in 0..n {
            // little-endian words, most significant bit first
            let b = *self.d.get((self.at / 8) ^ 3).context("motion stream ends early")?;
            v = v << 1 | (b >> (7 - self.at % 8) & 1) as i32;
            self.at += 1;
        }
        Ok(v)
    }
    fn zeros(&mut self, max: usize) -> Result<usize> {
        let mut n = 0;
        while n < max && self.get(1)? == 0 {
            n += 1;
        }
        Ok(n)
    }
}

fn wrap12(v: i32) -> i32 {
    (v << 20) >> 20
}

pub struct Stream<'a> {
    d: &'a [u8],
    base: [i32; 66],
    mode: [u8; 66],
}

impl<'a> Stream<'a> {
    pub fn new(d: &'a [u8]) -> Result<Self> {
        let mut b = Bits { d, at: 0 };
        let mut s = Stream { d, base: [0; 66], mode: [0; 66] };
        for i in 3..66 {
            s.base[i] = b.get(12)?;
        }
        for i in 3..66 {
            s.mode[i] = b.get(2)? as u8;
        }
        Ok(s)
    }

    /// Decodes frames `first..first+n`; every eighth frame is a key.
    pub fn frames(&self, first: usize, n: usize) -> Result<Vec<Pose>> {
        let mut out = Vec::with_capacity(n);
        let (mut b, mut val, mut vel) = (Bits { d: self.d, at: 0 }, [0i32; 66], [0i32; 66]);
        for f in first / 8 * 8..first + n {
            if f % 8 == 0 {
                let e = self.d.get(0x70 + f / 8 * 3..0x73 + f / 8 * 3).context("frame outside the stream")?;
                b.at = ((e[0] as usize) << 16 | (e[1] as usize) << 8 | e[2] as usize) + 0x380;
            }
            for i in 0..3 {
                val[i] = if b.get(1)? != 0 { b.get(16)? } else { 0 };
            }
            for i in 3..66 {
                if f % 8 == 0 {
                    val[i] = if b.get(1)? != 0 { b.get(12)? } else { self.base[i] };
                    vel[i] = 0;
                    continue;
                }
                let d = match self.mode[i] {
                    0 => 0,
                    2 => {
                        if b.get(1)? != 0 {
                            0
                        } else {
                            b.get(12)?
                        }
                    }
                    1 => {
                        let z = b.zeros(12)?;
                        let v = match z {
                            12 => 0x800 | b.get(11)?,
                            2.. => 1 << (z - 1) | b.get(z - 1)?,
                            _ => z as i32,
                        };
                        if v & 1 == 0 { v >> 1 } else { !(v >> 1) }
                    }
                    _ => {
                        if b.get(1)? == 0 {
                            0
                        } else {
                            let lo = b.get(4)?;
                            let z = b.zeros(8)?;
                            let v = match z {
                                8 => 0x80 | b.get(7)?,
                                2.. => 1 << (z - 1) | b.get(z - 1)?,
                                _ => z as i32,
                            };
                            let m = (v << 3 | lo & 7) + 1;
                            if lo & 8 != 0 { -m } else { m }
                        }
                    }
                };
                // deltas are second order: they change the velocity
                vel[i] += d;
                val[i] += vel[i];
            }
            if f >= first {
                let mut p = [0i16; 66];
                for i in 0..66 {
                    p[i] = if i < 3 { val[i] as i16 } else { wrap12(val[i]) as i16 };
                }
                out.push(p);
            }
        }
        Ok(out)
    }
}

fn state_name(exe: &Exe, id: usize) -> String {
    let Ok(p) = u32_at(exe.at(0x8008_d91c), id * 4) else { return format!("STATE{id}") };
    if id > 51 {
        return format!("STATE{id}");
    }
    exe.at(p).iter().take_while(|&&c| c > b' ').map(|&c| c as char).collect()
}

/// Every clip of a motion file, with messages for the ones that do not decode.
pub fn clips(d: &[u8], exe: &Exe, prefix: &str) -> Result<(Vec<Clip>, Vec<String>)> {
    if d.first() != Some(&b'M') {
        bail!("not a motion file");
    }
    let (b, c) = (u32_at(d, 4)?, u32_at(d, 8)?);
    let s = Stream::new(d.get(u32_at(d, 16)?..).context("bad stream offset")?)?;
    let (mut out, mut bad) = (Vec::new(), Vec::new());
    for i in 0..(c - b) / 4 {
        let (first, info) = (u16_at(d, b + i * 4)? as usize, c + u16_at(d, b + i * 4 + 2)? as usize);
        let st = u16_at(d, info)?.to_le_bytes();
        let name = format!("{prefix}{i:03}_{}", state_name(exe, st[0] as usize));
        match s.frames(first, st[1] as usize) {
            Ok(f) if !f.is_empty() => out.push(Clip { name, frames: f }),
            Ok(_) => bad.push(format!("{name}: no frames")),
            Err(e) => bad.push(format!("{name}: {e:#}")),
        }
    }
    Ok((out, bad))
}

/// WIN.DAT: seven sectors of raw poses per character.
pub fn win(d: &[u8], ch: usize) -> Result<Clip> {
    let at = ch * 14336;
    let mut frames = Vec::new();
    for f in 0..108 {
        let mut p = [0i16; 66];
        for (i, v) in p.iter_mut().enumerate() {
            *v = i16_at(d, at + f * 132 + i * 2)?;
        }
        if p == [0; 66] {
            break;
        }
        frames.push(p);
    }
    Ok(Clip { name: "WIN_POSE".into(), frames })
}

type M3 = [[f32; 3]; 3];
pub type Quat = [f32; 4];

fn mul(a: M3, b: M3) -> M3 {
    let mut r = [[0.; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            r[i][j] = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    r
}

/// Rz·Ry·Rx from 4096-per-turn angles, as a quaternion in glTF axes (y and z flipped).
pub fn euler(x: i16, y: i16, z: i16) -> Quat {
    let t = |a: i16| (a as f32 * std::f32::consts::TAU / 4096.).sin_cos();
    let ((sx, cx), (sy, cy), (sz, cz)) = (t(x), t(y), t(z));
    let m = mul(
        mul([[cz, -sz, 0.], [sz, cz, 0.], [0., 0., 1.]], [[cy, 0., sy], [0., 1., 0.], [-sy, 0., cy]]),
        [[1., 0., 0.], [0., cx, -sx], [0., sx, cx]],
    );
    let q = quat(m);
    [q[0], -q[1], -q[2], q[3]]
}

fn quat(m: M3) -> Quat {
    let t = m[0][0] + m[1][1] + m[2][2];
    let q = if t > 0. {
        let s = (t + 1.).sqrt() * 2.;
        [(m[2][1] - m[1][2]) / s, (m[0][2] - m[2][0]) / s, (m[1][0] - m[0][1]) / s, s / 4.]
    } else {
        let i = if m[0][0] > m[1][1] && m[0][0] > m[2][2] {
            0
        } else if m[1][1] > m[2][2] {
            1
        } else {
            2
        };
        let (j, k) = ((i + 1) % 3, (i + 2) % 3);
        let s = (1. + m[i][i] - m[j][j] - m[k][k]).sqrt() * 2.;
        let mut q = [0.; 4];
        q[i] = s / 4.;
        q[j] = (m[j][i] + m[i][j]) / s;
        q[k] = (m[k][i] + m[i][k]) / s;
        q[3] = (m[k][j] - m[j][k]) / s;
        q
    };
    let n = q.iter().map(|x| x * x).sum::<f32>().sqrt();
    q.map(|x| x / n)
}
