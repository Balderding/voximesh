# Changelog

## Unreleased

- Textures: `--texture` (CLI and batch) or recipe key `"texture": true` writes the sprite's own pixels as
  `<stem>.png` beside a converted row's OBJ, with planar UVs from the sprite camera (the front shows the picture
  1:1). The OBJ keeps the flat `usemtl c_RRGGBB` groups (uwr's loader still sees the flat colours) and each
  material gets `map_Kd`; the .mtl starts with `# voximesh: texture nearest`. The PNG is a 2-wide atlas: front
  and back faces use the sprite with outline and background filled from the nearest body colour, side faces a
  copy with every near-black pixel refilled, so sides do not streak black lines. The Blender `.glb` embeds the
  PNG (NEAREST, clamp to edge). std-only PNG encoder (stored zlib blocks). Default off: every output
  byte-identical to before.
- `recipes/uwr128/204-piece-of-wood`: `outline_dark` 10 -> 11 (its outline greys 11 now drop; 12 failed the
  silhouette gate at 0.912; 11 scores sil 0.974, col 24).
- Smooth outlines on block-upscaled pictures: a picture made of aligned k x k blocks (k >= 2, at least 8 px
  left per side at 1x) is smoothed in blocks, so a 2x upscale gives exactly the 1x outline scaled by 2 instead of
  keeping every 2-px stair step as a corner. The front check then accepts a pixel when its block holds the majority.
- Smooth inner borders: where two parts of a body meet, each part's outline in that body is smoothed too and the
  columns near the border follow it, so the border loses its pixel stair steps like an outer outline (every column
  still has exactly one part). Also fixed: an outline with exactly one kept corner (a right triangle) was never
  smoothed and fell back to chamfered pixel steps.
- Dark outlines: recipe key `outline_dark` (and `--outline-dark` for `--regions`). Pixels with max(r, g, b) <= N
  that are 8-connected through such pixels to the background are the outline: dropped with `outline: drop`,
  ignored by the sprite gate like black, left out of part colours. Default 0 keeps the old pure-black rule.
- Region merge: recipe key `merge` (and `--merge` for `--regions`). Neighbouring regions within a colour distance
  join one region (anchored on the largest regions, no chaining), and specks under w x h / 512 px join their
  nearest-colour neighbour, so a 128 px picture gives a short map. Default 0 is unchanged.
- `--regions` prints a compact map for pictures over 32 px per side, and a closed stdout pipe ends it quietly
  (it used to panic with "failed printing to stdout").
- Flat part colour (`colour: part`): the part's representative tone, the part colour closest to its mean colour
  in each sprite-gate block, instead of the most common colour (shading pulled parts to their darkest tone). On
  the 16 px and 32 px test sets the colour scores stay equal or improve (32 px shield 31 -> 12, bones 76 -> 36).
- Lengths may be up to 128 sprite pixels and `shift` up to 64 (for 128 px pictures).
- `recipes/uwr128/`: recipes for 128 px pictures of the eight test items.

## 0.2.0 (2026-12-13)

Plan 2: sprite to mesh.

- PNG sprite input (std-only inflate and PNG decoder), with body, outline and a numbered region map
  (`--regions`).
- Recipe files (JSON, `<name>.recipe.json`): which region of the sprite becomes which shape (slab, box, roll,
  dome, blade, ball, rim), with `--recipe` and `--recipes <dir>` lookup in the CLI.
- Stage 0: recipes turn the sprite into 3D voxels whose front view equals the sprite (`--voxels` writes
  `<name>.stage0.vox`).
- Dual contouring with crease-aware normals to turn the voxels into a smooth surface.
- QEM decimation with a band limit and feature limits, to the chosen budget (`low`, `high`, or a number).
- Colour per part, or a 16-step gradient of the part's own tones.
- Sprite gate: converted uwr rows are checked against the sprite (silhouette and colour) and, for separate
  pieces, for resting on the floor; silhouette and colour appear in the report.
- Blender target writes quad-dominant OBJ for converted meshes.
- Hand-written recipes for the eight-item uwr test set (`recipes/uwr/`).
- Budget ladder: a converted uwr row on `--budget low` tries the low budget, then 2x, 4x, ... up to 4096 and writes the first mesh that passes the gates (`tries` in the report).
- `--gate-pics <dir>` (or `VOXIMESH_GATE_PICS`): score the sprite gate against uwr's in-game 32 px pictures. The report row gets `gate_ref` (`original` or `in-game`) and, for in-game, the original scores as `silhouette_original` and `colour_original`.
- `--help` / `-h` print the usage to stdout and exit 0; `--version` / `-V` print `voximesh <version>`.
- Smooth part outlines (Plan 3): stage 0 builds parts from smoothed outlines, so pixel stair steps become straight
  lines and curves while real corners stay, every pixel keeps its majority and the sprite gate still passes. Recipe
  key `smooth` (default `true`; `false` gives the old pixel-square voxels byte for byte).
- Recipe key `drop`: region numbers left out of the model (for example a stray spark); the gates treat their pixels
  like black ones and no voxel covers them.
- Resting gate for separate pieces: each body rests on the floor or on a supported body, and small stray pieces are
  reported. The budget ladder stops early only when resting or the body count is all that fails; open or
  non-manifold edges and too many triangles keep climbing.
- Sprite gate colour mean matches uwr's own sprite_match (covered pixels over black sprite pixels count).
- A sprite with more than 65535 regions is an error instead of wrapping region ids.

## 0.1.0

Plan 1: flat models to slab meshes.

- MagicaVoxel `.vox` reader (models capped at 256 voxels per axis) and writer.
- Flat model detection and closed, welded slab meshes; front coverage check.
- Mesh tools: weld, triangulate, mesh check (closed, manifold, pieces).
- Writers for uwr OBJ/MTL (flat colour per face) and Blender OBJ/MTL and glb.
- Command line: single model, `--batch` (folder or list file, `--jobs`), `--budget`, `--target uwr|blender`.
- `report.json` and `report.txt` per run, with a status per model.
- Portable build and test scripts with an optional git-ignored `local-env.cmd`.
