# The disc's formats

What the converter knows of the files of Bushido Blade 2 (PlayStation, USA, SLUS-00663), worked out from the data and from
`SLUS_006.63` (loaded at 0x80010000, after a header of 0x800 bytes). Everything is little-endian. Offsets are in bytes.

| File | Content |
|---|---|
| `NDATA/NDATA.INF`, `NDATA.DAT` | the archive of models, below |
| `MOTION/*.BBM`, `WIN.DAT` | motions |
| `TIM2D/`, `U_PIC/` | pictures: TIM files and sheets of them |
| `LOADSE/`, `*.XA` | sound banks (VAB), and XA ADPCM: music `BB2_*`, endings `END_*`, speech |
| `STR/OPENING.STR` | the opening movie, 30 frames a second |

## NDATA (`disc.rs`)

`NDATA.INF` has a u16 first sector and a u16 sector count for each of 899 entries (first sector 0xffff: none), then a trailer.
The names are in the executable: pointers at 0x800955e0.

| Entries | Content |
|---|---|
| `DATA0/M*` | fighters: meshes, rigid parts, ..., textures (the last section) |
| `DATA0/CHANBARA0`, `1` | Slash Mode: five fighters each |
| `DATA2/S00` to `S37` | arenas |
| `DATA8/WEP*`, `DATA9/WEP*` | weapons and practice weapons |

**Sections**: u32 count, then that many u32 offsets, not always ascending. **Texture sections** hold u32 offsets of lists; a
list is a u32 count and entries of 12 bytes: u32 offset of a TIM, then u16 x, y of its pixels and x, y of its palette in video
memory. A fighter's further lists are blood and dirt; a weapon file has a list for each weapon.

## Effects (`effects.rs`)

`TIM2D/GAME.BNK` (and `GAMECHAN`, `GAMEDAN`, `GAMESTO`, `GAMETRA`, the same but for the words after it) starts with 256 rows
of 256 bytes: 252 of texels of 4 bits (flares, sparks, smoke, flames, muzzle flashes, rings), 4 of eight palettes each. Which
palette a part has is not in the file; the converter's table was matched by looks.

## Rigid meshes (`mesh.rs`)

u16 vertices, u16 kind (not 0), the vertices (three i16), padding to 4 bytes, then groups of u16 count, u16 type up to a count
of 0. Type 0x20 and 0x21 are untextured shadow volumes, 4 bytes a polygon. Else the type's bits are:

| Bit | Meaning |
|---|---|
| 0 | unlit: no normals |
| 1 | double-sided |
| 2 | textured (always set) |
| 3 | quad |
| 4 | a normal for each corner |

A polygon: u16 texture page, u8, u8 GPU code (bit 1: half-transparent), u16 palette, u8 u, v for each corner, then the vertex
indices (u8) and the normals (three i16: x, y, z, or z, x, y for one whose offset in the polygon is not a multiple of 4, as in
every flat quad). Its size is 24 bytes, a quad's too; 36 and 44 with a normal for each corner; 16 and 20 unlit.

## Skinned meshes (`mesh.rs`)

Bit 15 of the first u16 is set. First the normals by bone, then for each of 13 bones its vertices and the polygons which are
complete by then, as the console draws them. A vertex between two bones is stored as two vectors, one in each bone's space,
already multiplied by their weights; the game adds the two transformed vectors. The converter gets the weight back from the
lengths of the vectors.

## Skeleton (`rig.rs`)

At 0x80094b96, 21 rows of five i16: the parent, x, y, z, and one more. Each fighter's scale (4096 is 1) is at 0x80094c68. The
hips and legs point the other way along x and y.

## Motions: `*.BBM` (`motion.rs`)

`M`, then u32 offsets: at 4 the clips, at 8 their data, at 16 the stream. A clip is a u16 first frame and a u16 offset of its
data, which starts with a u8 state (names: pointers at 0x8008d91c) and a u8 frame count.

A frame is 66 values: 3 for the root (height, direction, distance), and angles of 12 bits, 4096 a turn, with places for the two
weapons. The stream is bits, highest first, in little-endian u32 words: 63 base values of 12 bits, 63 modes of 2 bits, and at
byte 0x70 a big-endian u24 for each eighth frame, its place in bits after bit 0x380. Those frames are complete: a bit 1 and a
12-bit value, or a bit 0 for the base value. The frames between hold changes of the speed of each value, in its mode:

| Mode | Change |
|---|---|
| 0 | none |
| 1 | up to 12 zero bits give the length of a number; its lowest bit is the sign |
| 2 | bit 1: none; bit 0: 12 bits |
| 3 | bit 0: none; bit 1: 4 bits (sign, the 3 lowest bits), then a length and the higher bits as in mode 1, up to 8 |

The root's three values are always a bit 0 (zero) or a bit 1 and 16 bits.

`WIN.DAT` has 14336 bytes for each fighter: frames of 66 i16, up to one of zeros.

The motion sets are named by weapon and three digits: `U` katana, `S` broadsword, `T` nodachi, `K` long sword, `N` naginata, `Y`
yari. The table at 0x8008db1c says which set a fighter has for each weapon.

## Arenas (`stage.rs`)

A mesh list, a placement section and textures. The placement section has u16 cell, u16 mesh up to 0xffff: a grid of 32 by 32
cells of 2000 units, from -32000; then objects up to 0xffff: u16 mesh, three i32 of position, three i16 angles. Files of eight
sections have a second mesh list of breakable objects, whose places are not known. Arenas 3 and 13 have a second part, arena 34
is several rooms.
