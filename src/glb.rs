//! Minimal glTF 2.0 binary writer for this game's needs.
use crate::mesh::{Mat, Mesh, Vram};
use crate::motion::{Clip, Quat};
use anyhow::Result;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

/// PS1 units are about a millimetre, with y down.
pub fn conv(v: [f32; 3]) -> [f32; 3] {
    [v[0] / 1000., -v[1] / 1000., -v[2] / 1000.]
}

pub fn png(w: usize, h: usize, rgba: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, w as u32, h as u32);
    e.set_color(png::ColorType::Rgba);
    e.set_compression(png::Compression::High);
    e.write_header()?.write_image_data(rgba)?;
    Ok(out)
}

#[derive(Default)]
pub struct Glb {
    bin: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
    images: Vec<Value>,
    textures: Vec<Value>,
    materials: Vec<Value>,
    pub meshes: Vec<Value>,
    pub nodes: Vec<Value>,
    pub skins: Vec<Value>,
    pub animations: Vec<Value>,
    pub roots: Vec<usize>,
    mats: HashMap<(usize, Mat), (usize, [usize; 4])>,
    times: HashMap<usize, usize>,
    keys: Vec<u8>, // all animation data, in one buffer view to keep the JSON small
    key_view: Option<usize>,
}

const FPS: f32 = 30.;

impl Glb {
    fn view(&mut self, data: &[u8], target: Option<u32>) -> usize {
        while !self.bin.len().is_multiple_of(4) {
            self.bin.push(0);
        }
        let mut v = json!({"buffer": 0, "byteOffset": self.bin.len(), "byteLength": data.len()});
        if let Some(t) = target {
            v["target"] = t.into();
        }
        self.bin.extend_from_slice(data);
        self.views.push(v);
        self.views.len() - 1
    }

    fn acc(&mut self, data: &[u8], ty: &str, comp: u32, count: usize, extra: Value, target: Option<u32>) -> usize {
        let mut a = json!({"componentType": comp, "count": count, "type": ty});
        if target.is_some() || ty == "MAT4" {
            a["bufferView"] = self.view(data, target).into();
        } else {
            let view = *self.key_view.get_or_insert_with(|| {
                self.views.push(Value::Null); // filled in by finish()
                self.views.len() - 1
            });
            a["bufferView"] = view.into();
            a["byteOffset"] = self.keys.len().into();
            self.keys.extend_from_slice(data);
        }
        for (k, v) in extra.as_object().into_iter().flatten() {
            a[k] = v.clone();
        }
        self.accessors.push(a);
        self.accessors.len() - 1
    }

    fn floats(&mut self, d: &[f32], ty: &str, n: usize, bounds: bool, target: Option<u32>) -> usize {
        let mut extra = json!({});
        if bounds {
            let f = |init: f32, op: fn(f32, f32) -> f32| {
                (0..n).map(|k| d.iter().skip(k).step_by(n).fold(init, |a, &b| op(a, b))).collect::<Vec<_>>()
            };
            extra = json!({"min": f(f32::MAX, f32::min), "max": f(f32::MIN, f32::max)});
        }
        let bytes: Vec<u8> = d.iter().flat_map(|x| x.to_le_bytes()).collect();
        self.acc(&bytes, ty, 5126, d.len() / n, extra, target)
    }

    pub fn node(&mut self, v: Value) -> usize {
        self.nodes.push(v);
        self.nodes.len() - 1
    }

    /// One material per texture page + palette, cropped to the texels that `meshes` use.
    /// `set` keeps materials of different VRAM images apart.
    pub fn materials(&mut self, set: usize, vram: &Vram, meshes: &[&Mesh]) -> Result<()> {
        let mut boxes: BTreeMap<Mat, [usize; 4]> = BTreeMap::new();
        for (m, t) in meshes.iter().flat_map(|m| &m.tris) {
            let b = boxes.entry(*m).or_insert([255, 255, 0, 0]);
            for v in t {
                let (x, y) = (v.uv[0] as usize, v.uv[1] as usize);
                *b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
            }
        }
        for (m, b) in boxes {
            let (w, h) = (b[2] - b[0] + 1, b[3] - b[1] + 1);
            let px = vram.page(&m, b[0], b[1], w, h);
            let blend = m.semi && px.chunks(4).any(|p| p[3] == 128);
            let cut = px.chunks(4).any(|p| p[3] == 0);
            let view = self.view(&png(w, h, &px)?, None);
            self.images.push(json!({"bufferView": view, "mimeType": "image/png"}));
            self.textures.push(json!({"sampler": 0, "source": self.images.len() - 1}));
            let mut j = json!({
                "name": format!("p{:03x}_c{:04x}", m.tpage, m.clut),
                "pbrMetallicRoughness": {"baseColorTexture": {"index": self.textures.len() - 1}, "metallicFactor": 0, "roughnessFactor": 1},
                "alphaMode": if blend { "BLEND" } else if cut { "MASK" } else { "OPAQUE" },
                "doubleSided": m.double,
            });
            if m.unlit {
                j["extensions"] = json!({"KHR_materials_unlit": {}});
            }
            self.materials.push(j);
            self.mats.insert((set, m), (self.materials.len() - 1, [b[0], b[1], w, h]));
        }
        Ok(())
    }

    /// Adds a mesh; returns None when it has no visible polygons.
    pub fn mesh(&mut self, name: &str, set: usize, m: &Mesh, skinned: bool) -> Option<usize> {
        let mut by: BTreeMap<Mat, Vec<_>> = BTreeMap::new();
        for (k, t) in &m.tris {
            by.entry(*k).or_default().push(t);
        }
        let mut prims = Vec::new();
        for (k, tris) in by {
            let (mat, [x0, y0, w, h]) = self.mats[&(set, k)];
            let (mut pos, mut nrm, mut uv, mut jo, mut we, mut idx) = (vec![], vec![], vec![], vec![], vec![], vec![]);
            let mut seen: HashMap<Vec<u8>, u16> = HashMap::new();
            for v in tris.into_iter().flatten() {
                let p = conv(v.pos);
                let n = conv(v.nrm);
                let l = n.iter().map(|x| x * x).sum::<f32>().sqrt();
                let n = if l > 0. { n.map(|x| x / l) } else { [0., 1., 0.] };
                // half a texel in, so nearest sampling never leaves the crop
                let t = [(v.uv[0] as usize - x0) as f32 + 0.5, (v.uv[1] as usize - y0) as f32 + 0.5];
                let t = [t[0] / w as f32, t[1] / h as f32];
                let w0 = (v.weight * 255.).round() as u8;
                let j = [v.joints[0], if w0 == 255 { 0 } else { v.joints[1] }, 0, 0];
                let key: Vec<u8> =
                    p.iter().chain(&n).chain(&t).flat_map(|f| f.to_le_bytes()).chain(j).chain([w0]).collect();
                let next = seen.len() as u16;
                idx.push(*seen.entry(key).or_insert_with(|| {
                    pos.extend(p);
                    nrm.extend(n);
                    uv.extend(t);
                    jo.extend(j);
                    we.extend([w0, 255 - w0, 0, 0]);
                    next
                }));
            }
            let vb = Some(34962);
            let mut at = json!({
                "POSITION": self.floats(&pos, "VEC3", 3, true, vb),
                "NORMAL": self.floats(&nrm, "VEC3", 3, false, vb),
                "TEXCOORD_0": self.floats(&uv, "VEC2", 2, false, vb),
            });
            if skinned {
                at["JOINTS_0"] = self.acc(&jo, "VEC4", 5121, jo.len() / 4, json!({}), vb).into();
                at["WEIGHTS_0"] = self.acc(&we, "VEC4", 5121, we.len() / 4, json!({"normalized": true}), vb).into();
            }
            let ib: Vec<u8> = idx.iter().flat_map(|i: &u16| i.to_le_bytes()).collect();
            let i = self.acc(&ib, "SCALAR", 5123, idx.len(), json!({}), Some(34963));
            prims.push(json!({"attributes": at, "indices": i, "material": mat}));
        }
        if prims.is_empty() {
            return None;
        }
        self.meshes.push(json!({"name": name, "primitives": prims}));
        Some(self.meshes.len() - 1)
    }

    pub fn skin(&mut self, joints: &[usize], inverse_bind: &[[f32; 16]]) -> usize {
        let m = self.floats(inverse_bind.as_flattened(), "MAT4", 16, false, None);
        self.skins.push(json!({"joints": joints, "inverseBindMatrices": m}));
        self.skins.len() - 1
    }

    fn time(&mut self, n: usize) -> usize {
        if let Some(&t) = self.times.get(&n) {
            return t;
        }
        let t: Vec<f32> = (0..n).map(|i| i as f32 / FPS).collect();
        let a = self.floats(&t, "SCALAR", 1, true, None);
        self.times.insert(n, a);
        a
    }

    /// `rig[row]` is the node of each skeleton row.
    pub fn animate(&mut self, clip: &Clip, rig: &[usize], scale: f32) {
        let n = clip.frames.len();
        let (mut ch, mut sa) = (Vec::new(), Vec::new());
        let time = self.time(n);
        let one = self.time(1);
        let frames: Vec<Vec<([f32; 3], Quat)>> = clip.frames.iter().map(|p| crate::rig::pose(p, scale)).collect();
        for (row, &node) in rig.iter().enumerate() {
            if row != 0 && crate::rig::slot_joint(row).is_none() {
                continue;
            }
            if row == 0 || row >= 19 {
                let v: Vec<f32> = frames.iter().flat_map(|f| f[row].0).collect();
                let still = v.chunks(3).all(|c| c == &v[..3]);
                let a = self.floats(if still { &v[..3] } else { &v }, "VEC3", 3, false, None);
                sa.push(json!({"input": if still { one } else { time }, "output": a, "interpolation": "LINEAR"}));
                ch.push(json!({"sampler": sa.len() - 1, "target": {"node": node, "path": "translation"}}));
            }
            if row != 0 {
                let mut last = frames[0][row].1;
                let q: Vec<[i16; 4]> = frames
                    .iter()
                    .map(|f| {
                        let mut q = f[row].1;
                        if q.iter().zip(&last).map(|(a, b)| a * b).sum::<f32>() < 0. {
                            q = q.map(|x| -x);
                        }
                        last = q;
                        q.map(|x| (x * 32767.).round() as i16)
                    })
                    .collect();
                let still = q.iter().all(|c| *c == q[0]);
                let q = if still { &q[..1] } else { &q[..] };
                let b: Vec<u8> = q.iter().flatten().flat_map(|x| x.to_le_bytes()).collect();
                let a = self.acc(&b, "VEC4", 5122, q.len(), json!({"normalized": true}), None);
                sa.push(json!({"input": if still { one } else { time }, "output": a, "interpolation": "LINEAR"}));
                ch.push(json!({"sampler": sa.len() - 1, "target": {"node": node, "path": "rotation"}}));
            }
        }
        self.animations.push(json!({"name": clip.name, "channels": ch, "samplers": sa}));
    }

    pub fn finish(mut self) -> Vec<u8> {
        if let Some(v) = self.key_view {
            let keys = std::mem::take(&mut self.keys);
            self.view(&keys, None);
            self.views.swap_remove(v); // the last view, the keys, takes the place kept for it
        }
        while !self.bin.len().is_multiple_of(4) {
            self.bin.push(0);
        }
        let mut j = json!({
            "asset": {"version": "2.0", "generator": "ok_bushido_blade2_converter"},
            "scene": 0, "scenes": [{"nodes": self.roots}], "nodes": self.nodes,
            "buffers": [{"byteLength": self.bin.len()}], "bufferViews": self.views, "accessors": self.accessors,
        });
        // glTF forbids empty arrays
        for (k, v) in [
            ("meshes", self.meshes),
            ("materials", self.materials),
            ("textures", self.textures),
            ("images", self.images),
            ("skins", self.skins),
            ("animations", self.animations),
        ] {
            if !v.is_empty() {
                j[k] = v.into();
            }
        }
        if j.get("textures").is_some() {
            j["samplers"] = json!([{"magFilter": 9728, "minFilter": 9728, "wrapS": 33071, "wrapT": 33071}]);
        }
        if j["materials"].as_array().is_some_and(|m| m.iter().any(|m| m.get("extensions").is_some())) {
            j["extensionsUsed"] = json!(["KHR_materials_unlit"]);
        }
        let mut js = j.to_string().into_bytes();
        while !js.len().is_multiple_of(4) {
            js.push(b' ');
        }
        let mut out = Vec::with_capacity(js.len() + self.bin.len() + 28);
        out.extend(b"glTF");
        for v in [2, (28 + js.len() + self.bin.len()) as u32, js.len() as u32] {
            out.extend(v.to_le_bytes());
        }
        out.extend(b"JSON");
        out.extend(js);
        out.extend((self.bin.len() as u32).to_le_bytes());
        out.extend(b"BIN\0");
        out.extend(self.bin);
        out
    }
}
