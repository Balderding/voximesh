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
- Plan 3 (in progress): smooth part outlines.
- Plan 3 (in progress): the low-budget ladder.

## 0.1.0

Plan 1: flat models to slab meshes.

- MagicaVoxel `.vox` reader (models capped at 256 voxels per axis) and writer.
- Flat model detection and closed, welded slab meshes; front coverage check.
- Mesh tools: weld, triangulate, mesh check (closed, manifold, pieces).
- Writers for uwr OBJ/MTL (flat colour per face) and Blender OBJ/MTL and glb.
- Command line: single model, `--batch` (folder or list file, `--jobs`), `--budget`, `--target uwr|blender`.
- `report.json` and `report.txt` per run, with a status per model.
- Portable build and test scripts with an optional git-ignored `local-env.cmd`.
