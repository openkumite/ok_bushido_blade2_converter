//! The skeleton shared by every fighter, and poses on it.
use crate::disc::{Exe, i16_at};
use crate::glb::conv;
use crate::motion::{Pose, Quat, euler};
use anyhow::Result;

pub const ROWS: usize = 21;
const NAMES: [&str; ROWS] = [
    "root",
    "pelvis",
    "chest",
    "head",
    "shoulder_L",
    "upperarm_L",
    "forearm_L",
    "hand_L",
    "shoulder_R",
    "upperarm_R",
    "forearm_R",
    "hand_R",
    "hips",
    "thigh_L",
    "shin_L",
    "foot_L",
    "thigh_R",
    "shin_R",
    "foot_R",
    "weapon_1",
    "weapon_2",
];
/// Joint whose angles drive rows 2..=18.
const JOINT: [usize; 17] = [8, 9, 14, 15, 16, 17, 10, 11, 12, 13, 1, 2, 3, 4, 5, 6, 7];

pub fn name(row: usize) -> &'static str {
    NAMES[row]
}

/// First pose index of a row's angles.
pub fn slot_joint(row: usize) -> Option<usize> {
    match row {
        2..=18 => Some(JOINT[row - 2] * 3),
        19 => Some(57),
        20 => Some(63),
        _ => None,
    }
}

pub struct Rig {
    pub parent: [usize; ROWS],
    pub offset: [[f32; 3]; ROWS], // PS1 units
}

impl Rig {
    pub fn new(exe: &Exe, scale: f32) -> Result<Rig> {
        let t = exe.at(0x8009_4b96);
        let mut r = Rig { parent: [0; ROWS], offset: [[0.; 3]; ROWS] };
        for i in 0..ROWS {
            r.parent[i] = i16_at(t, i * 10)?.max(0) as usize;
            for k in 0..3 {
                r.offset[i][k] = i16_at(t, i * 10 + 2 + k * 2)? as f32 * scale;
            }
        }
        Ok(r)
    }

    /// The hips point the other way along x than the chest, so the leg chain is turned
    /// half a turn about z in the bind pose; everything else is unrotated.
    fn flipped(row: usize) -> bool {
        (12..=18).contains(&row)
    }

    fn origin(&self, row: usize) -> [f32; 3] {
        let mut o = [0.; 3];
        let mut r = row;
        while r != 0 {
            let p = self.parent[r];
            let s = if Self::flipped(p) { -1. } else { 1. };
            let d = self.offset[r];
            o = [o[0] + s * d[0], o[1] + s * d[1], o[2] + d[2]];
            r = p;
        }
        o
    }

    pub fn bind(&self, row: usize, v: [f32; 3], point: bool) -> [f32; 3] {
        let s = if Self::flipped(row) { -1. } else { 1. };
        let o = if point { self.origin(row) } else { [0.; 3] };
        [s * v[0] + o[0], s * v[1] + o[1], v[2] + o[2]]
    }

    /// Column-major inverse of the bind matrix, in glTF axes.
    pub fn inverse_bind(&self, row: usize) -> [f32; 16] {
        let s = if Self::flipped(row) { -1. } else { 1. };
        let o = conv(self.origin(row));
        [s, 0., 0., 0., 0., s, 0., 0., 0., 0., 1., 0., -s * o[0], -s * o[1], -o[2], 1.]
    }
}

/// Local translation and rotation of every row, in glTF axes.
pub fn pose(p: &Pose, scale: f32) -> Vec<([f32; 3], Quat)> {
    let mut out = vec![([0.; 3], [0., 0., 0., 1.]); ROWS];
    let a = (p[1] as f32 - 1024.) * std::f32::consts::TAU / 4096.;
    let dist = p[2] as u16 as f32 * scale;
    out[0].0 = conv([a.cos() * dist, -p[0] as f32 * scale, a.sin() * dist]);
    for row in 2..ROWS {
        let Some(j) = slot_joint(row) else { continue };
        out[row].1 = euler(p[j], p[j + 1].wrapping_neg(), p[j + 2].wrapping_neg());
        if row >= 19 {
            out[row].0 = conv([p[j - 3] as f32 * scale, -p[j - 2] as f32 * scale, -p[j - 1] as f32 * scale]);
        }
    }
    out
}
