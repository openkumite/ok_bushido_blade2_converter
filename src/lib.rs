//! Converts the PlayStation disc of Bushido Blade 2 (USA, SLUS-00663) into glTF, PNG, M4A and MP4, with a gallery that
//! opens from disk: [`convert`]. README.md describes the output, docs/FORMATS.md the disc's formats.

mod disc;
mod effects;
mod glb;
mod media;
mod mesh;
mod motion;
mod names;
mod pack;
mod rig;
mod stage;

use anyhow::{Context, Result, bail, ensure};
use disc::*;
use glb::Glb;
use ok_converter_common::io::{Ctx, DiscFile};
pub use pack::{Wanted, pack};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    io::Write,
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
};

/// Runs `f` over the items on `jobs` threads (1: on this one), keeping order.
fn par<T: Sync, R: Send>(jobs: usize, items: &[T], f: impl Fn(&T) -> Result<R> + Sync) -> Result<Vec<R>> {
    if jobs <= 1 {
        return items.iter().map(f).collect();
    }
    let (next, out) = (AtomicUsize::new(0), Mutex::new(Vec::new()));
    thread::scope(|s| {
        for _ in 0..jobs.min(items.len()) {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(x) = items.get(i) else { break };
                    let r = f(x);
                    out.lock().unwrap_or_else(PoisonError::into_inner).push((i, r));
                }
            });
        }
    });
    let mut v = out.into_inner().unwrap_or_else(PoisonError::into_inner);
    v.sort_by_key(|x| x.0);
    v.into_iter().map(|x| x.1).collect()
}

fn base64(d: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(d.len() * 4 / 3 + 4);
    for c in d.chunks(3) {
        let v = (c[0] as usize) << 16 | (*c.get(1).unwrap_or(&0) as usize) << 8 | *c.get(2).unwrap_or(&0) as usize;
        for k in 0..4 {
            s.push(if k <= c.len() { A[v >> (18 - 6 * k) & 63] as char } else { '=' });
        }
    }
    s
}

/// Writes the GLB, plus a gzipped script copy because pages opened from disk cannot fetch files.
fn save_glb(ctx: &Ctx, rel: &str, d: &[u8]) -> Result<()> {
    ctx.out.write(rel, d)?;
    let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    z.write_all(d)?;
    let js = format!("glbReady({},\"{}\")", json!(rel), base64(&z.finish()?));
    ctx.out.write(&format!("{rel}.js"), js.as_bytes())
}

fn save_png(ctx: &Ctx, rel: &str, (w, h, px): (usize, usize, Vec<u8>)) -> Result<()> {
    ctx.out.write(rel, &glb::png(w, h, &px)?)
}

/// `DIR/NAME.EXT` without the folder and the extension.
fn stem(path: &str) -> &str {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.split('.').next().unwrap_or(name)
}

fn skeleton(g: &mut Glb, r: &rig::Rig, stand: Option<&motion::Pose>, scale: f32) -> Vec<usize> {
    let st = stand.map(|p| rig::pose(p, scale));
    for row in 0..rig::ROWS {
        let mut n = json!({"name": rig::name(row), "translation": glb::conv(r.offset[row])});
        if let Some(st) = &st {
            n["rotation"] = json!(st[row].1);
            if row == 0 || row >= 19 {
                n["translation"] = json!(st[row].0);
            }
        }
        let kids: Vec<usize> = (1..rig::ROWS).filter(|&k| k != row && r.parent[k] == row).collect();
        if !kids.is_empty() {
            n["children"] = json!(kids);
        }
        g.node(n);
    }
    (0..rig::ROWS).collect()
}

/// The game's fighters look down -z; glTF models should face +z.
fn face_front(g: &mut Glb, name: &str, kids: &[usize]) {
    let n = g.node(json!({"name": name, "rotation": [0, 1, 0, 0], "children": kids}));
    g.roots = vec![n];
}

fn fighter(d: &[u8], exe: &Exe, scale: f32, weapon: Option<&[u8]>, clips: &[&motion::Clip]) -> Result<Vec<u8>> {
    let r = rig::Rig::new(exe, scale)?;
    let s = sections(d)?;
    let vram = mesh::Vram::load(s[s.len() - 1], 0)?;
    let parts = mesh::list(s[0])?;
    let mut body = mesh::skinned(parts[0], &|a, b, c| r.bind(a, b, c), &|a| r.offset[a], &|a| r.parent[a])?;
    // rigid parts: (mesh, bone slot) pairs
    let mut p = 0;
    while u16_at(s[1], p)? != 0xffff {
        let (m, row) = (u16_at(s[1], p)? as usize, u16_at(s[1], p + 2)? as usize + 1);
        p += 4;
        if row >= rig::ROWS {
            bail!("bad bone slot");
        }
        for (k, mut t) in mesh::rigid(parts.get(m).context("bad part index")?)?.tris {
            for v in &mut t {
                v.pos = r.bind(row, v.pos, true);
                v.nrm = r.bind(row, v.nrm, false);
                v.joints = [row as u8, 0];
            }
            body.tris.push((k, t));
        }
    }
    let mut g = Glb::default();
    let stand = clips.iter().find(|c| c.name.ends_with("_KAMAE")).or(clips.first()).map(|c| &c.frames[0]);
    let joints = skeleton(&mut g, &r, stand, scale);
    g.materials(0, &vram, &[&body])?;
    let m = g.mesh("body", 0, &body, true).context("empty body")?;
    let ibm: Vec<_> = joints.iter().map(|&k| r.inverse_bind(k)).collect();
    let skin = g.skin(&joints, &ibm);
    if let Some(weapon) = weapon {
        let ws = sections(weapon)?;
        let sword = mesh::rigid(mesh::list(ws[0])?[0])?;
        g.materials(1, &mesh::Vram::load(ws[2], 0)?, &[&sword])?;
        if let Some(m) = g.mesh("katana", 1, &sword, false) {
            let n = g.node(json!({"name": "katana", "mesh": m}));
            g.nodes[19]["children"] = json!([n]);
        }
    }
    let n = g.node(json!({"name": "body", "mesh": m, "skin": skin}));
    face_front(&mut g, "fighter", &[0, n]);
    for c in clips {
        g.animate(c, &joints, scale);
    }
    Ok(g.finish())
}

fn motion_pack(exe: &Exe, clips: &[motion::Clip]) -> Result<Vec<u8>> {
    let mut g = Glb::default();
    let r = rig::Rig::new(exe, 1.)?;
    let joints = skeleton(&mut g, &r, clips.first().map(|c| &c.frames[0]), 1.);
    face_front(&mut g, "fighter", &[0]);
    for c in clips {
        g.animate(c, &joints, 1.);
    }
    Ok(g.finish())
}

/// 384-word-wide sheet of menu graphics followed by its 640-colour palette rows.
fn sheet(d: &[u8]) -> Result<(&[u8], &[u8])> {
    let o = u32_at(d, 8)?;
    Ok((d.get(o..o + 768 * 510).context("short sheet")?, d.get(o + 0x5fb80..).context("sheet without palettes")?))
}

fn portrait(sel: &[u8], i: usize) -> Result<(usize, usize, Vec<u8>)> {
    let (px, pal) = sheet(sel)?;
    let mut out = Vec::with_capacity(128 * 64 * 4);
    for y in 0..64 {
        for x in 0..128 {
            let c = u16_at(pal, i * 1280 + px[(i % 4 * 64 + y) * 768 + i / 4 * 128 + x] as usize * 2)?;
            let mut p = mesh::rgba(c, false);
            p[3] = 255;
            out.extend(p);
        }
    }
    Ok((128, 64, out))
}

/// Arena picture: two 16-colour halves; the right one is drawn half transparent over the left.
fn stage_picture(d: &[u8]) -> Result<(usize, usize, Vec<u8>)> {
    let t = d.get(u32_at(d, 4)?..).context("short file")?;
    let ((w, h, a), (.., b)) = (mesh::tim(t, 0)?, mesh::tim(t, 1)?);
    let half = w / 2;
    let mut out = Vec::new();
    for i in 0..half * h {
        let (l, r) = (i / half * w + i % half, i / half * w + i % half + half);
        for k in 0..3 {
            out.push(if b[r * 4 + 3] == 0 {
                a[l * 4 + k]
            } else {
                ((a[l * 4 + k] as u16 + b[r * 4 + k] as u16) / 2) as u8
            });
        }
        out.push(255);
    }
    Ok((half, h, out))
}

struct Fighter<'a> {
    id: String,
    data: &'a [u8],
    name: String,
    clan: &'a str,
    outfit: &'a str,
    portrait: Option<usize>,
    /// its number in the executable's tables
    number: usize,
}

/// The weapon archives, with their sounds.
fn weapon_files(nd: &BTreeMap<String, Vec<u8>>) -> impl Iterator<Item = (&String, &Vec<u8>)> {
    nd.iter().filter(|(k, _)| k.contains("/WEP") && !k.ends_with("NULL"))
}

struct Sound {
    group: &'static str,
    id: String,
    from: String,
    pcm: media::Pcm,
}

/// Converts the disc's data track into `ctx.out`, with the gallery (`index.html`). The sounds and the movie need `ffmpeg`
/// on the PATH; the music, the speech and the movie also an image that keeps whole sectors.
pub fn convert(ctx: &Ctx, data: &dyn DiscFile) -> Result<()> {
    ensure!(media::has_ffmpeg(), "ffmpeg is needed for the sounds and the movie, but it was not found");
    let d = Files::open(data)?;
    let exe = Exe::load(&d)?;
    let nd = ndata(&d, &exe)?;
    let problems = Mutex::new(Vec::<String>::new());
    let note = |m: String| {
        ctx.log(&format!("  ! {m}"));
        problems.lock().unwrap_or_else(PoisonError::into_inner).push(m);
    };
    let streams = data.whole_sectors();
    if !streams {
        note("no music, speech or movie: this image keeps only 2048 bytes of each sector".into());
    }
    let mut gallery = json!({});

    // ---- motions
    let mut packs = BTreeMap::new();
    for f in d.files.keys().filter(|f| f.ends_with(".BBM")) {
        let id = f.trim_start_matches("MOTION/").trim_end_matches(".BBM").to_string();
        let (clips, bad) = motion::clips(&d.read(f)?, &exe, &format!("{id}_"))?;
        bad.into_iter().for_each(|b| note(format!("motion {b}")));
        packs.insert(id, clips);
    }
    let ids: Vec<&String> = packs.keys().collect();
    gallery["motions"] = par(ctx.jobs, &ids, |id| {
        let rel = format!("assets/motions/{id}.glb");
        save_glb(ctx, &rel, &motion_pack(&exe, &packs[*id])?)?;
        Ok(json!({"id": id, "file": rel, "clips": packs[*id].len(), "frames": packs[*id].iter().map(|c| c.frames.len()).sum::<usize>()}))
    })?.into();
    ctx.log(&format!("motions: {} files, {} clips", packs.len(), packs.values().map(|c| c.len()).sum::<usize>()));

    let pack = |id: &str| packs.get(id).with_context(|| format!("no motion file {id}"));

    // ---- fighters
    let sel = d.read("TIM2D/SEL.BIN")?;
    for i in 0..20 {
        save_png(ctx, &format!("assets/images/portraits/portrait_{i:02}.png"), portrait(&sel, i)?)?;
    }
    let mut jobs: Vec<Fighter> = Vec::new();
    for (number, (id, name, clan, outfit, portrait)) in names::FIGHTERS.into_iter().enumerate() {
        let data = entry(&nd, &format!("DATA0/{id}"))?;
        jobs.push(Fighter { id: id.into(), data, name: name.into(), clan, outfit, portrait, number });
    }
    // Slash Mode archives hold five complete fighters each, some repeated
    let mut seen = HashSet::new();
    for k in 0..2 {
        for s in sections(entry(&nd, &format!("DATA0/CHANBARA{k}"))?)? {
            let head = s.get(..0x3000).context("short Slash Mode fighter")?;
            if !jobs.iter().any(|j| j.data.starts_with(head)) && seen.insert(head.to_vec()) {
                let n = seen.len();
                jobs.push(Fighter {
                    id: format!("SLASH{n}"),
                    data: s,
                    name: format!("Slash Mode enemy {n}"),
                    clan: "Other",
                    outfit: "",
                    portrait: None,
                    number: 36,
                });
            }
        }
    }
    let win = d.read("MOTION/WIN.DAT")?;
    gallery["fighters"] = par(ctx.jobs, &jobs, |f| {
        let ch = *exe.at(0x8008_d538).get(f.number).context("no motion number")? as usize;
        let sets: Vec<String> = (0..6).map(|w| {
            let v = u16_at(exe.at(0x8008_db1c), ch * 16 + w * 2).unwrap_or(0);
            let (a, b, c) = (v & 15, v >> 4 & 15, v >> 8 & 15);
            let id = format!("{}{a}{b}{c}", ["U", "S", "T", "K", "N", "Y"][w]);
            if packs.contains_key(&id) { id } else { format!("{}123", &id[..1]) }
        }).collect();
        let mut clips: Vec<&motion::Clip> = pack(&sets[0])?.iter().chain(pack("COMMON")?).collect();
        let w = motion::win(&win, ch)?;
        clips.push(&w);
        let scale = i16_at(exe.at(0x8009_4c68), f.number * 2)? as f32 / 4096.;
        let glb = fighter(f.data, &exe, scale, Some(entry(&nd, "DATA8/WEP0000")?), &clips).with_context(|| f.id.clone())?;
        let rel = format!("assets/fighters/{}.glb", f.id);
        save_glb(ctx, &rel, &glb)?;
        Ok(json!({"id": f.id, "name": f.name, "clan": f.clan, "outfit": f.outfit, "file": rel, "sets": sets, "clips": clips.len(),
            "face": f.portrait.map(|f| format!("assets/images/portraits/portrait_{f:02}.png"))}))
    })?.into();
    ctx.log(&format!("fighters: {}", jobs.len()));

    // ---- arenas
    let arenas: Vec<usize> = (0..38).collect();
    gallery["arenas"] = par(ctx.jobs, &arenas, |&i| {
        let (b, notes) =
            stage::convert(entry(&nd, &format!("DATA2/S{i:02}"))?, i).with_context(|| format!("S{i:02}"))?;
        notes.into_iter().for_each(|n| note(format!("arena S{i:02} ({}): {n}", names::ARENAS[i])));
        let rel = format!("assets/arenas/S{i:02}.glb");
        save_glb(ctx, &rel, &b)?;
        let mut pic = None;
        for dir in ["U_PIC", "TIM2D"] {
            if let Ok(d) = d.read(&format!("{dir}/STG{i:02}.BIN")) {
                let p = format!("assets/images/arenas/S{i:02}.png");
                save_png(ctx, &p, stage_picture(&d)?)?;
                save_png(ctx, &format!("assets/images/arenas/S{i:02}_title.png"), mesh::tim(&d[8..], 0)?)?;
                pic = Some(p);
            }
        }
        Ok(json!({"id": format!("S{i:02}"), "name": names::ARENAS[i], "file": rel, "pic": pic}))
    })?
    .into();
    ctx.log("arenas: 38");

    // ---- weapons: every distinct model in the weapon files
    let mut weapons: Vec<Value> = Vec::new();
    let mut seen = HashSet::new();
    for (set, d) in weapon_files(&nd) {
        for (m, b) in stage::separate(d)? {
            if !seen.insert(b.clone()) {
                continue;
            }
            let practice = set.starts_with("DATA9");
            let kind = names::WEAPONS
                .iter()
                .find(|w| !practice && w.1 == m && weapons.iter().all(|x| x["type"] != json!(w.0)))
                .map(|w| w.0);
            let id = format!("W{:03}", weapons.len());
            let rel = format!("assets/weapons/{id}.glb");
            save_glb(ctx, &rel, &b)?;
            let name = names::WEAPON_MODELS.get(weapons.len()).copied().unwrap_or("Weapon");
            weapons.push(json!({"id": id, "name": name, "type": kind, "practice": practice, "source": format!("{set} mesh {m}"), "file": rel}));
        }
    }
    ctx.log(&format!("weapons: {}", weapons.len()));
    gallery["weapons"] = weapons.into();

    // ---- audio
    let mut clips = Vec::new();
    for f in d.files.keys().filter(|f| streams && f.ends_with(".XA")) {
        let base = stem(f);
        let group = if base.starts_with("BB2_") {
            "ost"
        } else if base.starts_with("END_") {
            "endings"
        } else {
            "cutscenes"
        };
        for ((_, ch), pcm) in media::xa(&d.sectors(f)?).with_context(|| f.clone())? {
            clips.push(Sound { group, id: format!("{base}_{ch:02}"), from: base.into(), pcm });
        }
    }
    let mut seen = HashSet::new();
    let mut sounds = |label: &str, group: &'static str, data: &[u8]| -> Result<()> {
        for s in media::banks(data).with_context(|| label.to_string())? {
            if seen.insert(s.raw.to_vec()) {
                let id = format!("{label}_{}_{:02}", s.bank, s.number);
                clips.push(Sound { group, id, from: label.into(), pcm: s.pcm });
            }
        }
        Ok(())
    };
    for f in jobs.iter().filter(|f| !f.id.starts_with("SLASH")) {
        sounds(&f.id, "voices", f.data)?;
    }
    for f in d.files.keys().filter(|f| f.starts_with("LOADSE") && !f.ends_with(".XA")) {
        sounds(stem(f), "sfx", &d.read(f)?)?;
    }
    for (k, v) in weapon_files(&nd) {
        sounds(&k.replace('/', "_"), "sfx", v)?;
    }
    gallery["audio"] = par(ctx.jobs, &clips, |c| {
        let rel = format!("assets/{}/{}.m4a", c.group, c.id);
        ctx.out.write(&rel, &media::m4a(&c.pcm).with_context(|| c.id.clone())?)?;
        let secs = c.pcm.samples.len() as f64 / c.pcm.channels as f64 / c.pcm.rate as f64;
        Ok(json!({"group": c.group, "id": c.id, "from": c.from, "file": rel, "secs": (secs * 100.).round() / 100.}))
    })?
    .into();
    ctx.log(&format!("audio: {}", clips.len()));

    // ---- video
    gallery["videos"] = json!([]);
    if streams {
        let rel = "assets/video/OPENING.mp4";
        ctx.out.write(rel, &media::mp4(&d.sectors("STR/OPENING.STR")?)?)?;
        gallery["videos"] = json!([{"name": "Opening movie", "file": rel}]);
        ctx.log("video: 1");
    }

    // ---- images
    let mut images: Vec<Value> = Vec::new();
    let mut add = |rel: String, name: &str, (w, h, px): (usize, usize, Vec<u8>)| -> Result<()> {
        save_png(ctx, &rel, (w, h, px))?;
        images.push(json!({"name": name, "file": rel, "w": w, "h": h}));
        Ok(())
    };
    for f in d.files.keys().filter(|f| f.ends_with(".TIM")) {
        let base = stem(f);
        add(format!("assets/images/screens/{base}.png"), base, mesh::tim(&d.read(f)?, 0)?)?;
    }
    // five vertical strips of one 640-pixel background
    let nar = d.read("TIM2D/NAR.BIN")?;
    let mut px = vec![0; 640 * 184 * 4];
    for k in 0..5 {
        let (w, h, t) = mesh::tim(&nar[0x820 + k * 0x5e20..], 0)?;
        for y in 0..h {
            px[(y * 640 + k * w) * 4..][..w * 4].copy_from_slice(&t[y * w * 4..][..w * 4]);
        }
    }
    add("assets/images/screens/NAR.png".into(), "NAR (story background)", (640, 184, px))?;
    for n in ["SEL", "D_SEL", "MOD", "STAFF"] {
        let b = d.read(&format!("TIM2D/{n}.BIN"))?;
        // the palette choice lives in menu code, so these stay as palette indexes
        let at = if n == "MOD" { 0x1850 } else { u32_at(&b, 8)? };
        let px: Vec<u8> = b[at..at + 768 * 510]
            .iter()
            .flat_map(|v| [v & 15, v >> 4])
            .flat_map(|v| [v * 17, v * 17, v * 17, 255])
            .collect();
        add(format!("assets/images/sheets/{n}.png"), &format!("{n} (raw sheet, no colours)"), (1536, 510, px))?;
    }
    gallery["images"] = images.into();

    // (sorted: the threads report in any order)
    let mut problems = problems.into_inner().unwrap_or_else(PoisonError::into_inner);
    problems.sort();
    gallery["problems"] = json!(problems);
    ctx.out.write("assets/gallery.js", format!("window.GALLERY={gallery}").as_bytes())?;
    ctx.out.write("assets/viewer.js", include_bytes!("../viewer/viewer.bundle.js"))?;
    ctx.out.write("assets/THREE-LICENSE", include_bytes!("../viewer/THREE-LICENSE"))?;
    ctx.out.write("index.html", include_bytes!("../viewer/index.html"))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn base64_pads() {
        assert_eq!([base64(b"M"), base64(b"Ma"), base64(b"Man")], ["TQ==", "TWE=", "TWFu"]);
    }

    /// Checks the whole parsing chain on the real game: BUSHIDO_BLADE2_DISC=/path/to/game.cue sh check.sh
    #[test]
    fn real_disc() {
        let Ok(p) = std::env::var("BUSHIDO_BLADE2_DISC") else { return };
        let disc = ok_converter_common::disc::Disc::open_path(std::path::Path::new(&p)).unwrap();
        let d = Files::open(disc.data().unwrap()).unwrap();
        let exe = Exe::load(&d).unwrap();
        let nd = ndata(&d, &exe).unwrap();
        let (mut clips, mut jumps, mut steps) = (0, 0, 0);
        for f in d.files.keys().filter(|f| f.ends_with(".BBM")) {
            let (c, bad) = motion::clips(&d.read(f).unwrap(), &exe, "").unwrap();
            assert!(bad.is_empty(), "{f}: {bad:?}");
            // a wrong bit in the stream makes joints jump everywhere; real somersaults are rare
            for c in &c {
                for w in c.frames.windows(2) {
                    let (a, b) = (rig::pose(&w[0], 1.), rig::pose(&w[1], 1.));
                    let dot = |r: usize| a[r].1.iter().zip(&b[r].1).map(|(x, y)| x * y).sum::<f32>().abs();
                    steps += 1;
                    jumps += (dot(2) < 0.8) as usize;
                }
            }
            clips += c.len();
        }
        assert_eq!(clips, 2772);
        assert!(jumps * 200 < steps, "{jumps} jumps in {steps} steps");
        for (id, ..) in names::FIGHTERS {
            fighter(entry(&nd, &format!("DATA0/{id}")).unwrap(), &exe, 1., None, &[]).unwrap();
        }
        for i in 0..38 {
            stage::convert(entry(&nd, &format!("DATA2/S{i:02}")).unwrap(), i).unwrap();
        }
    }
}
