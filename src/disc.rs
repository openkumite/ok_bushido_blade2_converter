//! The disc's files, the executable's tables and the game's NDATA archive.
use anyhow::{Context, Result, bail, ensure};
use ok_converter_common::{disc::Iso, io::DiscFile};
use std::{
    collections::BTreeMap,
    sync::{Mutex, PoisonError},
};

/// The data track's files, by path (`MOTION/U123.BBM`): first sector and size.
pub struct Files {
    iso: Mutex<Iso>,
    pub files: BTreeMap<String, (u32, u32)>,
}

impl Files {
    pub fn open(disc: &dyn DiscFile) -> Result<Files> {
        let iso = Iso::open(disc)?;
        let files = iso.files.iter().map(|(name, lba, size)| (name.clone(), (*lba, *size))).collect();
        Ok(Files { iso: Mutex::new(iso), files })
    }

    fn find(&self, path: &str) -> Result<(u32, u32)> {
        let f = self.files.get(path).copied();
        f.with_context(|| format!("{path} is not on this disc: only Bushido Blade 2, USA (SLUS-00663), is supported"))
    }

    pub fn read(&self, path: &str) -> Result<Vec<u8>> {
        let (lba, size) = self.find(path)?;
        let d = self.iso.lock().unwrap_or_else(PoisonError::into_inner).read_file(lba, size)?;
        ensure!(d.len() == size as usize, "{path} runs past the end of the image");
        Ok(d)
    }

    /// The file's whole 2352-byte sectors, for XA audio and STR video.
    pub fn sectors(&self, path: &str) -> Result<Vec<u8>> {
        let (lba, size) = self.find(path)?;
        let n = size.div_ceil(2048) as u64;
        let d = self.iso.lock().unwrap_or_else(PoisonError::into_inner).raw(lba as u64, n)?;
        ensure!(d.len() as u64 == n * 2352, "{path} runs past the end of the image");
        Ok(d)
    }
}

pub fn u16_at(d: &[u8], o: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(d.get(o..o + 2).with_context(|| format!("read past end at {o:#x}"))?.try_into()?))
}
pub fn i16_at(d: &[u8], o: usize) -> Result<i16> {
    Ok(u16_at(d, o)? as i16)
}
pub fn u32_at(d: &[u8], o: usize) -> Result<usize> {
    Ok(u32::from_le_bytes(d.get(o..o + 4).with_context(|| format!("read past end at {o:#x}"))?.try_into()?) as usize)
}

/// Executable image; addresses are PS1 RAM addresses.
pub struct Exe(Vec<u8>);
impl Exe {
    pub fn load(d: &Files) -> Result<Exe> {
        Ok(Exe(d.read("SLUS_006.63")?.split_off(2048)))
    }
    pub fn at(&self, addr: usize) -> &[u8] {
        addr.checked_sub(0x8001_0000).and_then(|o| self.0.get(o..)).unwrap_or(&[])
    }
}

pub fn ndata(d: &Files, exe: &Exe) -> Result<BTreeMap<String, Vec<u8>>> {
    let (inf, dat) = (d.read("NDATA/NDATA.INF")?, d.read("NDATA/NDATA.DAT")?);
    let names = exe.at(0x8009_55e0);
    let mut out = BTreeMap::new();
    for i in 0..899.min(inf.len() / 4) {
        // names exist for 899 entries; a trailer follows
        let (s, n) = (u16_at(&inf, i * 4)? as usize, u16_at(&inf, i * 4 + 2)? as usize);
        if s == 0xffff {
            continue;
        }
        let p = exe.at(u32_at(names, i * 4)?);
        let name = String::from_utf8_lossy(&p[..p.iter().position(|&c| c == 0).unwrap_or(0)]).into_owned();
        let name = name.trim_end_matches(".DAT").replace('\\', "/"); // DATA0/M000
        out.insert(name, dat.get(s * 2048..(s + n) * 2048).context("NDATA entry outside the file")?.to_vec());
    }
    Ok(out)
}

/// An archive entry, by its name without `.DAT` (`DATA0/M000`).
pub fn entry<'a>(nd: &'a BTreeMap<String, Vec<u8>>, name: &str) -> Result<&'a [u8]> {
    Ok(nd.get(name).with_context(|| format!("{name} is not in the NDATA archive"))?)
}

/// "u32 n, n offsets" container used everywhere; returns the slices.
pub fn sections(d: &[u8]) -> Result<Vec<&[u8]>> {
    let n = u32_at(d, 0)?;
    if n > 4096 {
        bail!("bad section count");
    }
    // Offsets are not always sorted, so each slice runs to the end of the file.
    (0..n).map(|i| d.get(u32_at(d, 4 + i * 4)?..).context("bad section offset")).collect()
}
