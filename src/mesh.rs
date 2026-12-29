//! PS1 VRAM/TIM textures and the game's mesh formats.
use crate::disc::{i16_at, sections, u16_at, u32_at};
use anyhow::{Context, Result, bail};

pub struct Vram(Vec<u16>);

impl Vram {
    pub fn new() -> Self {
        Vram(vec![0; 1024 * 512])
    }

    fn put(&mut self, x: usize, y: usize, w: usize, h: usize, px: &[u8]) -> Result<()> {
        for j in 0..h {
            for i in 0..w {
                self.0[(y + j) % 512 * 1024 + (x + i) % 1024] = u16_at(px, (j * w + i) * 2)?;
            }
        }
        Ok(())
    }

    /// Loads one texture list of a texture section. Fighters and arenas use list 0 (the rest are
    /// blood and dirt); weapons have a list each.
    pub fn load(sec: &[u8], list: usize) -> Result<Vram> {
        let mut v = Vram::new();
        let list = sec.get(u32_at(sec, list * 4)?..).context("bad texture list")?;
        for i in 0..u32_at(list, 0)? {
            let e = 4 + i * 12;
            let tim = sec.get(u32_at(list, e)?..).context("bad TIM offset")?;
            let c = |k: usize| u16_at(list, e + 4 + k * 2).map(|x| x as usize);
            let (x, y, cx, cy) = (c(0)?, c(1)?, c(2)?, c(3)?);
            let mut p = 8;
            if u32_at(tim, 0)? != 0x10 {
                bail!("not a TIM");
            }
            if u32_at(tim, 4)? & 8 != 0 {
                v.put(cx, cy, u16_at(tim, p + 8)? as usize, u16_at(tim, p + 10)? as usize, &tim[p + 12..])?;
                p += u32_at(tim, p)?;
            }
            let px = tim.get(p + 12..).context("short TIM")?;
            v.put(x, y, u16_at(tim, p + 8)? as usize, u16_at(tim, p + 10)? as usize, px)?;
        }
        Ok(v)
    }

    /// Crops one texture page through one palette. Semi-transparent texels get half alpha.
    pub fn page(&self, m: &Mat, x0: usize, y0: usize, w: usize, h: usize) -> Vec<u8> {
        let (bx, by) = ((m.tpage & 15) as usize * 64, (m.tpage >> 4 & 1) as usize * 256);
        let pal = (m.clut >> 6 & 0x1ff) as usize * 1024 + (m.clut & 0x3f) as usize * 16;
        let at = |x: usize, y: usize| self.0[(y % 512) * 1024 + x % 1024];
        let mut out = Vec::with_capacity(w * h * 4);
        for y in y0..y0 + h {
            for x in x0..x0 + w {
                let c = match m.tpage >> 7 & 3 {
                    0 => self.0[(pal + (at(bx + x / 4, by + y) >> (x % 4 * 4) & 15) as usize) % self.0.len()],
                    1 => self.0[(pal + (at(bx + x / 2, by + y) >> (x % 2 * 8) & 255) as usize) % self.0.len()],
                    _ => at(bx + x, by + y),
                };
                out.extend_from_slice(&rgba(c, m.semi));
            }
        }
        out
    }
}

pub fn rgba(c: u16, semi: bool) -> [u8; 4] {
    let f = |s: u16| ((c >> s & 31) as u32 * 255 / 31) as u8;
    [
        f(0),
        f(5),
        f(10),
        if c == 0 {
            0
        } else if semi && c & 0x8000 != 0 {
            128
        } else {
            255
        },
    ]
}

/// A standalone TIM as RGBA. `rows` selects the palette row by x position (see stage pictures).
pub fn tim(d: &[u8], pal_row: usize) -> Result<(usize, usize, Vec<u8>)> {
    if u32_at(d, 0)? != 0x10 {
        bail!("not a TIM");
    }
    let fl = u32_at(d, 4)?;
    let mut p = 8;
    let mut pal = 0;
    if fl & 8 != 0 {
        pal = p + 12 + pal_row * u16_at(d, p + 8)? as usize * 2;
        p += u32_at(d, p)?;
    }
    let (ww, h) = (u16_at(d, p + 8)? as usize, u16_at(d, p + 10)? as usize);
    let w = ww * [4, 2, 1].get(fl & 3).context("24-bit TIM")?;
    let mut out = Vec::with_capacity(w * h * 4);
    for i in 0..w * h {
        let c = match fl & 3 {
            0 => u16_at(d, pal + ((*d.get(p + 12 + i / 2).context("short TIM")? >> (i % 2 * 4) & 15) as usize) * 2)?,
            1 => u16_at(d, pal + *d.get(p + 12 + i).context("short TIM")? as usize * 2)?,
            _ => u16_at(d, p + 12 + i * 2)?,
        };
        out.extend_from_slice(&rgba(c, false));
    }
    Ok((w, h, out))
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct Mat {
    pub tpage: u16,
    pub clut: u16,
    pub semi: bool,
    pub double: bool,
    pub unlit: bool,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Vert {
    pub pos: [f32; 3],
    pub nrm: [f32; 3],
    pub uv: [u8; 2],
    pub joints: [u8; 2],
    pub weight: f32, // of joints[0]; joints[1] gets the rest
}

#[derive(Default, Clone)]
pub struct Mesh {
    pub tris: Vec<(Mat, [Vert; 3])>,
    pub skipped: usize, // untextured helper polygons (shadow volumes)
}

impl Mesh {
    fn poly(&mut self, m: Mat, v: &[Vert]) {
        self.tris.push((m, [v[0], v[1], v[2]]));
        if v.len() == 4 {
            self.tris.push((m, [v[2], v[1], v[3]]));
        }
    }
}

fn vec3(d: &[u8], o: usize) -> Result<[f32; 3]> {
    Ok([i16_at(d, o)? as f32, i16_at(d, o + 2)? as f32, i16_at(d, o + 4)? as f32])
}
fn uv(d: &[u8], o: usize) -> Result<[u8; 2]> {
    Ok(u16_at(d, o)?.to_le_bytes())
}
fn byte(d: &[u8], o: usize) -> Result<usize> {
    Ok(*d.get(o).context("read past end")? as usize)
}

pub fn list(sec: &[u8]) -> Result<Vec<&[u8]>> {
    sections(sec)
}

/// A polygon's normal. The console loads x and y as one word, so one that starts in the middle of a word is z, x, y.
fn normal(d: &[u8], polygon: usize, offset: usize) -> Result<[f32; 3]> {
    let [a, b, c] = vec3(d, polygon + offset)?;
    Ok(if offset.is_multiple_of(4) { [a, b, c] } else { [b, c, a] })
}

/// Rigid mesh. Vertices stay in PS1 units; joints are left at 0.
pub fn rigid(d: &[u8]) -> Result<Mesh> {
    let (n, kind) = (u16_at(d, 0)? as usize, u16_at(d, 2)?);
    if n & 0x8000 != 0 || kind == 0 {
        bail!("mesh kind {kind} is not rigid");
    }
    let pos = (0..n).map(|i| vec3(d, 4 + i * 6)).collect::<Result<Vec<_>>>()?;
    let mut p = 4 + n * 6;
    p += p & 3;
    let mut mesh = Mesh::default();
    loop {
        let count = u16_at(d, p)? as usize;
        if count == 0 {
            return Ok(mesh);
        }
        let t = u16_at(d, p + 2)?;
        p += 4;
        if t == 0x20 || t == 0x21 {
            mesh.skipped += count;
            p += count * 4;
            continue;
        }
        if t & !0x1f != 0 || t & 4 == 0 {
            bail!("unknown polygon type {t:#x}");
        }
        let (quad, gouraud, unlit) = (t & 8 != 0, t & 16 != 0, t & 1 != 0);
        let corners = if quad { 4 } else { 3 };
        // byte offsets of the vertex indexes and normals
        let (idx, nrm, stride) = match (quad, gouraud) {
            (false, false) => (12, 16, 24),
            (true, false) => (14, 18, 24),
            (false, true) => (12, 16, 36),
            (true, true) => (16, 20, 44),
        };
        let stride = match (unlit, gouraud, quad) {
            (false, ..) => stride,
            (_, true, _) => bail!("unlit gouraud polygon"),
            (_, _, quad) => {
                if quad {
                    20
                } else {
                    16
                }
            } // no normal stored
        };
        for _ in 0..count {
            let mat = Mat {
                tpage: u16_at(d, p)? & 0x1ff,
                clut: u16_at(d, p + 4)?,
                semi: byte(d, p + 3)? & 2 != 0,
                double: t & 2 != 0,
                unlit,
            };
            let mut v = [Vert::default(); 4];
            for k in 0..corners {
                v[k] = Vert {
                    pos: *pos.get(byte(d, p + idx + k)?).context("vertex index out of range")?,
                    nrm: if unlit { [0., -1., 0.] } else { normal(d, p, nrm + if gouraud { k * 6 } else { 0 })? },
                    uv: uv(d, p + 6 + k * 2)?,
                    joints: [0, 0],
                    weight: 1.,
                };
            }
            mesh.poly(mat, &v[..corners]);
            p += stride;
        }
    }
}

/// Skeleton rows whose matrices the skinned mesh uses, in file order.
const DRAW: [usize; 13] = [6, 5, 4, 10, 9, 8, 3, 2, 17, 16, 14, 13, 12];

/// Skinned body. The game stores each blended vertex as two pre-weighted vectors, one per
/// bone; `bind` maps bone space to the bind pose and lets us undo that into real weights.
/// `offset(row)` is the bone's translation from its parent and `parent(row)` its parent.
pub fn skinned(
    d: &[u8],
    bind: &dyn Fn(usize, [f32; 3], bool) -> [f32; 3],
    offset: &dyn Fn(usize) -> [f32; 3],
    parent: &dyn Fn(usize) -> usize,
) -> Result<Mesh> {
    if u16_at(d, 0)? & 0x8000 == 0 {
        bail!("not a skinned mesh");
    }
    let mut p = 2;
    let mut normals = Vec::new();
    while i16_at(d, p)? != -1 {
        let row = *DRAW.get(u16_at(d, p)? as usize).context("bad normal bone")?;
        for i in 0..u16_at(d, p + 2)? as usize {
            normals.push(bind(row, vec3(d, p + 4 + i * 6)?, false));
        }
        p += 4 + u16_at(d, p + 2)? as usize * 6;
    }
    // p is one halfword before the first bone's vertex counts
    #[derive(Clone, Copy)]
    enum Slot {
        Empty,
        Half(usize, [f32; 3]),
        Done(Vert),
    }
    let mut buf = vec![Slot::Empty; 512];
    let mut cur = 0usize;
    let mut mesh = Mesh::default();
    let len = |v: [f32; 3]| v.iter().map(|x| x * x).sum::<f32>().sqrt();
    for (bi, &row) in DRAW.iter().enumerate() {
        let mut push = |cur: &mut usize, s: Slot| -> Result<usize> {
            *buf.get_mut(*cur).context("vertex buffer overflow")? = s;
            *cur += 1;
            Ok(0)
        };
        let whole = |v| Vert { pos: bind(row, v, true), joints: [row as u8, 0], weight: 1., ..Default::default() };
        let n = u16_at(d, p + 2)? as usize;
        p += 4;
        for _ in 0..n {
            push(&mut cur, Slot::Half(row, vec3(d, p)?))?;
            p += 12;
        }
        let blend = |s: Slot, v: [f32; 3], d: [f32; 3]| -> Result<Slot> {
            let Slot::Half(r1, a) = s else { bail!("blend target missing") };
            let b = [v[0] - d[0], v[1] - d[1], v[2] - d[2]];
            let (la, lb) = (len(a), len(b));
            let w = if la + lb > 0. { la / (la + lb) } else { 0.5 };
            let full = if w > 0.05 { a.map(|x| x / w) } else { a };
            Ok(Slot::Done(Vert {
                pos: bind(r1, full, true),
                joints: [r1 as u8, row as u8],
                weight: w,
                ..Default::default()
            }))
        };
        let nb = u16_at(d, p)? as usize;
        p += 2;
        let mut fixes = Vec::new();
        for _ in 0..nb {
            fixes.push((u16_at(d, p)? as usize, vec3(d, p + 2)?));
            p += 14;
        }
        let nc = u16_at(d, p)? as usize;
        p += 2;
        for _ in 0..nc {
            push(&mut cur, Slot::Half(row, vec3(d, p)?))?;
            p += 6;
        }
        let nd = u16_at(d, p)? as usize;
        p += 2;
        for _ in 0..nd {
            fixes.push((u16_at(d, p)? as usize, vec3(d, p + 2)?));
            p += 8;
        }
        let ne = u16_at(d, p)? as usize;
        p += 2;
        for _ in 0..ne {
            push(&mut cur, Slot::Done(whole(vec3(d, p)?)))?;
            p += 6;
        }
        for (i, (at, v)) in fixes.into_iter().enumerate() {
            let s = buf.get_mut(at).context("bad blend index")?;
            // Joint vertices were weighted in the child's space, whose origin is the child offset.
            let d = match *s {
                Slot::Half(r1, _) if i >= nb && parent(r1) == row => offset(r1),
                _ => [0.; 3],
            };
            *s = blend(*s, v, d)?;
        }
        p += 2;
        p += p & 3;
        loop {
            let count = u16_at(d, p)? as usize;
            if count == 0 {
                break;
            }
            let t = u16_at(d, p + 2)?;
            p += 4;
            let (corners, stride) = match t {
                0x26 | 0x28 => (3, 20),
                0x27 | 0x29 => (4, 24),
                _ => bail!("unknown skinned polygon type {t:#x}"),
            };
            for _ in 0..count {
                let mat = Mat {
                    clut: u16_at(d, p + 2)?,
                    tpage: u16_at(d, p + 6)? & 0x1ff,
                    semi: false,
                    double: false,
                    unlit: false,
                };
                let (idx, nb) = if corners == 3 { (12, 16) } else { (16, 20) };
                let packed = u32_at(d, p + nb)?;
                let mut v = [Vert::default(); 4];
                for k in 0..corners {
                    let Slot::Done(q) = buf[byte(d, p + idx + k)?] else { bail!("polygon uses an unfinished vertex") };
                    let ni = if k < 3 { packed >> (10 * k) & 0x3ff } else { u16_at(d, p + 14)? as usize };
                    v[k] = Vert { uv: uv(d, p + k * 4)?, nrm: *normals.get(ni).context("bad normal index")?, ..q };
                }
                mesh.poly(mat, &v[..corners]);
                p += stride;
            }
        }
        p += 2;
        if bi < 12 {
            while u16_at(d, p)? != 0xffff {
                let (a, b, c) = (u16_at(d, p)? as usize, u16_at(d, p + 2)? as usize, u16_at(d, p + 4)? as usize);
                for j in 0..c {
                    let s = *buf.get(a.wrapping_sub(j)).context("bad copy source")?;
                    *buf.get_mut(b + j).context("bad copy target")? = s;
                }
                p += 6;
            }
            cur = u16_at(d, p + 2)? as usize;
            p += 4;
        }
    }
    Ok(mesh)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// A floor looks up (-y), whether its polygons are triangles or quads.
    #[test]
    fn normals_in_the_middle_of_a_word_are_rotated() {
        let [zero, up] = [0i16.to_le_bytes(), (-4096i16).to_le_bytes()].map(|b| b.to_vec());
        for (kind, stride, offset, order) in [(0x04, 24, 16, [&zero, &up, &zero]), (0x0c, 24, 18, [&zero, &zero, &up])]
        {
            // Four corners of a square on the floor, then one group of one polygon.
            let mut d = vec![4, 0, 1, 0];
            d.extend(
                [[0i16, 0, 0], [100, 0, 0], [0, 0, 100], [100, 0, 100]]
                    .as_flattened()
                    .iter()
                    .flat_map(|v| v.to_le_bytes()),
            );
            d.extend([1, 0, kind, 0]);
            let mut polygon = vec![0; stride];
            polygon[if kind == 0x0c { 14 } else { 12 }..][..3].copy_from_slice(&[0, 1, 2]);
            polygon[offset..offset + 6].copy_from_slice(&order.map(|v| v.clone()).concat());
            d.extend(polygon);
            d.extend([0; 4]);
            let mesh = rigid(&d).unwrap();
            assert!(!mesh.tris.is_empty());
            for v in mesh.tris.iter().flat_map(|t| &t.1) {
                assert_eq!(v.nrm, [0., -4096., 0.], "kind {kind:#x}");
            }
        }
    }
}
