//! The sheet of a duel's effects, the first 0x10000 bytes of `TIM2D/GAME.BNK`: 512 by 252 texels of 4 bits, then 32 palettes.
use crate::disc::u16_at;
use crate::mesh::rgba;
use anyhow::{Context, Result};

pub const SIZE: [usize; 2] = [512, 252];
const ROW: usize = SIZE[0] / 2;
/// Which part has which palette (x, y, width, height, palette); `REST` is the others'. Matched by looks: the wrong one
/// makes steps out of what fades.
const PARTS: [(usize, usize, usize, usize, usize); 15] = [
    (0, 0, 64, 64, 0),
    (128, 0, 64, 64, 26),
    (128, 64, 64, 128, 14),
    (192, 0, 64, 32, 1),
    (192, 192, 64, 32, 2),
    (0, 192, 192, 32, 1),
    (0, 224, 64, 28, 11),
    (64, 224, 64, 28, 1),
    (256, 0, 192, 64, 4),
    (256, 64, 128, 64, 13),
    (384, 64, 64, 64, 1),
    (256, 128, 64, 20, 7),
    // the flames of a blast
    (256, 148, 192, 32, 12),
    (320, 180, 128, 72, 2),
    (256, 180, 64, 72, 8),
];
const REST: usize = 8;

/// The sheet in color; most of it is grey, and the program dyes it.
pub fn sheet(bank: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(SIZE[0] * SIZE[1] * 4);
    for (y, x) in (0..SIZE[1]).flat_map(|y| (0..SIZE[0]).map(move |x| (y, x))) {
        let part = PARTS.iter().find(|p| (p.0..p.0 + p.2).contains(&x) && (p.1..p.1 + p.3).contains(&y));
        let index = *bank.get(y * ROW + x / 2).context("short effects")? >> (x % 2 * 4) & 15;
        let palette = SIZE[1] * ROW + part.map_or(REST, |p| p.4) * 32;
        out.extend(rgba(u16_at(bank, palette + usize::from(index) * 2)?, false));
    }
    Ok(out)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn a_part_has_its_own_palette() {
        let mut bank = vec![0; 0x10000];
        // color 2 of the flames' palette is red, that of the rest's is green
        bank[SIZE[1] * ROW + 12 * 32 + 4..][..2].copy_from_slice(&0x801fu16.to_le_bytes());
        bank[SIZE[1] * ROW + REST * 32 + 4..][..2].copy_from_slice(&0x83e0u16.to_le_bytes());
        bank[150 * ROW + 130] = 0x20;
        bank[100 * ROW + 240] = 0x02;
        let px = sheet(&bank).unwrap();
        let at = |x: usize, y: usize| &px[(y * SIZE[0] + x) * 4..][..4];
        assert_eq!([at(260, 150), at(261, 150), at(480, 100)], [&[0; 4], &[255, 0, 0, 255], &[0, 255, 0, 255]]);
        assert!(sheet(&bank[..0xfc00]).is_err());
    }
}
