//! Arenas: a 32x32 grid of 2 m cells plus freely placed objects, all instancing one mesh list.
use crate::disc::*;
use crate::glb::{Glb, conv};
use crate::mesh::{self, Mesh, Vram};
use crate::motion::euler;
use anyhow::{Context, Result};
use serde_json::json;

struct Layout {
    name: String,
    mesh: usize,
    place: usize,
    extra: Option<usize>, // breakable objects live in a second mesh list
}

fn layouts(id: usize, n: usize) -> Vec<Layout> {
    let l = |name: &str, mesh, place| Layout { name: name.into(), mesh, place, extra: None };
    match (id, n) {
        (34, _) => (0..(n - 1) / 5).map(|i| l(&format!("part_{}", i + 1), i * 5, i * 5 + 4)).collect(),
        (3, _) => vec![l("arena", 0, 4), l("second_part", 5, 6)],
        (13, _) => vec![l("arena", 0, 5), l("second_part", 6, 7)],
        (_, 8) => vec![Layout { extra: Some(4), ..l("arena", 0, 6) }],
        _ => vec![l("arena", 0, 4)],
    }
}

fn parse(sec: &[u8], notes: &mut Vec<String>) -> Result<Vec<Mesh>> {
    Ok(mesh::list(sec)?
        .iter()
        .enumerate()
        .map(|(i, m)| {
            mesh::rigid(m).unwrap_or_else(|e| {
                notes.push(format!("mesh {i}: {e:#}"));
                Mesh::default()
            })
        })
        .collect())
}

pub fn convert(d: &[u8], id: usize) -> Result<(Vec<u8>, Vec<String>)> {
    let s = sections(d)?;
    let vram = Vram::load(s[s.len() - 1], 0)?;
    let mut g = Glb::default();
    let mut notes = Vec::new();
    for (set, l) in layouts(id, s.len()).into_iter().enumerate() {
        let list = parse(s[l.mesh], &mut notes)?;
        g.materials(set, &vram, &list.iter().collect::<Vec<_>>())?;
        let ids: Vec<Option<usize>> =
            list.iter().enumerate().map(|(i, m)| g.mesh(&format!("m{i:03}"), set, m, false)).collect();
        let p = s[l.place];
        let (mut o, mut kids) = (0, Vec::new());
        while u16_at(p, o)? != 0xffff {
            let (cell, m) = (u16_at(p, o)? as usize, (u16_at(p, o + 2)? & 0x7fff) as usize);
            o += 4;
            if let Some(m) = *ids.get(m).context("bad mesh in the grid")? {
                let pos = conv([(cell % 32) as f32 * 2000. - 32000., 0., (cell / 32) as f32 * 2000. - 32000.]);
                kids.push(g.node(json!({"mesh": m, "translation": pos})));
            }
        }
        o += 2;
        while u16_at(p, o)? != 0xffff {
            let m = u16_at(p, o)? as usize;
            let pos = conv([0, 1, 2].map(|k| u32_at(p, o + 2 + k * 4).unwrap_or(0) as i32 as f32));
            let r = euler(i16_at(p, o + 14)?, i16_at(p, o + 16)?, i16_at(p, o + 18)?);
            o += 20;
            if let Some(m) = *ids.get(m & 0x7fff).context("bad mesh in the object list")? {
                kids.push(g.node(json!({"mesh": m, "translation": pos, "rotation": r})));
            }
        }
        if let Some(x) = l.extra {
            notes.push(format!(
                "{} breakable meshes in section {x} have no fixed placement",
                mesh::list(s[x]).map_or(0, |v| v.len())
            ));
        }
        // rooms of the multi-part stage share one origin, so spread them out
        let shift = if id == 34 { set as f32 * 40. } else { 0. };
        let n = g.node(json!({"name": l.name, "children": kids, "translation": [shift, 0, 0]}));
        g.roots.push(n);
    }
    Ok((g.finish(), notes))
}

/// Texture list of weapon meshes 27 and up (scabbards reuse their sword's); lower ones use their own number.
const SHARED: [usize; 24] = [24, 0, 1, 0, 1, 2, 3, 2, 3, 11, 11, 13, 13, 22, 22, 14, 14, 17, 17, 27, 28, 29, 30, 31];

/// Of `DATA8/WEP0000`, with the shadows of each.
pub const WEAPON_MESHES: usize = 102;

/// Every visible mesh of a weapon file as its own model: (mesh index, GLB).
pub fn separate(d: &[u8]) -> Result<Vec<(usize, Vec<u8>)>> {
    let s = sections(d)?;
    let mut out = Vec::new();
    for (i, m) in mesh::list(s[0])?.into_iter().enumerate() {
        let m = mesh::rigid(m)?;
        if m.tris.is_empty() {
            continue; // odd meshes are untextured shadow volumes
        }
        let vram =
            Vram::load(s[2], if i / 2 < 27 { i / 2 } else { *SHARED.get(i / 2 - 27).context("unknown weapon mesh")? })?;
        let mut g = Glb::default();
        g.materials(0, &vram, &[&m])?;
        // Not "weapon": three.js would name the parts weapon_1 and weapon_2, like the hand joints.
        if let Some(id) = g.mesh("held", 0, &m, false) {
            let n = g.node(json!({"name": "held", "mesh": id}));
            g.roots.push(n);
            out.push((i, g.finish()));
        }
    }
    Ok(out)
}
