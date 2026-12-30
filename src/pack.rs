//! What a game needs from the disc, without ffmpeg, the gallery and the parts nobody asked for: README.md.
use crate::*;
use ok_converter_common::psx::flac;

/// What to keep.
pub struct Wanted<'a> {
    /// A clip of a motion set, by its whole name, such as "U123_028_KAMAE" or "COMMON_117_WIN".
    pub clip: &'a (dyn Fn(&str) -> bool + Sync),
    /// A file, by its path.
    pub file: &'a (dyn Fn(&str) -> bool + Sync),
}

/// Writes the wanted files into `ctx.out`. The names are the gallery's, but nothing is shared between two files: a fighter
/// has neither clips nor a weapon, and a motion set only the wanted clips, for the skeleton of a fighter of scale 1.
///
/// - `fighters/M000.glb`, `motions/U123.glb`, `arenas/S00.glb`, `weapons/katana.glb` (the first model of each type),
///   `weapons/mesh_20.glb` (any other, by its number in `DATA8/WEP0000`)
/// - `motions/WIN.glb`: every fighter's own winning pose, as `WIN_002_M002`, with the fighter's place in [`names`]
/// - `ost/BB2_M1_00.flac`, `sfx/SYSTEM_0_01.wav`, `voices/M000_0_01.wav`
/// - `images/portraits/portrait_00.png`, `images/arenas/S00_title.png`, `images/screens/TITLE.png`,
///   `images/effects.png` ([`effects`])
///
/// Unlike [`convert`], anything that cannot be converted is an error. An image without whole sectors has no music.
pub fn pack(ctx: &Ctx, data: &dyn DiscFile, want: &Wanted) -> Result<()> {
    let d = &Files::open(data)?;
    let exe = &Exe::load(d)?;
    let nd = &ndata(d, exe)?;
    let sel = &d.read("TIM2D/SEL.BIN")?;
    type Job<'a> = (String, Box<dyn Fn(&str) -> Result<Vec<u8>> + Send + Sync + 'a>);
    let mut jobs: Vec<Job> = Vec::new();

    for (number, (id, ..)) in names::FIGHTERS.into_iter().enumerate() {
        let make = move |_: &str| {
            let scale = i16_at(exe.at(0x8009_4c68), number * 2)? as f32 / 4096.;
            fighter(entry(nd, &format!("DATA0/{id}"))?, exe, scale, None, &[])
        };
        jobs.push((format!("fighters/{id}.glb"), Box::new(make)));
    }
    for f in d.files.keys().filter(|f| f.ends_with(".BBM")) {
        let make = move |_: &str| {
            let (mut clips, bad) = motion::clips(&d.read(f)?, exe, &format!("{}_", stem(f)))?;
            ensure!(bad.is_empty(), "{}", bad.join("; "));
            clips.retain(|c| (want.clip)(&c.name));
            motion_pack(exe, &clips)
        };
        jobs.push((format!("motions/{}.glb", stem(f)), Box::new(make)));
    }
    let make = |_: &str| {
        let win = d.read("MOTION/WIN.DAT")?;
        let clip = |(number, (id, ..)): (usize, (&str, &str, &str, &str, Option<usize>))| {
            let ch = *exe.at(0x8008_d538).get(number).context("no motion number")? as usize;
            Ok(motion::Clip { name: format!("WIN_{number:03}_{id}"), ..motion::win(&win, ch)? })
        };
        let mut clips = names::FIGHTERS.into_iter().enumerate().map(clip).collect::<Result<Vec<_>>>()?;
        clips.retain(|c| (want.clip)(&c.name));
        motion_pack(exe, &clips)
    };
    jobs.push(("motions/WIN.glb".into(), Box::new(make)));
    for i in 0..names::ARENAS.len() {
        let make = move |_: &str| Ok(stage::convert(entry(nd, &format!("DATA2/S{i:02}"))?, i)?.0);
        jobs.push((format!("arenas/S{i:02}.glb"), Box::new(make)));
        let make = move |_: &str| {
            let b = d.read(&format!("U_PIC/STG{i:02}.BIN")).or_else(|_| d.read(&format!("TIM2D/STG{i:02}.BIN")))?;
            let (w, h, px) = mesh::tim(b.get(8..).context("short file")?, 0)?;
            glb::png(w, h, &px)
        };
        jobs.push((format!("images/arenas/S{i:02}_title.png"), Box::new(make)));
    }
    for (name, m) in names::WEAPONS {
        let make = move |_: &str| {
            let all = stage::separate(entry(nd, "DATA8/WEP0000")?)?;
            Ok(all.into_iter().find(|w| w.0 == m).context("no such weapon")?.1)
        };
        jobs.push((format!("weapons/{}.glb", name.to_lowercase().replace(' ', "_")), Box::new(make)));
    }
    for m in 0..stage::WEAPON_MESHES {
        let make = move |_: &str| {
            let all = stage::separate(entry(nd, "DATA8/WEP0000")?)?;
            Ok(all.into_iter().find(|w| w.0 == m).context("no such weapon")?.1)
        };
        jobs.push((format!("weapons/mesh_{m:02}.glb"), Box::new(make)));
    }
    for i in 0..20 {
        let make = move |_: &str| portrait(sel, i).and_then(|(w, h, px)| glb::png(w, h, &px));
        jobs.push((format!("images/portraits/portrait_{i:02}.png"), Box::new(make)));
    }
    for f in d.files.keys().filter(|f| f.ends_with(".TIM")) {
        let make = move |_: &str| mesh::tim(&d.read(f)?, 0).and_then(|(w, h, px)| glb::png(w, h, &px));
        jobs.push((format!("images/screens/{}.png", stem(f)), Box::new(make)));
    }
    let make = |_: &str| glb::png(effects::SIZE[0], effects::SIZE[1], &effects::sheet(&d.read("TIM2D/GAME.BNK")?)?);
    jobs.push(("images/effects.png".into(), Box::new(make)));
    jobs.retain(|(path, _)| (want.file)(path));
    ctx.log(&format!("Converting {} files, the sounds and the music", jobs.len()));
    par(ctx.jobs, &jobs, |(path, make)| ctx.out.write(path, &make(path).with_context(|| path.clone())?))?;

    // Banks and streams hold several files each.
    let sounds = |group: &str, label: &str, data: &[u8]| -> Result<()> {
        for s in media::banks(data).with_context(|| label.to_owned())? {
            let path = format!("{group}/{label}_{}_{:02}.wav", s.bank, s.number);
            if (want.file)(&path) {
                ctx.out.write(&path, &wav(&s.pcm))?;
            }
        }
        Ok(())
    };
    for (id, ..) in names::FIGHTERS {
        sounds("voices", id, entry(nd, &format!("DATA0/{id}"))?)?;
    }
    for f in d.files.keys().filter(|f| f.starts_with("LOADSE") && !f.ends_with(".XA")) {
        sounds("sfx", stem(f), &d.read(f)?)?;
    }
    for (k, v) in weapon_files(nd) {
        sounds("sfx", &k.replace('/', "_"), v)?;
    }
    let music: Vec<_> = d.files.keys().filter(|f| data.whole_sectors() && f.ends_with(".XA")).collect();
    par(ctx.jobs, &music, |f| {
        let path = |ch: u8| format!("ost/{}_{ch:02}.flac", stem(f));
        if (0..32).any(|ch| (want.file)(&path(ch))) {
            for ((_, ch), pcm) in media::xa(&d.sectors(f)?).with_context(|| f.to_string())? {
                if (want.file)(&path(ch)) {
                    ctx.out.write(&path(ch), &flac(&pcm)?)?;
                }
            }
        }
        Ok(())
    })?;
    Ok(())
}

fn wav(p: &media::Pcm) -> Vec<u8> {
    let (bytes, channels) = (p.samples.len() as u32 * 2, p.channels as u32);
    let mut out = b"RIFF".to_vec();
    out.extend((bytes + 36).to_le_bytes());
    out.extend(b"WAVEfmt \x10\0\0\0\x01\0");
    out.extend((channels as u16).to_le_bytes());
    out.extend(p.rate.to_le_bytes());
    out.extend((p.rate * channels * 2).to_le_bytes());
    out.extend((channels as u16 * 2).to_le_bytes());
    out.extend(b"\x10\0data");
    out.extend(bytes.to_le_bytes());
    out.extend(p.samples.iter().flat_map(|x| x.to_le_bytes()));
    out
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use ok_converter_common::io::{StdFs, Vfs};

    /// On the real game: BUSHIDO_BLADE2_DISC=/path/to/game.cue sh check.sh
    #[test]
    fn keeps_only_what_is_wanted() {
        let Ok(p) = std::env::var("BUSHIDO_BLADE2_DISC") else { return };
        let disc = ok_converter_common::disc::Disc::open_path(std::path::Path::new(&p)).unwrap();
        let data = disc.data().unwrap();
        let mut files = vec![
            "arenas/S00.glb",
            "fighters/M000.glb",
            "images/arenas/S00_title.png",
            "images/effects.png",
            "images/portraits/portrait_00.png",
            "images/screens/TITLE.png",
            "motions/U123.glb",
            "motions/WIN.glb",
            "sfx/SYSTEM_0_01.wav",
            "voices/M000_0_01.wav",
            "weapons/long_sword.glb",
            "weapons/mesh_20.glb",
        ];
        if data.whole_sectors() {
            files.push("ost/BB2_M3_00.flac");
        }
        let dir = std::env::temp_dir().join(format!("ok_bushido_blade2_pack_{}", std::process::id()));
        let out = StdFs(dir.clone());
        let ctx = Ctx { out: &out, log: &|_| {}, jobs: 1 };
        let clip = |c: &str| c == "U123_028_KAMAE" || c == "WIN_002_M002";
        pack(&ctx, data, &Wanted { clip: &clip, file: &|f| files.contains(&f) }).unwrap();
        for f in &files {
            assert!(out.exists(f), "{f}");
        }
        assert!(!out.exists("fighters/M001.glb"));
        let motions = out.read("motions/U123.glb").unwrap();
        let has = |name: &[u8]| motions.windows(name.len()).any(|w| w == name);
        assert!(has(b"U123_028_KAMAE") && !has(b"U123_029_KAMAE"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
