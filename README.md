# voximesh

Turn voxel models (MagicaVoxel `.vox`) and small pixel-art sprites into clean polygon meshes that follow the
shape the voxels *mean*, not their stair steps.

> **Status:** early. The design is done; the first code (core, flat items, OBJ/glb output, command line and
> batches) is being written now. Nothing here is usable yet.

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

Run `build.cmd` (release build, 4 jobs). The exe is `target/x86_64-pc-windows-gnu/release/voximesh.exe`.
`test.cmd` runs the tests. Pinned to Rust 1.99.1; MinGW gcc is the linker. No dependencies.

## Command line

- `voximesh <in.vox> -o <outdir> [--target uwr|blender] [--budget low|high|N]`
- `voximesh --batch <folder|list.txt> -o <outdir> [--target ...] [--budget ...] [--jobs N]` (default jobs min(16, cores), at most 18)
- Writes `report.json` and `report.txt` (status, stage, reason, faces, triangles, pieces). Exit 0 = every row ok, 2 = some row not ok, 1 = bad arguments.
- Flat models come out as slabs. A slab is a pipeline stage (`slab (unconverted)` in the report), not a finished uwr item: it is converted to a real mesh in a later step.

## Licence

MIT, see [LICENSE](LICENSE).
