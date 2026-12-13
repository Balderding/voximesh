# Changelog

## 0.2.0 (unreleased)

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
- Plan 3 (in progress): smooth part outlines.

## 0.1.0

Plan 1: flat models to slab meshes.

- MagicaVoxel `.vox` reader (models capped at 256 voxels per axis) and writer.
- Flat model detection and closed, welded slab meshes; front coverage check.
- Mesh tools: weld, triangulate, mesh check (closed, manifold, pieces).
- Writers for uwr OBJ/MTL (flat colour per face) and Blender OBJ/MTL and glb.
- Command line: single model, `--batch` (folder or list file, `--jobs`), `--budget`, `--target uwr|blender`.
- `report.json` and `report.txt` per run, with a status per model.
- Portable build and test scripts with an optional git-ignored `local-env.cmd`.
