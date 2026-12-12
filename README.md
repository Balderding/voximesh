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

## Command line

- `voximesh <in.vox> -o <outdir> [--target uwr|blender] [--budget low|high|N]`
- `voximesh --batch <folder|list.txt> -o <outdir> [--target ...] [--budget ...] [--jobs N]` (default jobs
  min(16, cores), at most 18)
- Exit code: 0 = every row ok, 2 = some row not ok, 1 = bad arguments.
- Flat models come out as slabs. **A slab is a pipeline stage, not a finished uwr item**: the report marks it
  `slab (unconverted)`, and it is converted to a real mesh in a later step. Do not install or review a slab as a
  finished item.

### Report

Every run writes `report.json` and `report.txt` into the output folder (one row per model):

| field | meaning |
| --- | --- |
| `input` | the .vox file |
| `status` | `ok`, `gate-fail` (written, but a check failed) or `error` (nothing written) |
| `stage` | how far the model is converted: `slab (unconverted)` |
| `reason` | why it failed a gate or errored, for example `12 pieces (need 1)` or `23264 triangles > 4096` |
| `warnings` | problems in the .vox that did not stop the run |
| `faces`, `triangles`, `pieces` | polygons written, triangles after triangulation, connected pieces |
| `outputs` | files written (NNN.obj, NNN.mtl, and .glb for the Blender target) |

The uwr gate: closed, manifold, one piece, at most 4096 triangles.

### Output spaces

- **uwr** (`--target uwr`): files `NNN.obj` + `NNN.mtl` (NNN = the item id, first three characters of the file
  name), flat colour per face, one `c_RRGGBB` material per palette colour. Same space as the in-game 32 px picture:
  uniform scale 32 / height, x = px - 16, z up along the picture (z = 32 - py), `-y` is the side the sprite
  camera sees, `+y` the back, 1 unit = one pixel of the 32 px picture. A five-line header describes axes, units
  and bounds.
- **Blender** (`--target blender`): `<name>.obj`, `<name>.mtl` and `<name>.glb`. 1 voxel = 1 unit, x and y
  centred, lowest point at z = 0, Z up, front seen from `-y`. The OBJ keeps quad-dominant polygons; the glb is
  triangulated and y-up (rotation only, no mirror).

## Pictures

`tools/` holds helpers (Python with PIL, run hidden; they only read the uwr files):

- `tools/sheet.py BATCHDIR OUTPREFIX` renders a uwr batch with `<blender>` and builds the five-column sheets
  (original 16x16 | 32x32 picture | 3D from the sprite camera | 3D 3/4 front | 3D 3/4 back), 24 items each.
  It uses the uwr render and collage scripts and `tools/sprite_cam.py`.
- `tools/blender_sheet.py BATCHDIR OUTPREFIX` makes three-column sheets (original | front | 3/4) for Blender
  output. `tools/blender_views.py` is its Blender side.
- `tools/import_check.py` imports OBJ and glb files headless in Blender and prints object and face counts.

## Licence

MIT, see [LICENSE](LICENSE).
