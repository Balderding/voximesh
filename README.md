# voximesh

Turn voxel models (MagicaVoxel `.vox`) and small pixel-art sprites into clean polygon meshes that follow the
shape the voxels *mean*, not their stair steps.

> **Status:** early. Phase 1 works: flat items become closed slab meshes, written as uwr OBJ or Blender OBJ/glb,
> single or in batches with a report. Smooth surfaces, shape recipes, drawn faces and the window/MCP parts are not
> built yet (the list below is the plan).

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

- `voximesh <in.vox> -o <outdir> [--target uwr|blender] [--budget low|high|N]`
- `voximesh --batch <folder|list.txt> -o <outdir> [--target ...] [--budget ...] [--jobs N]` (default jobs
  min(16, cores), at most 18)
- A list file has one path per line (`#` comments); relative paths are relative to the list file's folder.
- Before a model is written, its old output files (the exact names it would write) are removed, so a failed
  or empty row never sits beside an old result.
- Exit code: 0 = every row ok, 2 = some row not ok, 1 = bad arguments.
- Flat models come out as slabs. **A slab is a pipeline stage, not a finished uwr item**: the report marks it
  `slab (unconverted)`, and it is converted to a real mesh in a later step. Do not install or review a slab as a
  finished item.

### Report

Every run writes `report.json` and `report.txt` into the output folder (one row per model):

| field | meaning |
| --- | --- |
| `input` | the .vox file |
| `status` | `ok`; `gate-fail` (written, but a check failed); `over-budget` (written, more triangles/faces than a numeric `--budget`); `needs-approach-a` (not flat: thicker than 2 voxels or mixed colours in a column; nothing written); `empty` (no voxels or no faces; nothing written); `error` (could not be read or written; nothing written) |
| `stage` | how far the model is converted: `slab (unconverted)` for written flat slabs, empty otherwise |
| `reason` | why it failed a gate or errored, for example `12 pieces (need 1)` or `23264 triangles > 4096` |
| `warnings` | problems in the .vox that did not stop the run (for example several models, only the first is used) |
| `faces`, `triangles`, `pieces` | polygons written, triangles after triangulation, connected pieces |
| `outputs` | files written (NNN.obj, NNN.mtl, and .glb for the Blender target) |

The uwr gate: closed, manifold, one piece, at most 4096 triangles.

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

## Pictures

`tools/` holds helpers (Python with PIL, run hidden; they only read the uwr files). They take their paths from
environment variables, so nothing machine-specific is in the repository:

- `VOXIMESH_BLENDER`: the Blender executable.
- `VOXIMESH_UWR`: the uwr game folder (holds `data/sprites/objects` and `work/weapons3d`).
- `VOXIMESH_PY`: a Python with PIL for uwr's collage script (default: the Python running the tool).
- `VOXIMESH_SPRITES`: the folder of original 16x16 sprite PNGs (tests that read them skip without it).

A tool exits non-zero and prints the reason on stderr when Blender or a collage step fails or a picture is
missing.

- `tools/sheet.py BATCHDIR OUTPREFIX` renders a uwr batch with Blender (`VOXIMESH_BLENDER`) and builds the five-column sheets
  (original 16x16 | 32x32 picture | 3D from the sprite camera | 3D 3/4 front | 3D 3/4 back), 24 items each.
  It uses the uwr render and collage scripts and `tools/sprite_cam.py`.
- `tools/blender_sheet.py BATCHDIR OUTPREFIX` makes three-column sheets (original | front | 3/4) for Blender
  output. `tools/blender_views.py` is its Blender side.
- `tools/import_check.py` imports OBJ and glb files headless in Blender and prints object and face counts.

## Licence

MIT, see [LICENSE](LICENSE).
