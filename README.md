# voximesh

Turn small pixel-art sprites and voxel models (MagicaVoxel `.vox`) into clean polygon meshes that follow the
shape the pixels *mean*, not their stair steps.

A sprite plus a small **recipe** file (which part of the picture is which shape: a blade, a roll, a dome ...)
becomes a smooth, coloured, low-poly mesh whose front view still equals the sprite. The mesh is checked against
the sprite before it is written, as a game-ready OBJ (for the game uwr) or as OBJ/glb for Blender, one model or
a whole folder with a report. Without a recipe, flat models become closed slab meshes.

One exe, Windows x64, Rust standard library only. The tool calls no LLM; a person or an assistant writes the
recipes.

> **Status:** early. The command line works end to end (see [Status and plan](#status-and-plan) for what is not
> built yet).

## Quick start

Download `voximesh-<version>-windows-x64.zip` from the Releases page of this repository, unzip it anywhere and
run it from a command prompt in that folder:

```
voximesh.exe --regions sprite.png
notepad sprite.recipe.json
voximesh.exe sprite.png -o out
voximesh.exe sprite.png -o out --target blender --texture
voximesh.exe --batch sprites -o out --recipes recipes\uwr
```

Line 1 prints the numbered region map of the sprite. Line 2: write the recipe next to the sprite (format below).
Line 3 writes `out\NNN.obj`, `NNN.mtl` and `report.txt` for the game. Line 4 writes OBJ and glb for Blender
with the sprite as texture. Line 5 converts a folder.

The zip holds `voximesh.exe`, this README, the licence and the `recipes/` folder; the `tools/` scripts are in the
repository, not the zip. Requirements: Windows x64. Blender is needed only for the optional `tools/` scripts,
and Python with PIL only for those scripts. `voximesh.exe --help` prints the usage, `--version` the version.

## Recipes

A recipe is a small JSON file next to a sprite (`<name>.recipe.json`). It says which part of the sprite becomes
which shape. voximesh reads the sprite (a PNG, or a flat `.vox`), splits it into **regions** (connected pixels of
one colour), groups regions into **parts**, and builds the thickness behind the front of every part from the
part's shape. The front view stays equal to the sprite. Then the voxels are smoothed into a surface, decimated to
the budget, coloured, and checked against the sprite.

### A worked example

A 16 x 16 round shield: black outline, grey rim, wood in two browns. `voximesh --regions 020-shield.png` prints
the map (`.` is transparent, `#` a dropped outline pixel) and the region list:

```
regions 8
  .   .   .   .   .   .   .   .   .   .   .   .   .   .   .   .
  .   .   .   .   #   #   #   #   #   #   #   #   .   .   .   .
  .   .   .   #   #   1   1   1   1   1   1   #   #   .   .   .
  .   .   #   1   1   1   2   3   3   4   1   1   1   #   .   .
  .   #   #   1   5   5   2   3   3   4   6   6   1   #   #   .
  .   #   1   1   5   5   2   3   3   4   6   6   1   1   #   .
  .   #   1   7   5   5   2   3   3   4   6   6   8   1   #   .
  ...
1 78788c pixels 44 first 5,2
2 5a3714 pixels 10 first 6,3
3 82501e pixels 20 first 7,3
  ...
```

Region 1 is the rim, regions 2 to 8 are the wood. The recipe `020-shield.recipe.json` names the rim by its
colour and gives everything else to the wood:

```json
{
  "voximesh_recipe": 1,
  "item": "shield",
  "colour": "gradient",
  "parts": [
    {"name": "rim", "colours": ["78788c"], "recipe": "rim", "width": 1.5, "rim": 2.5, "inner": 2},
    {"name": "wood", "rest": true, "recipe": "dome", "centre": 3.5, "rim": 1.5}
  ]
}
```

`voximesh 020-shield.png -o out` finds the recipe next to the sprite, writes `out/020.obj` and `020.mtl`, and
`out/report.txt` says how it went (86 triangles, one piece, silhouette 0.966 and colour distance 14 against the
sprite):

```
ok  020-shield.png  86/86  1    [converted]  sil 0.966 col 14
```

More examples: `recipes/uwr/` (16 px sprites), `recipes/uwr32/` (32 px pictures) and `recipes/uwr128/` (128 px
pictures) hold recipes for eight uwr items.

### Top-level keys

All but `voximesh_recipe` and `parts` are optional. An unknown key is an error row, for example
`recipe: unknown key thiknes`.

| key | default | meaning |
| --- | --- | --- |
| `voximesh_recipe` | required | format number, must be 1 |
| `item` | none | free text label |
| `parts` | required | list of parts, not empty (see below) |
| `scale` | 4 | voxels per sprite pixel, whole number 1 to 8 |
| `outline` | `drop` | `drop`: black outline pixels are not part of the body; `keep`: they are body pixels |
| `outline_dark` | 0 | 0 to 255. 0: only pure black pixels can be outline (the black network). Above 0: pixels with max(r, g, b) <= N that are 8-connected through such pixels to a transparent pixel or the picture edge are the outline (for pixel art whose outline is dark but not black); they are dropped with `outline: drop`, kept as body with `keep`, and either way the sprite gate ignores them like black pixels and part colours leave them out |
| `merge` | 0 | 0 to 765. Above 0: neighbouring regions whose colours are within N (the colour gate's distance, \|dr\| + \|dg\| + \|db\|) join one region. Regions anchor largest first and take neighbours within N of the anchor's own colour (no chaining away from it); then specks (regions under w x h / 512 px, 32 px on a 128 px picture) join the neighbour of the nearest colour. A merged region has its anchor's colour (what `colours` matches); numbering stays by first pixel |
| `drop` | `[]` | region numbers left out of the model (for example a stray 1-px spark); the gates treat their pixels like black ones, and no voxel covers them (smooth outlines included). A region may not be both dropped and named in a part's `regions`; parts that pick by `colours` or `rest` skip dropped regions |
| `pieces` | `one` | `one`: the parts must form one connected body; `separate`: items drawn as separate bits (each connected piece of the sprite is its own body, and every body rests on the floor) |
| `floor_deg` | 58 | for `separate`: the tilt in degrees (1 to 89) of the floor the bodies are rested on |
| `smooth` | true | `true`: parts are built from smoothed outlines (pixel stair steps become straight lines and curves, real corners stay, every pixel keeps its majority; a picture made of k x k blocks is smoothed in blocks, like its 1x picture scaled by k; borders between two parts are smoothed the same way); `false`: parts are built from the pixel squares exactly |
| `band` | 0.5 | how far the smooth surface may move from the voxel surface, in sprite pixels (above 0 up to 0.5); smaller stays closer to the voxels |
| `colour` | `part` | `part`: one flat colour per part, the part's representative tone (of the part's own colours, the one closest in sum to the part's mean colour in each 8 x 8 cell block of the sprite gate, so shading does not pull it to the darkest tone; black and dark-outline pixels left out); `gradient`: a 16-step gradient of the part's own tones |
| `texture` | false | true: write the sprite's pixels as a texture, as `--texture` (either one turns it on) |
| `crate_texture` | false | true: each face of a crate part is textured from the sprite region drawn for it, as `--crate-texture` (either one turns texture on) |
| `soften` | 0 | 0 to 16. Above 0: outline stair steps up to N pixels long are straightened (for big pictures whose outlines step by several pixels; real corners stay) |

### Part keys

| key | default | meaning |
| --- | --- | --- |
| `name` | required | the part's name; errors inside the part name it (`recipe: part <name>: ...`) |
| `recipe` | required | the shape (next table); its numbers are further keys of the part |
| `regions` | `[]` | region numbers (1 to 65535) from the `--regions` map that belong to the part |
| `colours` | `[]` | 6-digit hex colours; every region of such a colour belongs to the part |
| `rest` | false | true: the part takes every region nobody else claimed (at most one part) |
| `shift` | 0 | -64 to 64: moves the part's middle plane in depth, in sprite pixels |

A part chooses its pixels with `regions`, `colours`, or `rest`. The numbers of a shape are lengths in sprite
pixels, above 0 and up to 128 (`falloff` and `axis` aside):

| `recipe` | numbers | what they mean |
| --- | --- | --- |
| `slab` | `thickness` | total depth, constant |
| `box` | `depth` | total depth, constant |
| `roll` (`cylinder`) | `axis` (`auto`, `x`, `z`; default `auto`), `radius` (optional) | a tube lying along the axis (auto = the part's long direction); radius defaults to the part's half width |
| `dome` | `centre`, `rim`, `falloff` (0.5 to 8, default 2) | depth at the middle of the part and at its edge; falloff shapes the curve between them |
| `blade` (`taper`) | `spine`, `edge`, `axis` (default `auto`) | depth along the middle line (spine) and at the cutting edges, tapering across the part |
| `ball` (`sphere`) | `radius` (optional) | a sphere-like bulge; radius defaults to fit the part |
| `rim` (`extrude-rim`) | `width`, `rim`, `inner` | depth `rim` within `width` pixels of the part's edge, `inner` further in |
| `crate` | `cells` (1 to 16, optional), `front` (optional) | a box drawn in 3/4 view (front, top and side face visible) becomes a true cuboid: the three drawn faces give width, height and depth; each face takes its colours from its own part of the picture in `cells` x `cells` colour cells, hidden faces copy the opposite face by default. For a chest seen from above, set `"front": "left"` or `"front": "right"` to identify the drawn face with the latch. The exporter turns that face toward the viewer. With `crate_texture` or voxel export, the rear borrows wood from the side and the lid samples inside the front seam. Gated posed as drawn, then written standing level (a pure rotation) |
| `puff` | `depth` (optional) | a round bulge whose depth follows the distance to the outline (round kernels, grips); `depth` is the total depth in sprite pixels |

### Multi-piece items

An item drawn as several separate bits (a pair of boots, a handful of coins) must say so with
`"pieces": "separate"` in its recipe; the tool does not guess and does not hardcode any item. In uwr these are,
for example, items 025 026 031 149 183 193 198 218 220 221 222 223 271 277 288 298. For `separate`, each bit
becomes a body that is rested on the tilted floor (higher in the picture = further back, as uwr's food3d does).
A bit whose front is under 4 sprite pixels and under a quarter of the largest bit's front is a stray piece and a
gate failure (equal small bits, such as popcorn kernels, are real pieces); the reason names its regions, so the
recipe can leave them out with `"drop"`. Bodies that would touch only at a corner are reported (use
`"outline": "keep"` or `"pieces": "one"`). With `one`, a sprite whose parts are not connected is an error row.

## Command line

```
voximesh <sprite.png|in.vox> -o <outdir> [--recipe <file.json>] [--recipes <dir>] [--target uwr|blender] [--budget low|high|N] [--gate-pics <dir>] [--voxels] [--texture] [--texture-square N] [--crate-texture]
voximesh --batch <folder|list.txt> -o <outdir> [--recipes <dir>] [--target ...] [--budget ...] [--jobs N] [--gate-pics <dir>] [--voxels] [--texture] [--texture-square N] [--crate-texture]
voximesh --regions <sprite.png|in.vox> [--outline drop|keep] [--outline-dark N] [--merge N]
```

| option | goes with | meaning |
| --- | --- | --- |
| `<sprite.png\|in.vox>` | single | the one input; more than one is a usage error (use `--batch`) |
| `--batch <folder\|list.txt>` | batch | a folder collects `*.vox` and `*.png`, sorted by lower-case name; an item id present as both is a duplicate error row. A list file has one path per line (`#` comments); relative paths are relative to the list file's folder |
| `-o <outdir>` | single, batch | output folder (required); the models and `report.json` / `report.txt` go there |
| `--recipe <file.json>` | single | the recipe for the one input; with `--batch` it is a usage error (use `--recipes`) |
| `--recipes <dir>` | single, batch | folder of `<name>.recipe.json` files; a folder that does not exist is a usage error |
| `--target uwr\|blender` | single, batch | output space and files (see Outputs); default `uwr` |
| `--budget low\|high\|N` | single, batch | size of the mesh: a preset or a number above 0 (triangles for uwr, faces for Blender). Default `low` for uwr, `high` for Blender. With s = the model's surface voxels / `scale`² and base = max(12, s / 4): `low` = base (at most 4096 for uwr), `high` = 4 x base. A converted uwr row never aims above 4096, whatever the budget |
| `--jobs N` | batch | worker threads, 1 to 18 (larger values count as 18); default min(16, cores). Without `--batch` it is a usage error |
| `--gate-pics <dir>` | single, batch | folder of uwr's in-game 32x32 item pictures `<id>.png` for the sprite gate (see Gates); the env var `VOXIMESH_GATE_PICS` does the same and the flag wins. A folder that does not exist (or an empty value) is a usage error |
| `--voxels` | single, batch | converted rows also write `<name>.stage0.vox`, the stage 0 voxels (every voxel in the exact colour of the sprite pixel in front of it), for looking at in a voxel editor or with `tools/compare.py --voxels` |
| `--texture` | single, batch | converted rows also write `<name>.png`, the sprite's own pixels as a texture, and UVs (see Textures); same as the recipe key `"texture": true` |
| `--texture-square N` | single, batch | the texture is a square `N x N` picture (N a power of two from 16 to 4096): the atlas enlarged by the largest whole factor that fits, the rest edge-extended; implies `--texture` |
| `--crate-texture` | single, batch | recipe rows also texture each face of a crate part from the sprite region drawn for it (see Textures); implies `--texture`; same as the recipe key `"crate_texture": true` |
| `--regions <sprite.png\|in.vox>` | alone | prints the region map of a sprite to stdout and exits 0; an unreadable input exits 1 with the reason. Takes only `--outline`, `--outline-dark` and `--merge` beside it |
| `--outline drop\|keep` | `--regions` | outline rule of the map, default `drop` (the recipe key `outline`) |
| `--outline-dark N` | `--regions` | 0 to 255, as the recipe key `outline_dark` |
| `--merge N` | `--regions` | 0 to 765, as the recipe key `merge` |
| `--help`, `-h` | alone | prints the usage to stdout, exit 0 |
| `--version`, `-V` | alone | prints `voximesh <version>`, exit 0 |

Exit code: 0 = every row ok, 2 = some row not ok, 1 = bad arguments.

- **Region map.** `--outline-dark` and `--merge` make the map show the region numbers a recipe with those keys
  sees. A picture larger than 32 px per side prints a compact map: one cell per b x b pixels
  (b = ceil(longest side / 32)) showing the most common region of the cell, then the full region list. A closed
  output pipe (`| head`) ends the print quietly.
- **Recipe lookup** per input: the `--recipe` file; else `<recipes dir>/<name>.recipe.json` when `--recipes` is
  given and the file exists; else `<input folder>/<name>.recipe.json` when it exists (only without `--recipes`);
  else no recipe. `<name>` is the input file name without its extension.
- **Without a recipe** a `.png` becomes a slab (every opaque pixel one voxel, outline kept) and a flat `.vox`
  becomes a slab too. **A slab is a pipeline stage, not a finished uwr item**: the report marks it
  `slab (unconverted)`; give it a recipe to convert it to a real mesh. Do not install or review a slab as a
  finished item.
- **Old outputs.** Before a model is written, its old output files (the exact names it would write) are removed,
  so a failed or empty row never sits beside an old result. A stale `<name>.png` texture is removed only by a
  `--texture` run.

Environment variables:

| variable | read by | meaning |
| --- | --- | --- |
| `VOXIMESH_GATE_PICS` | voximesh | same as `--gate-pics` (the flag wins; an empty value counts as not set) |
| `VOXIMESH_TEST_DATA` | tests | folder holding `uwr-items/` and `uwr-runes-x8/` with `.vox` files |
| `VOXIMESH_SPRITES` | tests, tools | folder of the original sprite PNGs (`004-shortsword.png`) |
| `VOXIMESH_BLENDER` | tools | the Blender executable |
| `VOXIMESH_UWR` | tools | the uwr game folder (holds `data/sprites/objects` and `data/newsprites3d/objects`), read only |

## Outputs

### Output spaces

- **uwr** (`--target uwr`): files `NNN.obj` + `NNN.mtl` (NNN = the item id: the leading digits of the file
  name, zero padded to 3; a name without leading digits is an `error` row), triangles, flat colour per face, one
  `c_RRGGBB` material per palette colour. Same space as the in-game 32 px picture: uniform scale 32 / height,
  x = px - 16, z up along the picture (z = 32 - py), `-y` is the side the sprite camera sees, `+y` the back,
  1 unit = one pixel of the 32 px picture. A five-line header describes axes, units and bounds; a converted row
  has a sixth line, `converted: recipe <file>, parts N, bodies N`.
- **Blender** (`--target blender`): `<name>.obj`, `<name>.mtl` and `<name>.glb` (spaces and anything outside
  `A-Za-z0-9._-` in the file name become `_`). 1 voxel = 1 unit, x and y centred, lowest point at z = 0, Z up,
  front seen from `-y`. The OBJ keeps quad-dominant polygons; the glb is triangulated and y-up (rotation only,
  no mirror).

### Textures

With `--texture` (or the recipe key `"texture": true`) a converted row also writes `<name>.png`.

- The OBJ keeps exactly the flat OBJ's `usemtl c_RRGGBB` groups, names and face order (uwr takes the colour from
  the material name and skips UVs, so it shows the flat colours unchanged) and adds `vt` lines and `f v/vt`
  faces. Every material in the .mtl keeps its `Kd` and gets `map_Kd <name>.png`, and the .mtl starts with
  `# voximesh: texture nearest` (sample without filtering so the pixels stay crisp).
- The Blender `.glb` embeds the same PNG (sampler NEAREST, clamp to edge, `TEXCOORD_0`, `baseColorTexture`).
- The PNG is a 2-wide atlas (2w x h). UVs are a planar projection from the sprite camera: u = x / w,
  v = 1 - y / h in sprite pixels, so the front shows the picture 1:1 and the back shows it mirrored; both use
  the left half. Side faces (normal more than 45 degrees from the camera axis) use the right half.
- In the left half, outline pixels (pure black, or the dark border with `outline_dark`) and transparent pixels
  take the nearest body colour. The right half also refills every near-black pixel
  (max(r, g, b) <= max(`outline_dark`, 40), lines drawn inside the picture too), so sides streak body colours,
  never black lines.
- **Crates** (`--crate-texture` or the recipe key `"crate_texture": true`): each face of a crate part takes its
  texture from the sprite region drawn for it. The near corner splits the drawn hexagon into three sectors, one
  per visible face; the face's UVs map its corners onto its sector, so the drawing's own pixels (shading
  included) show on the face. The three hidden faces sit opposite the visible ones: each reuses its visible
  face's sector, mirrored along the sector's lower other edge, so the picture reads the same way from outside
  either face of a pair. Crate faces always sample the front (left) half; every other face keeps the planar
  projection above.
- Slab rows (no recipe) are not textured. Without the option every output is byte-identical to a run of a
  version without textures. A row whose texture would overwrite its own input is an error.

### Report

Every run writes `report.json` and `report.txt` into the output folder (one row per model):

| field | meaning |
| --- | --- |
| `input` | the .vox or .png file |
| `status` | `ok`; `gate-fail` (written, but a check failed); `over-budget` (written, more triangles/faces than allowed: a numeric `--budget` for every row, and for converted rows also the limit of the `low`/`high` preset); `needs-approach-a` (not flat: thicker than 2 voxels or mixed colours in a column; nothing written); `empty` (no voxels or no faces; nothing written); `error` (could not be read or written; nothing written) |
| `stage` | how far the model is converted: `slab (unconverted)` for written flat slabs, `converted` for recipe output, empty otherwise |
| `reason` | why it failed a gate or errored, for example `12 pieces (need 1)` or `23264 triangles > 4096` |
| `warnings` | problems that did not stop the run (for example several models in a .vox, only the first is used) |
| `faces`, `triangles`, `pieces` | polygons written, triangles after triangulation, connected pieces |
| `bodies` | converted rows: bodies built from the recipe (0 for slabs) |
| `silhouette`, `colour` | converted rows: how well the mesh seen from the sprite camera matches the sprite. `silhouette` is the share of picture pixels with the right inside/outside (1 = identical), `colour` the average colour distance on body pixels (0 = identical); `null` for slabs. report.txt shows them as `sil 0.973 col 41` |
| `recipe` | file name of the recipe used, empty without one |
| `tries` | budgets tried: 1 normally; a converted uwr row on `--budget low` climbs a ladder (see below) and reports how many steps it took; report.txt adds `tries N` when more than 1 |
| `gate_ref` | what the sprite gate scored against: `original` (the input sprite) or `in-game` (the `--gate-pics` picture); empty for rows without a gate. With `in-game`, `silhouette` and `colour` are the in-game scores and the row also has `silhouette_original` and `colour_original`; report.txt adds ` ref in-game` |
| `outputs` | files written (NNN.obj, NNN.mtl, `.glb` for the Blender target, `.stage0.vox` with `--voxels`, the texture `.png` with `--texture`) |

A panic inside one model becomes an `error` row; the batch goes on.

### Gates

The gates apply to the uwr target only: Blender rows, converted ones included, skip the pieces, resting/contact
and sprite gates; they still report `silhouette` and `colour` but are not failed by them.

The uwr gate: closed, manifold, at most 4096 triangles, one piece per body. A converted row must also match its
sprite (silhouette at least 0.95, colour at most 90; pure black pixels of the sprite are ignored, they are the
outline, as are `outline_dark` pixels; pixels of `drop` regions are ignored the same way) and, for `separate`:
no stray piece (`body K is a stray N-px piece: drop its region with "drop": [R]`), no two bodies touching, and
every body supported: on the tilted rest plane (within half a voxel), or within 1 pixel of another supported
body. Several failures are joined by `; ` in `reason`. A converted row is `over-budget` when decimation could
not get under the budget (`N triangles > L`; faces for the Blender target). Problems reading the sprite or
recipe, or building stage 0, are `error` rows with the reason as printed.

**In-game pictures.** Without `--gate-pics` the sprite gate is a stand-in scored against the original sprite,
so an `ok` row can still fail uwr's own gate, which uses its 32 px in-game pictures. With `--gate-pics <dir>`:
for an input whose name starts with a 3-digit id `NNN`, when `<dir>/NNN.png` exists and is 32x32, the sprite
gate (and the budget ladder) scores against that picture with the same rules (opaque black ignored both ways,
silhouette >= 0.95, colour <= 90, 8x8 blocks on the 32 grid). Without a picture for the item the gate falls
back to the original sprite; a picture that is present but unreadable or not 32x32 falls back too and adds a
row warning `gate-pics: NNN.png unreadable` / `not 32x32`. Recipe `drop` regions are ignored in the in-game
score too: each dropped pixel of the original covers its k x k cells of the 32 px picture (k = 32 / sprite
width); when the sprite is not 32 / k pixels both ways the drop is not applied to the in-game score and the row
warns `gate-pics: drop not applied to the in-game score (WxH sprite does not scale to 32x32)`.

**Budget ladder.** A converted uwr row on `--budget low` (the default) tries the low budget L, then 2L, 4L, ...
(each step capped at 4096, which is the last try). The first budget whose mesh passes the closed/manifold,
pieces, resting and sprite gates is written. If none passes, the 4096 result is written and the row is
`gate-fail` with that result's reason. A try that passes the sprite gate and fails only on resting (support,
stray) or on the body count stops the climb (a bigger budget cannot fix those): it is written as `gate-fail`
with its own reason. Open or non-manifold edges and too many triangles keep climbing. Numeric budgets and `high`
try once, and Blender rows try once. Only the chosen try's files are written.

## Build and test

Rust (target `x86_64-pc-windows-gnu`), standard library only, no crates.io dependencies. Pinned to Rust 1.99.1;
MinGW gcc is the linker.

Run `build.cmd` (release build). The exe is `target/x86_64-pc-windows-gnu/release/voximesh.exe`.
`test.cmd` runs the tests; arguments go to the test programs (`test.cmd --nocapture`, `test.cmd golden`).
`tools/release.cmd` runs the tests, builds and packs `dist\voximesh-<version>-windows-x64.zip`.

The scripts work from the folder they sit in and read the toolchain setup from an optional, git-ignored
`local-env.cmd` next to them (copy `local-env.example.cmd` and fix the paths). `CARGO_TARGET_DIR` defaults to
`target` in the project folder.

- Tests that need real model files read the folder in `VOXIMESH_TEST_DATA` (it holds `uwr-items/` and
  `uwr-runes-x8/`), and the tests that check converted meshes against the real sprites read `VOXIMESH_SPRITES`.
  Without them those tests print `skipped: VOXIMESH_TEST_DATA not set` (or `VOXIMESH_SPRITES`) and return. Run
  `test.cmd --nocapture` to see the messages.
- `tests/golden.rs` needs no files: it draws five tiny sprites, runs them through the whole pipeline with and
  without `--texture`, and pins triangle counts, gate scores, ladder tries and a hash of every flat OBJ, and
  checks that two runs give identical bytes. When a change to the outputs is intended, run
  `test.cmd golden_flat --nocapture` and paste the printed table over `GOLDEN` in that file.
- `tests/docs.rs` checks this README against the source: every option of `src/main.rs` and every recipe key and
  shape of `src/recipe.rs` must be in the tables above, and the tables may name nothing else.

## Pictures (tools)

`tools/` holds review helpers: Python with PIL on the outside, Blender on the inside. Everything runs hidden
(no window), on the CPU, and only reads the batch folders and the game folder. Paths come from arguments or
environment variables (`VOXIMESH_BLENDER`, `VOXIMESH_UWR`, `VOXIMESH_SPRITES`), so nothing machine-specific is
in the repository. A tool exits 1 and prints the reason on stderr when Blender or a folder is missing, a Blender
run fails or a picture is missing. An item id is the first 3 characters of a file name. The sheets use greys,
white and amber only.

- `tools/compare.py` makes comparison sheets, one row per item id and one labelled column per view, with each
  batch's report.json status, triangles, silhouette and colour in the row label:
  - `compare.py OLD_BATCH NEW_BATCH OUT.png [--labels A B] [--textured]`: before/after of two uwr batch folders
    (original sprite | A and B from the sprite camera | A and B 3/4 front). `--textured` shows the textures of
    `--texture` output (image nodes Closest + clamp, workbench texture colour); flat OBJs stay flat.
  - `compare.py OUT.png --voxels BATCH`: the `<id>.stage0.vox` files of a `--voxels` batch as coloured cubes
    (original sprite | 3/4 front | side | from above).
  - `compare.py OUT.png --col "LABEL=KIND:PATH" [--col ...]`: free columns, each with its label above it; with
    the two forms above the `--col` columns are added on the right. Kinds: `sprite` (folder of `<id>*.png`
    pixel art, several folders joined by `;` are tried in order), `pic` (ready pictures: a folder, or a file
    pattern with `{id}`), `cam` (uwr batch from the sprite camera), `front`, `q` (3/4 front), `back` (3/4 back),
    `side`, `top` (uwr or Blender batch), each of those with `-tex` for textured, and `vox-q`, `vox-side`,
    `vox-top`, `vox-front`, `vox-back` (folder of `.stage0.vox`).
  - Options: `--sprites DIR` (originals; default `VOXIMESH_SPRITES`; without it there is no original column),
    `--ids 004,060` (default: the ids every 3D column has), `--report LABEL=BATCH` (which report.json rows the
    row label shows; default: every batch folder of a 3D column), `--per N` (rows per page, writes
    `OUT-01.png` ...), `--cell PX` (default 240), `--jobs N` (Blender processes, default 2, at most 4, 2 threads
    each), `--work DIR` (renders; default `compare-work/` beside OUT.png), `--blender EXE`.
- `tools/sheet.py BATCHDIR OUTPREFIX [--per 24] [--textured] [--sprites DIR] [--pics DIR]` builds the
  five-column sheets of a uwr batch (original | in-game picture | 3D from the sprite camera | 3D 3/4 front |
  3D 3/4 back), 24 items each, as `OUTPREFIX-01.png` ... Originals come from `--sprites`, else
  `VOXIMESH_UWR/data/sprites/objects`, else `VOXIMESH_SPRITES`; in-game pictures from `--pics`, else
  `VOXIMESH_UWR/data/newsprites3d/objects` (an item without one shows its original).
- `tools/blender_sheet.py BATCHDIR OUTPREFIX [--per 12] [--textured] [--sprites DIR]` makes three-column sheets
  (original | front | 3/4) for Blender-target output.
- `sheet.py` and `blender_sheet.py` keep their renders in `sheet-work/` beside the sheets (`--work DIR` to
  change); nothing is written beside the batch folder.
- `tools/sheetlib.py` is the shared engine of the three (importable: `Column`, `build_sheets`).
  `tools/sprite_cam.py`, `tools/blender_views.py` and `tools/vox_views.py` are the Blender sides (usage in their
  first lines; `tools/bl_common.py` is their shared part). Without `VOXIMESH_UWR` the sprite camera uses the
  square 32-unit frame of a 16x16 sprite.
- `tools/import_check.py` imports OBJ and glb files headless in Blender and prints, per file, object, face and
  triangle counts, the image textures with their filters, and UV layers; a file that does not import is a
  `FAILED` line and exit code 1 (run Blender with `--python-exit-code 1`).

## Test set results

Eight uwr test items: plank 204, scroll 312, box 132, shield 060, shortsword 004, and the multi-piece popcorn
183, pile of bones 198 and campfire 298. All runs below are one batch with `--target uwr`; two runs give
identical reports and OBJ bytes.

**16 px sprites, Plan 2 (history, before smooth outlines).** With the hand-written recipes in `recipes/uwr/`,
the default budget (`low`) gave 3 ok and 5 gate-fail: 22 to 108 triangles were too few to keep the silhouette at
0.95. With `--budget high` all 8 rows were ok (48 to 652 triangles), with `--budget 4096` all 8 were ok at
silhouette 0.997 to 1.000, and `--target blender` gave 8 ok. The numbers passed, but the look did not: low
budgets were coarse facets, high budgets kept the pixel stair steps, and one flat colour per part lost the
boards and grain of the sprite.

**16 px sprites, smooth outlines (Plan 3, recipe `smooth` on by default).** The same batch at the default
budget gives 8 ok and 0 gate-fail, with no recipe changes: 48 to 272 triangles, silhouette 0.952 to 1.000
against the original sprite. The budget ladder needs 1 try for the box, the scroll and the shield, 2 for
the shortsword and the campfire, 3 for the popcorn and the plank, and 4 for the pile of bones. `--target blender` gives
8 ok. Outlines lose their pixel stair steps and no piece floats, but the box still reads as a rounded block,
the popcorn kernels are small squares, and stair steps remained where two parts meet (the shield's wood;
smoothed since, see the changelog). Scored against uwr's in-game pictures (`--gate-pics`) 4 of the 8 pass.
None of the eight is a finished uwr item yet.

**32 px in-game pictures (`recipes/uwr32/`, `scale` 2).** 8 of 8 ok at the default budget: 94 to 598
triangles, silhouette 0.980 to 1.000 and colour 0 to 44 against the 32 px input; the popcorn and the pile of
bones needed 2 tries.

**128 px pictures (`recipes/uwr128/`).** The same part plans with lengths x8 of the 16 px ones, `scale` 1,
`merge` 50 and an `outline_dark` matched to each picture's outline colour: 7 of 8 ok at the default budget
(1280 to 4096 triangles, silhouette 0.950 to 1.000 and colour 19 to 60 against the 128 px input). The pile of
bones fails at silhouette 0.939: the gate samples one pixel per 4 x 4 block, and along its thin bones many
blocks sample a body pixel while they are mostly dropped outline (with the outline kept, the narrow gaps fail
instead). Shapes read well (round kernels, bones, scroll, box), but the shield, plank and sword outlines keep
stair steps where the art itself steps by 2 px or more.

## Status and plan

Working today, from the command line: flat models to closed, welded slab meshes whose front and back match the
sprite pixel for pixel (Plan 1); sprite plus recipe to a smooth, coloured, decimated mesh that is checked
against the sprite (Plan 2), with smooth part outlines (Plan 3); dark outlines, region merge and recipes for
32 px and 128 px pictures; the sprite as a texture; uwr OBJ or Blender OBJ/glb, single or in batches with a
report.

Planned, not built yet:

- **Other voxel models** (not flat) get a smooth surface reduced to the budget; today they are
  `needs-approach-a` rows (with a recipe: an `error` row, `recipe needs a flat model`).
- **Shape fitting:** where a part fits a simple shape (cylinder, box, sphere), that part becomes the clean
  shape, so a voxel scroll comes out as a real tube with round ends.
- **Draw your own faces** onto the voxel surface (retopology style); they override the automatic result and are
  saved next to the model, so batch runs reuse them.
- **A desktop window and an MCP server** (`voximesh --mcp`, stdio) beside the headless command line, so an
  assistant can say what the item is (a plank, a scroll, a shield, a sword with grip and pommel), pick a shape
  recipe with numbers for each part and drive the tool. The tool itself calls no LLM.

## Licence

MIT, see [LICENSE](LICENSE).
