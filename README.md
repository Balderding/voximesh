# voximesh

Turn voxel models (MagicaVoxel `.vox`) and small pixel-art sprites into clean polygon meshes that follow the
shape the voxels *mean*, not their stair steps.

> **Status:** early. Phases 1 to 3 work from the command line: flat models become closed slab meshes, and a
> sprite plus a recipe file becomes a smooth, coloured, decimated mesh that is checked against the sprite. Smooth
> part outlines (Plan 3) are done. Meshes are written as uwr OBJ or Blender OBJ/glb, single or in batches with a
> report. Drawn faces and the window/MCP parts are not built yet (the list below is the plan).

## Download and run

Download `voximesh-<version>-windows-x64.zip` from the Releases page of this repository, unzip it anywhere and
run it from a command prompt in that folder (`voximesh.exe --help` prints the usage, `voximesh.exe --version` the version):

```
voximesh.exe --regions sprite.png
voximesh.exe sprite.png -o out --recipe sprite.recipe.json
```

The zip holds `voximesh.exe`, this README, the licence and the `recipes/` folder; the `tools/` scripts are in the
repository, not the zip. Requirements: Windows x64.
Blender is needed only for the optional `tools/` scripts, and Python with PIL only for those scripts. The
sections below describe the command line in full.

## What it will do

- **Voxels → mesh, at a budget you set.** Give a face count or a preset (`low` for games, `high` for further
  work in Blender).
  - Flat, sprite-like models become closed, welded slabs whose front and back match the sprite pixel for pixel.
  - Other models get a smooth surface reduced to the budget.
  - Where a part fits a simple shape (cylinder, box, sphere), that part becomes the clean shape: a voxel scroll
    comes out as a real tube with round ends.
- **Two kinds of output:**
  - **Game (low-poly):** triangles, flat colour per face (one material per palette colour), checked to be
    closed, manifold, one piece, and under the triangle limit.
  - **Blender:** quad-dominant OBJ, and glTF binary (`.glb`).
- **Draw your own faces** onto the voxel surface (retopology style); they override the automatic result and are
  saved next to the model, so batch runs reuse them.
- **Sprite → 3D voxels.** A sprite first becomes a 1-voxel-thick model. An LLM then says what the item is (a
  plank, a scroll, a shield, a sword with grip and pommel) and picks a shape recipe with numbers for each part.
  voximesh builds the thickness from those recipes, so the front view still equals the sprite. The tool itself
  calls no LLM: the LLM drives it through the MCP server.
- **One exe, three ways to run it:** a desktop window, a headless command line (single model or batch with a
  report), and an MCP server (`voximesh --mcp`, stdio) for AI assistants.

## Build

Rust (target `x86_64-pc-windows-gnu`), standard library only, no crates.io dependencies.

Run `build.cmd` (release build). The exe is `target/x86_64-pc-windows-gnu/release/voximesh.exe`.
`test.cmd` runs the tests. Pinned to Rust 1.99.1; MinGW gcc is the linker. No dependencies.

Both scripts work from the folder they sit in and read the toolchain setup from an optional, git-ignored
`local-env.cmd` next to them (copy `local-env.example.cmd` and fix the paths). `CARGO_TARGET_DIR` defaults to
`target` in the project folder.

Tests that need real model files read the folder in `VOXIMESH_TEST_DATA` (it holds `uwr-items/` and
`uwr-runes-x8/`). Without it those tests print `skipped: VOXIMESH_TEST_DATA not set` and return. Run
`test.cmd --nocapture` to see the messages.

## Command line

- `voximesh <sprite.png|in.vox> -o <outdir> [--recipe <file.json>] [--recipes <dir>] [--target uwr|blender] [--budget low|high|N] [--gate-pics <dir>] [--voxels] [--texture]`
- `voximesh --batch <folder|list.txt> -o <outdir> [--recipes <dir>] [--target ...] [--budget ...] [--jobs N] [--gate-pics <dir>] [--voxels] [--texture]`
  (default jobs min(16, cores), at most 18). A folder collects `*.vox` and `*.png`, sorted by lower-case name; an
  item id present as both is a duplicate error row. `--recipe` goes with one input only (with `--batch` it is a
  usage error, exit 1); use `--recipes <dir>` for a batch.
- `voximesh --regions <sprite.png|in.vox> [--outline drop|keep] [--outline-dark N] [--merge N]` prints the region
  map of a sprite (see Recipes) to stdout and exits 0; an unreadable input exits 1 with the reason. `--outline-dark`
  and `--merge` work like the recipe keys of the same name (`outline_dark`, `merge`), so the map shows the region
  numbers a recipe with them sees. A picture larger than 32 px per side prints a compact map: one cell per b x b
  pixels (b = ceil(longest side / 32)) showing the most common region of the cell, then the full region list.
  A closed output pipe (`| head`) ends the print quietly.
- `--voxels`: converted rows also write `<name>.stage0.vox`, the stage 0 voxels (every voxel in the exact colour
  of the sprite pixel in front of it), for looking at in a voxel editor.
- `--texture` (or the recipe key `"texture": true`): converted rows also write `<name>.png`, the sprite's own
  pixels as a texture. The OBJ keeps exactly the flat OBJ's `usemtl c_RRGGBB` groups, names and face order (uwr
  takes the colour from the material name and skips UVs, so it shows the flat colours unchanged) and adds `vt`
  lines and `f v/vt` faces; every material in the .mtl keeps its `Kd` and gets `map_Kd <name>.png`, and the .mtl
  starts with `# voximesh: texture nearest` (sample without filtering so the pixels stay crisp). The Blender
  `.glb` embeds the same PNG (sampler NEAREST, clamp to edge, `TEXCOORD_0`, `baseColorTexture`).
  The PNG is a 2-wide atlas (2w x h). UVs are a planar projection from the sprite camera: u = x / w,
  v = 1 - y / h in sprite pixels, so the front shows the picture 1:1 and the back shows it mirrored; both use the
  left half. Side faces (normal more than 45 degrees from the camera axis) use the right half. In the left half,
  outline pixels (pure black, or the dark border with `outline_dark`) and transparent pixels take the nearest
  body colour. The right half also refills every near-black pixel (max(r, g, b) <= max(`outline_dark`, 40),
  lines drawn inside the picture too), so sides streak body colours, never black lines. Slab rows (no recipe)
  are not textured. Without the option every output is byte-identical to before. A stale `<name>.png` is removed
  only by a `--texture` run, and a row whose texture would overwrite its own input is an error.
- `--gate-pics <dir>` (or the env var `VOXIMESH_GATE_PICS`; the flag wins): folder of uwr's in-game 32x32 item
  pictures `<id>.png`. For an input whose name starts with a 3-digit id `NNN`, when `<dir>/NNN.png` exists and is
  32x32, the sprite gate (and the budget ladder) scores against that picture with the same rules (opaque black
  ignored both ways, silhouette >= 0.95, colour <= 90, 8x8 blocks on the 32 grid). Without a picture the gate
  falls back to the original sprite. Without this option the gate is a stand-in scored against the original
  sprite, so an `ok` row can still fail uwr's own gate. A folder that does not exist (or an empty value) is a usage error (exit 1); a picture that is present but unreadable or not 32x32 falls back to the original and adds a row warning `gate-pics: NNN.png unreadable` / `not 32x32`.
- A list file has one path per line (`#` comments); relative paths are relative to the list file's folder.
- Recipe lookup per input: the `--recipe` file; else `<recipes dir>/<name>.recipe.json` when `--recipes` is given and
  the file exists; else `<input folder>/<name>.recipe.json` when it exists (only without `--recipes`); else no
  recipe. `<name>` is the input file name without its extension. Without a recipe a `.png` becomes a slab (every
  opaque pixel one voxel, outline kept) and a `.vox` goes the slab way as before.
- Before a model is written, its old output files (the exact names it would write) are removed, so a failed
  or empty row never sits beside an old result.
- Exit code: 0 = every row ok, 2 = some row not ok, 1 = bad arguments.
- Without a recipe, flat models come out as slabs. **A slab is a pipeline stage, not a finished uwr item**: the
  report marks it `slab (unconverted)`; give it a recipe to convert it to a real mesh. Do not install or review a
  slab as a finished item.

### Recipes

A recipe is a small JSON file next to a sprite (`<name>.recipe.json`). It says which part of the sprite becomes
which shape. voximesh reads the sprite (a PNG, or a flat `.vox`), splits it into **regions** (connected pixels of
one colour; `--regions` prints the numbered map, `.` is transparent, `#` a dropped outline pixel), groups regions
into **parts**, and builds the thickness behind the front of every part from the part's shape. The front view stays
equal to the sprite. Then the voxels are smoothed into a surface, decimated to the budget, coloured, and checked
against the sprite.

```json
{
  "voximesh_recipe": 1,
  "item": "plank",
  "scale": 4,
  "outline": "drop",
  "pieces": "one",
  "colour": "part",
  "band": 0.5,
  "floor_deg": 58,
  "parts": [
    {"name": "board", "rest": true, "recipe": "slab", "thickness": 2}
  ]
}
```

Top-level keys (all but `voximesh_recipe` and `parts` are optional; an unknown key is an error row, for example
`recipe: unknown key thiknes`):

| key | default | meaning |
| --- | --- | --- |
| `voximesh_recipe` | required | format number, must be 1 |
| `item` | none | free text label |
| `scale` | 4 | voxels per sprite pixel, whole number 1 to 8 |
| `outline` | `drop` | `drop`: black outline pixels are not part of the body; `keep`: they are body pixels |
| `pieces` | `one` | `one`: the parts must form one connected body; `separate`: items drawn as separate bits (each connected piece of the sprite is its own body, and every body rests on the floor) |
| `colour` | `part` | `part`: one flat colour per part, the part's representative tone (of the part's own colours, the one closest in sum to the part's mean colour in each 8 x 8 cell block of the sprite gate, so shading does not pull it to the darkest tone; black and dark-outline pixels left out); `gradient`: a 16-step gradient of the part's own tones |
| `band` | 0.5 | how far the smooth surface may move from the voxel surface, in sprite pixels (above 0 up to 0.5); smaller stays closer to the voxels |
| `floor_deg` | 58 | for `separate`: the tilt in degrees (1 to 89) of the floor the bodies are rested on |
| `smooth` | true | `true`: parts are built from smoothed outlines (pixel stair steps become straight lines and curves, real corners stay, every pixel keeps its majority; a picture made of k x k blocks is smoothed in blocks, like its 1x picture scaled by k; borders between two parts are smoothed the same way); `false`: parts are built from the pixel squares exactly |
| `parts` | required | list of parts, not empty |
| `texture` | false | true: write the sprite's pixels as a texture, as `--texture` (either one turns it on) |
| `outline_dark` | 0 | 0 to 255. 0: only pure black pixels can be outline (the black network). Above 0: pixels with max(r, g, b) <= N that are 8-connected through such pixels to a transparent pixel or the picture edge are the outline (for pixel art whose outline is dark but not black); they are dropped with `outline: drop`, kept as body with `keep`, and either way the sprite gate ignores them like black pixels and part colours leave them out |
| `merge` | 0 | 0 to 765. Above 0: neighbouring regions whose colours are within N (the colour gate's distance, \|dr\| + \|dg\| + \|db\|) join one region. Regions anchor largest first and take neighbours within N of the anchor's own colour (no chaining away from it); then specks (regions under w x h / 512 px, 32 px on a 128 px picture) join the neighbour of the nearest colour. A merged region has its anchor's colour (what `colours` matches); numbering stays by first pixel |
| `drop` | `[]` | region numbers left out of the model (for example a stray 1-px spark); the gates treat their pixels like black ones, and no voxel covers them (smooth outlines included). A region may not be both dropped and named in a part's `regions`; parts that pick by `colours` or `rest` skip dropped regions |

A part has `name`, a `recipe` (shape) with its numbers, and chooses its pixels with `regions` (region numbers),
`colours` (6-digit hex colours), or neither (`rest`: true, at most one part, takes every region nobody else
claimed). Optional `shift` (-64 to 64) moves the part's middle plane in depth. All lengths are in sprite pixels,
above 0 and up to 128.

| `recipe` | numbers | what they mean |
| --- | --- | --- |
| `slab` | `thickness` | total depth, constant |
| `box` | `depth` | total depth, constant |
| `roll` (`cylinder`) | `axis` (`auto`, `x`, `z`), `radius` (optional) | a tube lying along the axis (auto = the part's long direction); radius defaults to the part's half width |
| `dome` | `centre`, `rim`, `falloff` (0.5 to 8, default 2) | depth at the middle of the part and at its edge; falloff shapes the curve between them |
| `blade` (`taper`) | `spine`, `edge`, `axis` | depth along the middle line (spine) and at the cutting edges, tapering across the part |
| `ball` (`sphere`) | `radius` (optional) | a sphere-like bulge; radius defaults to fit the part |
| `rim` (`extrude-rim`) | `width`, `rim`, `inner` | depth `rim` within `width` pixels of the part's edge, `inner` further in |

**Multi-piece items.** An item drawn as several separate bits (a pair of boots, a handful of coins) must say so
with `"pieces": "separate"` in its recipe; the tool does not guess and does not hardcode any item. In uwr these
are, for example, items 025 026 031 149 183 193 198 218 220 221 222 223 271 277 288 298. For `separate`, each bit
becomes a body that is rested on the tilted floor (higher in the picture = further back, as uwr's food3d does).
A bit whose front is under 4 sprite pixels and under a quarter of the largest bit's front is a stray piece and a
gate failure (equal small bits, such as popcorn kernels, are real pieces); the reason names its regions, so the
recipe can leave them out with `"drop"`. Bodies that would touch only at a corner are reported (use
`"outline": "keep"` or `"pieces": "one"`). With `one`, a sprite whose parts are not connected is an error row.

### Report

Every run writes `report.json` and `report.txt` into the output folder (one row per model):

| field | meaning |
| --- | --- |
| `input` | the .vox or .png file |
| `status` | `ok`; `gate-fail` (written, but a check failed); `over-budget` (written, more triangles/faces than allowed: a numeric `--budget` for every row, and for converted rows also the limit of the `low`/`high` preset); `needs-approach-a` (not flat: thicker than 2 voxels or mixed colours in a column; nothing written); `empty` (no voxels or no faces; nothing written); `error` (could not be read or written; nothing written) |
| `stage` | how far the model is converted: `slab (unconverted)` for written flat slabs, `converted` for recipe output, empty otherwise |
| `reason` | why it failed a gate or errored, for example `12 pieces (need 1)` or `23264 triangles > 4096` |
| `warnings` | problems in the .vox that did not stop the run (for example several models, only the first is used) |
| `faces`, `triangles`, `pieces` | polygons written, triangles after triangulation, connected pieces |
| `bodies` | converted rows: bodies built from the recipe (0 for slabs) |
| `silhouette`, `colour` | converted rows: how well the mesh seen from the sprite camera matches the sprite. `silhouette` is the share of picture pixels with the right inside/outside (1 = identical), `colour` the average colour distance on body pixels (0 = identical); `null` for slabs. report.txt shows them as `sil 0.973 col 41` |
| `recipe` | file name of the recipe used, empty without one |
| `tries` | budgets tried: 1 normally; a converted uwr row on `--budget low` climbs a ladder (see below) and reports how many steps it took; report.txt adds `tries N` when more than 1 |
| `gate_ref` | what the sprite gate scored against: `original` (the input sprite) or `in-game` (the `--gate-pics` picture); empty for rows without a gate. With `in-game`, `silhouette` and `colour` are the in-game scores and the row also has `silhouette_original` and `colour_original`; report.txt adds ` ref in-game` |
| `outputs` | files written (NNN.obj, NNN.mtl, `.glb` for the Blender target, `.stage0.vox` with `--voxels`, the texture `.png` with `--texture`) |

The gates below (closed and manifold, triangle cap, pieces, resting and contact, sprite match) apply to the uwr
target only: Blender rows, converted ones included, skip the pieces, resting/contact and sprite gates; they still
report `silhouette` and `colour` but are not failed by them.

Without `--gate-pics` the sprite gate is a stand-in scored against the original sprite; uwr's own gate uses its 32 px in-game pictures, so pass `--gate-pics` for the same check. Recipe `drop` regions are ignored in the in-game score too: each dropped
pixel of the original covers its k x k cells of the 32 px picture (k = 32 / sprite width); when the sprite is not
32 / k pixels both ways the drop is not applied to the in-game score and the row warns
`gate-pics: drop not applied to the in-game score (WxH sprite does not scale to 32x32)`.

The uwr gate: closed, manifold, at most 4096 triangles, one piece per body. A converted row must also match its
sprite (silhouette at least 0.95, colour at most 90; pure black pixels of the sprite are ignored, they are the
outline; pixels of `drop` regions are ignored the same way) and, for `separate`: no stray piece
(`body K is a stray N-px piece: drop its region with "drop": [R]`), no two bodies touching, and every body
supported: on the tilted rest plane (within half a voxel), or within 1 pixel of another supported body. Several failures are
joined by `; ` in `reason`. For a converted uwr row the OBJ header has a sixth line,
`converted: recipe <file>, parts N, bodies N`. A converted row is `over-budget` when decimation could not get
under the budget (`N triangles > L`; faces for the Blender target). Problems reading the sprite or recipe, or
building stage 0, are `error` rows with the reason as printed.

Budget ladder: a converted uwr row on `--budget low` (the default) tries the low budget L, then 2L, 4L, ... (each
step capped at 4096, which is the last try). The first budget whose mesh passes the closed/manifold, pieces,
resting and sprite gates is written. If none passes, the 4096 result is written and the row is `gate-fail` with that
result's reason. A try that passes the sprite gate and fails only on resting (support, stray) or on the body count
stops the climb (a bigger budget cannot fix those): it is written as `gate-fail` with its own reason. Open or
non-manifold edges and too many triangles keep climbing. Numeric budgets and `high` try once, and
Blender rows are unchanged. Only the chosen try's files are written.

### Output spaces

- **uwr** (`--target uwr`): files `NNN.obj` + `NNN.mtl` (NNN = the item id: the leading digits of the file
  name, zero padded to 3; a name without leading digits is an `error` row), flat colour per face, one `c_RRGGBB` material per palette colour. Same space as the in-game 32 px picture:
  uniform scale 32 / height, x = px - 16, z up along the picture (z = 32 - py), `-y` is the side the sprite
  camera sees, `+y` the back, 1 unit = one pixel of the 32 px picture. A five-line header describes axes, units
  and bounds.
- **Blender** (`--target blender`): `<name>.obj`, `<name>.mtl` and `<name>.glb` (spaces and anything outside
  `A-Za-z0-9._-` in the file name become `_`). 1 voxel = 1 unit, x and y
  centred, lowest point at z = 0, Z up, front seen from `-y`. The OBJ keeps quad-dominant polygons; the glb is
  triangulated and y-up (rotation only, no mirror).

## Test set results

Plan 2 history (before smooth outlines): `recipes/uwr/` holds hand-written recipes for eight uwr test items (plank 204, scroll 312, box 132, shield 060,
shortsword 004, and the multi-piece popcorn 183, pile of bones 198 and campfire 298). Run as a batch with
`--target uwr`, the default budget (`low`, a quarter of the surface cells per sprite pixel squared) gives 3 ok and 5
gate-fail: 22 to 108 triangles are too few to keep the silhouette at 0.95. With `--budget high` all 8 rows are ok
(48 to 652 triangles), with `--budget 4096` all 8 are ok at silhouette 0.997 to 1.000, and `--target blender` gives 8
ok. Two runs give identical reports and OBJ bytes. The numbers pass, but the look does not yet: low budgets are coarse
facets, high budgets keep the pixel stair steps, and one flat colour per part loses the boards and grain of the
sprite. None of the eight is a finished uwr item yet.

With smooth outlines (Plan 3, recipe `smooth` on by default) the same batch at the default budget gives 8 ok and 0
gate-fail, with no recipe changes: 48 to 272 triangles, silhouette 0.952 to 1.000 against the original sprite. The
budget ladder needed 1 try for the box and the scroll, 2 for the shortsword, shield and campfire, 3 for the popcorn
and the plank, and 4 for the pile of bones. Two runs give identical reports and OBJ bytes, and `--target blender`
gives 8 ok. Outlines lose their pixel stair steps and no piece floats, but the box still reads as a rounded block,
the popcorn kernels are small squares, and stair steps remained where two parts meet (the shield's wood; smoothed
since, see the changelog). Scored against uwr's in-game pictures (`--gate-pics`) 4 of the 8 pass.

128 px pictures (`recipes/uwr128/`, the same part plans with lengths x8 of the 16 px ones, `scale` 1, `merge` 50
and an `outline_dark` matched to each picture's outline colour): 7 of 8 ok on one batch at the default budget
(1228 to 4096 triangles, silhouette 0.950 to 1.000 and colour 19 to 60 against the 128 px input). The pile of
bones fails at silhouette 0.939: the gate samples one pixel per 4 x 4 block, and along its thin bones many blocks
sample a body pixel while they are mostly dropped outline (with the outline kept, the narrow gaps fail instead).
Two runs give identical reports and OBJ bytes. Shapes read well (round kernels, bones, scroll, box), but the
shield, plank and sword outlines keep stair steps where the art itself steps by 2 px or more.

## Pictures

`tools/` holds helpers (Python with PIL, run hidden; they only read the uwr files). They take their paths from
environment variables, so nothing machine-specific is in the repository:

- `VOXIMESH_BLENDER`: the Blender executable.
- `VOXIMESH_UWR`: the uwr game folder (holds `data/sprites/objects` and `work/weapons3d`).
- `VOXIMESH_PY`: a Python with PIL for uwr's collage script (default: the Python running the tool).
- `VOXIMESH_SPRITES`: the folder of original 16x16 sprite PNGs (the tests that check converted meshes against
  the real sprites read it and skip without it).

A tool exits non-zero and prints the reason on stderr when Blender or a collage step fails or a picture is
missing.

- `tools/sheet.py BATCHDIR OUTPREFIX` renders a uwr batch with Blender (`VOXIMESH_BLENDER`) and builds the five-column sheets
  (original 16x16 | 32x32 picture | 3D from the sprite camera | 3D 3/4 front | 3D 3/4 back), 24 items each.
  It uses the uwr render and collage scripts and `tools/sprite_cam.py`.
- `tools/blender_sheet.py BATCHDIR OUTPREFIX` makes three-column sheets (original | front | 3/4) for Blender
  output. `tools/blender_views.py` is its Blender side.
- `tools/compare.py OLD_BATCH NEW_BATCH OUT.png [--labels A B] [--jobs 4]` makes a before/after sheet of two batch folders: one row per id found in both (original sprite | A and B from the sprite camera | A and B 3/4 front), with each report.json status, silhouette, colour and triangle count in the row label. It needs `VOXIMESH_BLENDER`, `VOXIMESH_UWR` and `VOXIMESH_SPRITES`, runs at most 4 hidden Blender processes on the CPU, and keeps its renders in `compare-work/` beside OUT.png.
- `tools/import_check.py` imports OBJ and glb files headless in Blender and prints object and face counts.

## Licence

MIT, see [LICENSE](LICENSE).
