# ok_bushido_blade2_converter

Converts your own Bushido Blade 2 disc (PlayStation, USA, SLUS-00663) into open formats: the fighters with their motions, the
weapons and the arenas as glTF; the music, speech, voices and effects as M4A; the opening movie as MP4; the pictures as PNG;
with an offline HTML5 gallery to look at them. One of the converters of OpenKumite (an open-source 3D fighting game engine, a
separate project).

> **Unofficial.** ok_bushido_blade2_converter is not affiliated with, endorsed or sponsored by the game's developers or
> publishers. Bushido Blade is a trademark of its owner; PlayStation is a trademark of Sony Interactive Entertainment. This
> repository contains no game data: you need your own legally obtained disc, which the converter reads on your computer. Do not
> ask for, or share, disc images or converted files.

## Use

You need [Rust](https://rustup.rs) and [ffmpeg](https://ffmpeg.org) (with libx264) on the PATH.

```sh
cargo build --release
target/release/bushidoblade2_convert "Bushido Blade 2 (USA).cue" out    # about 420 MB
```

Then open `out/index.html` with a double-click: it needs no server.

The disc image is in any format [ok_converter_common](https://github.com/openkumite/ok_converter_common) reads: `.cue` /
`.bin`, `.chd`, `.ccd` / `.img`, `.mds` / `.mdf`, `.ecm`, a popstation `EBOOT.PBP`, or any of them in a `.zip`, `.7z` or
another archive. An `.iso` works too, but keeps only 2048 bytes of each sector: no music, no speech and no movie come from it.
`--jobs N` sets the number of threads.

## The output

| Path | Content |
|---|---|
| `index.html` | the gallery; `assets/gallery.js` is its list of everything below, `assets/viewer.js` its script |
| `assets/fighters/<id>.glb` | 39 fighters: skinned, with their own katana moves, the shared moves and a win pose as clips |
| `assets/motions/<set>.glb` | 18 sets, 2,772 clips: every weapon's moves on the bare skeleton |
| `assets/arenas/<id>.glb` | 38 arenas |
| `assets/weapons/<id>.glb` | 58 weapons, sub-weapons and scabbards |
| `assets/ost`, `endings`, `cutscenes` | 19 pieces of music, 18 story endings, the lines of the cutscenes |
| `assets/voices`, `sfx` | the fighters' voices and the effects |
| `assets/video` | the opening movie |
| `assets/images` | portraits, arena cards, screens and menu sheets |

A `<name>.glb.js` beside each GLB is a compressed copy for the gallery alone: a page opened from disk cannot read other
files. 1 unit is a metre (1000 of the game's units, taken for millimetres). All fighters have the same skeleton, so the clips
of `assets/motions` play on any of them by node name; the weapon hangs from the node `weapon_1`.

## Known gaps

- Hits, damage and move commands are not read, and there is no install of these fighters into other games.
- Clips play at 30 frames a second, which looks right but was not found in the game's code. The pitch of voices and effects
  comes from the sound banks' tones and is an estimate too.
- Fighters' names were matched to the models by looks. The names of the weapons, of six arenas and of characters who are not
  on the select screen are descriptions. Some moves keep the game's own word (`KZRE`).
- Left out: the cutscenes' scripts (camera and bodies), the breakable objects of three arenas, the low-detail and hand models,
  the blood and dirt textures, the sound banks `SEL1`, `SEL2` and `GAME*`, which weapon the gun motions belong to.
- Four menu sheets and most of the effects are grey: the program chooses their colours.
- Other releases of the game are not supported.

## As a library

`convert(ctx, disc)`: the disc's data track (a `DiscFile` of ok_converter_common) into `ctx.out`, any `Vfs`, on `ctx.jobs`
threads.

`pack(ctx, disc, wanted)`: only the files and the clips a game asks for, without ffmpeg and on one thread if need be, as WASI
does: fighters without clips or a weapon, motion sets, arenas, weapons, PNG, FLAC and WAV.
[ok_bushido_blade2_pak_builder](https://github.com/openkumite/ok_bushido_blade2_pak_builder) uses it.

## Repository

| | |
|---|---|
| `src/` | the converter; `src/main.rs`: `bushidoblade2_convert` |
| `viewer/` | the gallery, built into the converter |
| `docs/FORMATS.md` | the disc's formats |

`viewer/viewer.bundle.js` is made from `viewer/viewer.js` and three.js. After a change to `viewer.js`:

```sh
cd viewer
npm install --no-save three@0.180.0 esbuild
npx esbuild viewer.js --bundle --minify --format=iife --global-name=BB2 --legal-comments=inline --outfile=viewer.bundle.js
```

## Checks

`sh check.sh` runs formatting, clippy, the tests and `cargo deny`; the git hooks (cargo-husky) and CI run it. The test that
needs the disc does nothing without it:

```sh
BUSHIDO_BLADE2_DISC="/path/to/game.cue" sh check.sh
```

## Releases

A tag `vX.Y.Z` (Cargo.toml's version; only organisation admins push `v*` tags) publishes a release: `bushidoblade2_convert`
for Linux (amd64, arm64), Windows and macOS (universal), with SHA256SUMS (`.github/workflows/release.yml`). `main` takes pull
requests only, its CI passing; Dependabot opens one grouped pull request a week.

## License

MIT ([LICENSE](LICENSE)). Third-party work: [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
