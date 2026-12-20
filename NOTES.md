# imp-prop — crate fit property tests: harness design + "before" measurements

Branch `imp-prop` @ `f45274b` (the pre-polish state of `imp-g`). 2026-12-15/16 night round.
This is the **before** picture for the parent's `crate_fit` polish on `imp-g`; the harness in
`tests/crate_props.rs` is the regression suite to re-run after the polish lands.

Run it:

```
cmd /c "call X:\voximesh-wt\imp-prop\local-env.cmd && cargo test --release crate_props"          # silent, asserts floors
VXPROP=1 cargo test --release crate_props -- --nocapture                                        # per-case detail + summary lines
VXPROP_N=20 cargo test --release crate_props -- --nocapture                                      # quick exploration (asserts nothing)
```

---

## 1. Harness design (`tests/crate_props.rs`, 388 lines, std-only)

- **Access.** voximesh is binary-only (no `src/lib.rs`), and editing `src/` is forbidden, so the
  modules under test are included into the test crate with `#[path = "../src/....rs"]`
  (stage0, convert, spritegate, sprite, recipe, and their dependency closure + `tests/common/mod.rs`).
  Side effect: those modules' own `#[cfg(test)]` tests compile into this binary too, so a bare
  `cargo test` runs them twice and the known `crate_is_twelve_triangles_posed_as_drawn` failure
  appears twice (once in the unit-test binary, once here) until the parent's polish lands.
  Filtered runs (`cargo test crate_props`) are unaffected. Verified: this binary = 187 passed,
  1 failed (the known one), 1 ignored, plus the 3 harness tests green.
- **PRNG.** Hand-rolled splitmix64 (no rand crate), fixed seeds `0xC0FFEE00_00000032/64/128`.
  Determinism verified: two full runs produced byte-identical per-case lines.
- **Case generation** (200 cases per size). Integer dims 8..=64 per axis; yaw and pitch uniform in
  [10, 80) degrees (at 0/90 a face vanishes and the silhouette is no longer a hexagon by
  construction, so the drawing contract does not apply); near corner uniform in the range that
  keeps the whole hexagon inside a 1 px canvas margin. Draws whose projected hexagon does not fit
  the canvas are rejected — the rejection rate is itself a finding (below).
- **Pipeline** (exactly the crate tests' calls in `src/convert.rs`):
  `stage0::test_crate_drawing(size, dims, yaw, pitch, near)` → `stage0::build` (crate recipe,
  `cells: 1`) → `convert::convert` → `convert::uwr_mesh` → `spritegate::sprite_match`.
- **Metrics.** `sil` = gate silhouette rule (32-row grid, 8-of-16 sub-samples, black = outline
  excluded both ways). `col` = gate colour: mean over 8×8 blocks of the per-channel |model mean −
  sprite mean| summed over RGB — i.e. a **sub-pixel face-boundary alignment** signal, not a
  coarse fit signal. Geometry error vs the true values from `test_crate_drawing`: near-corner
  distance in px (`near_err`), max relative edge-length error (`len_err`), depth error (`z_err`).
- **Two bars.** "bar" = the 80 px unit-test criterion `sil >= 0.97 && col <= 20`. "gate" = the
  product gate constants `SIL_MIN 0.95 / COL_MAX 90`. Both are reported per case.
- **Committed assertions.** Per size: `bar_count >= floor` with floors **70 / 88 / 110**, chosen
  after seeing the data at ≈ two-thirds of the observed counts (106 / 132 / 165). Loose on
  purpose: the suite must pass now, stay green as the polish improves things, and still trip if a
  change regresses a whole batch. Tests are silent by default; `VXPROP=1` prints `case ...` lines
  plus a per-size `summary ...` line (medians/percentiles/min/max); `VXPROP_N` overrides the case
  count for exploration and asserts nothing.

---

## 2. Results (200 cases per size, pre-polish fit)

| metric | 32 px | 64 px | 128 px |
|---|---|---|---|
| generator rejects (hexagon does not fit canvas) | 4884 draws (96%) | 156 (44%) | 0 |
| build refusals | 18 (9.0%) | 16 (8.0%) | 7 (3.5%) |
| **bar passes** (sil≥0.97 ∧ col≤20) | **106 / 200 (53%)** | **132 / 200 (66%)** | **165 / 200 (82.5%)** |
| gate passes (sil≥0.95 ∧ col≤90) | 175 / 200 (87.5%) | 176 / 200 (88%) | 190 / 200 (95%) |
| sil min / p5 / med / max | 0.9441 / 0.9697 / 0.9870 / 1.0 | 0.9175 / 0.9630 / 0.9841 / 1.0 | 0.9375 / 0.9766 / 1.0 / 1.0 |
| col med / max | 17.4 / 256.4 | 10.3 / 206.0 | 6.1 / 202.6 |

Bar-failure decomposition (of built cases):

| size | bar failures | sil < 0.97 | colour-only (sil ≥ 0.97, col > 20) |
|---|---|---|---|
| 32 | 76 | 10 | **66** |
| 64 | 52 | 22 | **30** |
| 128 | 28 | 5 | **23** |

Colour is the dominant bar-failure mode at every size. Of those colour-only failures, most
co-occur with geometry outliers (`near_err >= 1 px` or `len_err >= 10%`): 53/66 at 32 px, 28/30
at 64 px, 17/23 at 128 px. A wrong corner or wrong box misassigns the face colours, and the
block-mean colour error explodes (up to 256).

---

## 3. Worst failures (exact parameters)

**Silhouette**

| size | dims | yaw | pitch | sil | col | near_err | len_err | drawn |
|---|---|---|---|---|---|---|---|---|
| 64 | (8,37,10) | 78 | 80 | 0.9175 | 129.2 | **33.6 px** | 28.5% | 360 |
| 64 | (27,15,8) | 76 | 15 | 0.9306 | 8.7 | 0.58 | 12.9% | 270 |
| 32 | (8,8,32) | 54 | 77 | 0.9441 | 30.7 | 1.71 | **57.3%** | 139 |
| 128 | (14,11,11) | 77 | 34 | 0.9375 | 12.7 | 1.06 | 7.6% | 214 |
| 64 | (53,11,10) | 76 | 54 | 0.9509 | 4.2 | 0.33 | 9.0% | 608 |

The 64 px (8,37,10) case is the worst fit overall: the near corner lands 33 px away — a completely
different box. The (27,15,8) and (53,11,10) cases have *good* geometry but still miss on silhouette:
thin box + extreme yaw (+ low pitch) → the side faces are 1–2 px slivers and quantisation alone
costs ~5–7% of the gate cells.

**Colour (gate failures with col > 90; silhouette mostly fine)**

| size | dims | yaw | pitch | col | sil | near_err | note |
|---|---|---|---|---|---|---|---|
| 32 | (21,13,22) | 11 | 64 | 256.4 | 0.9747 | 9.3 px | wrong corner |
| 32 | (18,16,8) | 14 | 45 | 194.0 | 0.9788 | — | |
| 64 | (10,50,28) | 67 | 61 | 206.0 | 0.9424 | 6.9 px | |
| 64 | (54,9,22) | 30 | 69 | 195.2 | 0.9733 | — | |
| 128 | (25,26,9) | 71 | 37 | 202.6 | 0.9750 | — | |
| 128 | (43,8,54) | 10 | 56 | 101.9 | **1.0000** | 5.8 px | **perfect silhouette, wrong box** |

The last row is the dangerous class: silhouette is flawless, geometry is 5.8 px off with 44% edge
error, and only the colour channel catches it (col 101.9 > 90 → gate fails, but only because of
colour). Any polish that optimises silhouette alone would walk straight into this.

---

## 4. Build refusals (41 of 600 cases, 6.8%)

- 38× `part p: crate needs a box drawn in 3/4 view (no six-sided outline with three faces meeting
  at a corner fits it)`.
- 3× `parts do not touch in depth (check shift)` — 32 px (8,18,9) yaw=16 pitch=78; 32 px (12,28,9)
  yaw=50 pitch=46; 64 px (33,22,12) yaw=47 pitch=51. (For a single-crate recipe this looks like a
  degenerate-depth false positive worth a look.)
- Where: 30/41 have a min dimension ≤ 12 px; 24/41 have pitch ≥ 63° (top-down compresses the side
  faces until the outline loses a corner); a smaller cluster sits at pitch ≤ 15° with thin dims
  (e.g. (39,10,13) yaw=66 pitch=10, (24,21,8) yaw=76 pitch=12). High yaw (≥ 63°) appears in 14.

---

## 5. Patterns

1. **Thin boxes dominate everything.** Bar pass rate by minimum dimension: dims 8–12 → 53% / 54% /
   56% (32/64/128 px); 13–20 → 77% / 76% / 91%; 21+ → — / 88% / **97%**. At 128 px, thick boxes
   are essentially perfect; the fit's weakness is sliver faces, not canvas size.
2. **The 32 px population is biased small.** 96% of random 8–64 draws are rejected because the
   hexagon does not fit a 32 px canvas; no 32 px case has a min dim ≥ 21. The 32 px bar rate is
   therefore a *small-box* rate, and is not directly comparable to 128 px.
3. **High pitch is the hardest pose at ≤ 64 px.** Bar rate by pitch bucket: 32 px → [10,20): 0.69,
   [20,40): 0.82, [40,60): 0.51, [60,80): **0.41**; 64 px → 0.83 / 0.82 / 0.66 / **0.60**; 128 px
   is flat (0.90 / 0.81 / 0.85 / 0.88). Top-down views compress the side faces; the area objective
   is then dominated by the top face.
4. **Low yaw is second-worst at small sizes.** Yaw [10,20) → 0.47 (32 px), 0.48 (64 px), 0.77
   (128 px), vs 0.63–0.95 in the mid buckets (64 px peaks at 0.90 for yaw [40,60)). The depth face
   becomes a near-vertical sliver.
5. **Colour failures track geometry failures.** ~80% of pure-colour bar failures have `near_err`
   or `len_err` outliers. The remaining good-geometry colour tail (13 cases at 32 px, col 24–51
   with sil ≥ 0.99) is sub-pixel boundary misalignment averaged over only ~16 blocks, amplified by
   pure R/G/B face colours — at 32 px the `col ≤ 20` bar is effectively a sub-pixel alignment test.
6. **Geometry outliers almost never pass the bar** (near_err > 1.5 px or len_err > 15%: 51 cases at
   32 px → 12 pass; 40 at 64 px → 7; 19 at 128 px → 9) — **but the silhouette channel alone often
   still scores ≥ 0.95**. Silhouette is blind to a wrong-but-similar-shaped box; colour catches
   some of it (11 gate failures are colour-driven with decent sil).
7. **Depth is the least-constrained direction.** `z_err` medians are tight (0.14 / 0.08 / 0.05) but
   the tail is fat (p90 0.58 / 0.50 / 0.18; max 3.1 / 5.7 / 1.8), worst on thin boxes.
8. **Drawn area, not canvas size, sets difficulty at 128 px:** drawn < 500 px → bar 22% (2/9);
   500–1500 → 76%; ≥ 1500 → **96%**. Pixel quantisation is the whole story at large canvases.

---

## 6. Suggestions for the parent's polish work

1. **The gate-metric polish (mismatch count, area tie-break) is aimed at exactly the right
   failure class.** ~75% of bar failures are colour/block mismatches rather than outline misses,
   where the area objective is nearly flat. Headroom if wrong-corner fits were fixed: bar could go
   from 106 → ~159 (32 px), 132 → ~182 (64 px), 165 → ~187 (128 px) — upper bounds assuming
   geometry outliers stop producing bar failures.
2. **Use the drawn face colours as a corner/pose signal.** Each face is drawn in a distinct pure
   colour (green/blue/red), and `cell_colour` is already read from the sprite (stage0.rs:1129).
   A candidate fit whose face regions land on drawn pixels *of that face's colour* is disambiguated
   even when the geometry ties — this directly attacks the wrong-corner class (near_err up to
   33.6 px, col up to 256). Cheaper than more geometry search: score the 2–3 existing candidates
   by colour-region agreement.
3. **Build refusals on thin faces (38/41 are the six-corner outline test).** At pitch ≥ 63° or
   extreme yaw with a ≤ 12 px dimension, a face collapses to a sliver and the outline loses a
   corner. Consider tolerating a 5-corner outline when the missing corner is within ~1 px of an
   existing edge/vertex, or fitting the 5 visible corners and solving the 6th from the box
   constraint. These are legitimate drawings the game will produce; today they are hard errors.
4. **Check the `parts do not touch in depth` path for single-crate recipes** (3 refusals, all thin
   boxes at medium/high pitch) — possibly a degenerate-depth false positive.
5. **Low-yaw slivers (yaw < 20°):** the depth face is 1–2 px wide at 32/64 px. Seeding the fit from
   the outline's dominant edge directions (or adding a yaw prior from edge slopes) would cover the
   0.47–0.48 bucket without touching the mid-yaw behaviour that already works.
6. **Do not let the polish optimise silhouette alone.** The 128 px (43,8,54) yaw=10 pitch=56 case
   scores sil 1.0000 with a 5.8 px wrong corner; only colour catches it. Keep colour in the
   objective (the planned mismatch count does).
7. **32 px `col ≤ 20` is a sub-pixel alignment bar.** If after the polish some good-geometry 32 px
   cases still sit at col 24–51, that is boundary-block mixing over ~16 blocks, not a fit bug —
   the mismatch-count polish should push these down because face-boundary alignment is exactly
   what the gate sees. (The product gate at COL_MAX 90 already passes 87.5–95%.)
8. **Depth tail:** a depth term or aspect plausibility prior in the polish objective would address
   the `z_err` p90/max outliers (worst on thin boxes).

**Re-run after the polish:** `VXPROP=1 cargo test --release crate_props -- --nocapture --test-threads=3`
(~18 s), diff the `summary` lines against
`L:/tmp/voximesh/imp-prop/full-run-200.txt` (this branch's baseline capture; analysis scripts
`analyze.py` / `analyze2.py` / `analyze3.py` live next to it). The floors (70/88/110) should rise;
the interesting deltas are the thin-box + high-pitch + low-yaw buckets and the 41 build refusals
(each refusal fixed is +1 bar case if it then fits the bar).

---

## 7. Suite status on this branch (verified with `--no-fail-fast`)

`t.cmd` runs `cargo test --release -j 3` WITHOUT `--no-fail-fast`, and cargo stops at the first
failing target: the unit-test binary fails on the known
`crate_is_twelve_triangles_posed_as_drawn`, so **the cli/docs/golden binaries never run under
t.cmd** — pre-existing failures there stay invisible. With `--no-fail-fast` (verified 2026-12-16,
`L:/tmp/voximesh/imp-prop/full-suite-nff.txt`):

| target | result |
|---|---|
| unittests src/main.rs | 209 passed, **1 failed** (known, parent's), 1 ignored |
| tests/cli.rs | 73 passed, 0 failed |
| tests/crate_props.rs (new) | 187 passed, **1 failed** (the known one, duplicated by the `#[path]` includes), 1 ignored + the 3 harness tests green |
| tests/docs.rs | 1 passed, **1 failed**: `readme_lists_every_option` |
| tests/golden.rs | 2 passed, **1 failed**: `golden_flat` |

The two non-known failures are **pre-existing at f45274b and unrelated to this harness** (neither
test reads any file this branch adds; `src/` is untouched):

1. `readme_lists_every_option` (tests/docs.rs:53): `--texture-square` is in `src/main.rs` USAGE
   (added by 7c5f460) but has never been in README.md (`git log -S "texture-square" -- README.md`
   is empty; the docs test predates 7c5f460, so it passed when written and broke when the option
   landed). Fix = one README table row + usage line — the parent's call, README is out of this
   branch's scope.
2. `golden_flat` (tests/golden.rs:236): the `040-crate` OBJ hash drifted — stored
   `0xb99de2c2e07f86ea` (set in e0910f3, never updated) vs current `0xa769172e33580b89`, stable
   across runs. All other fields match (426 tris, pieces/bodies/tries, sil 1.000, colour 1.750),
   so it is a byte-level OBJ change, not a behaviour change. Crate-output code changed since the
   golden was set: d502478/25a6689 (imp-d: recipe shape crate), 0194dde (decimator sliver fix),
   0342637 (imp-c merge), f45274b (the parent's gate/fit wip — crate_fit moves the mesh). Which
   commit is responsible needs a bisect; updating the golden is the parent's call (it is an
   existing test file, and "which output is right" is a judgement the brief reserves).

Neither failure is fixable from this branch under the hard rules (no edits to existing test
files; README out of scope), so both are reported here instead.

## 8. Decisions log (user asleep; documented per brief)

- **Floors 70/88/110** ≈ two-thirds of observed bar counts (106/132/165): passes now, survives
  polish improvements, trips on batch regressions. Chosen after seeing the data, per brief.
- **`col ≤ 20` in the bar** matches the 80 px unit-test criterion; the product gate constants
  (0.95/90) are reported separately per the brief's dual requirement.
- **Yaw/pitch range [10, 80):** at 0/90 a face vanishes and the silhouette is not a hexagon — the
  crate drawing contract does not apply there, so testing it would measure the wrong thing.
- **1 px canvas margin:** pixel centres outside the canvas are not drawn; a clipped box is not a
  recoverable drawing. Generator rejects over-size draws instead of testing unrecoverable inputs.
- **200 cases/size** (brief says ~200+): keeps the committed run at ~18 s with `--test-threads=3`
  and the per-case output reviewable; `VXPROP_N` allows larger exploration runs.
- **`#[path]` includes instead of a lib target:** no `src/lib.rs` exists and `src/` edits are
  forbidden. The duplicate-test side effect is documented in the file header and here.
- **Analysis scratch** (captures + python) lives in `L:/tmp/voximesh/imp-prop/` per the brief
  (scratch off C:, off-repo); the repo gains exactly two files: `tests/crate_props.rs`, `NOTES.md`.

## 9. imp-fit report (session 4, 2026-12-16)

The agent ran out of context (131051/131072 tokens) after task A and the task-B diagnosis;
the parent took over and finished task B. Commits: `f464af8` scan test, `cd07b5b` task-A
revert (diagnostics kept), `ad56c91` corner fix, `81a9779` hot-loop gate.

### Task A — face-colour/purity tie-break: measured negative result, reverted

Implemented a purity tie-break (share of each face's sector pixels carrying its dominant
colour) and measured it on the harness's six replayed worst cases, then reverted:

- On the 64 px (8,37,10) worst case purity TIED exactly (both candidates all-red,
  wpur=0.817 — no signal to break the tie with).
- It inverted two already-correct variance decisions:
  32 px (21,13,22): near_err 9.28 -> 19.51; 64 px (54,9,22): near_err 7.16 -> 48.75.

Conclusion: keep the colour-variance ranking. Corner ambiguity is not resolvable by colour
purity because the worst-case candidates are mono-coloured. The purity fields (wpur/fpur/
modes/sect_px/sect_bg) stay as VXDBG-only diagnostics; `81a9779` keeps the sector test and
histogram out of the hot loop (they ran unconditionally, only the printing was gated).

Brief corrections found along the way: the brief said "rank by drawn area" but the source
ranks by colour variance (source authoritative); the brief said 41 refusals, measured 42
at HEAD (39 six-corner + 3 depth).

### Task B — thin-face corner refusals: diagnosed and fixed

Diagnosis (scan test `crate_fit_dbg_refusals`, `f464af8`; reproduces the harness case
generation verbatim, MARGIN = 1.0, VXDBG-gated):

- All 39 six-corner refusals are candidate-loop rejections: BOTH candidates fail the
  "corner not obtuse" test (156 lines over 78 candidate evaluations; zero coverage-gate
  rejections, zero "fewer than six corners").
- Dot bands: 88 lines in the margin band [-0.02, 0), 68 lines acute (0, +0.089].
- Root cause: the depth equation d_i.d_j + z_i z_j = 0 keeps a real solution with all
  z > 0 when the three pairwise dots are all negative OR two positive and one negative
  (an extreme pose or thin face turns one projected angle sharp while the drawing is
  still a true box). The old all-obtuse test with its -0.02 margin refused both kinds.

Fix (`ad56c91`): sign-pattern criterion — accept pos == 0 or pos == 2 positive dots,
with no dot within 1e-9 of zero (degenerate: the depth equation has no solution).

Measured (VXPROP=1, 200 cases/size, vs baseline `0835375`):

| metric | 32 px | 64 px | 128 px |
|---|---|---|---|
| bar passes | 106 -> 107 | 139 -> 142 | 169 -> 172 |
| gate passes | 175 -> 184 | 177 -> 183 | 190 -> 194 |
| built | 182 -> 191 | 183 -> 191 | 193 -> 198 |
| crate_fit refusals (scan, total 39 -> 16) | 16 -> 7 | 16 -> 7 | 7 -> 2 |

Every one of the 26 newly built cases passes the game gate; 7 pass the stricter bar.
Zero regressions at any size; floors 95/125/150 hold. Full suite green
(212 unit + 73 cli + 190 crate_props-target + 2 docs + 3 golden).

### Remaining work (morning)

1. Sliver-case corner refusals: the sign criterion (`ad56c91`) was tightened back to
   `pos == 0` by `48e9842` (pos == 2 corners inflate a depth ~3x; the `zmax` guard catches the
   near-perpendicular blowups). The `pos == 1` slivers are recovered by steering the outline,
   not the dot (`d08d11b`, then the beam-search repair `84b4d11`): a one-shot best-coverage
   nudge first, then a width-4 beam search over the polish's moves descending on a defect
   (minority-sign turn mass plus positive-dot excess, with a degenerate-dot penalty) within a
   coverage budget of the polished fit. Harness `crate_fit` refusals fell 13 -> 2; the two left
   are the non-convex [11,26,13] and the degenerate-depth [41,18,12]. Regression test:
   `crate_fit_recovers_sliver_corner`.
2. Task C — depth false positives ("parts do not touch in depth (check shift)", 3 cases at
   32/64 px): investigated, left as is. The check is `components(&so) != 1` for `Pieces::One`
   recipes and `components` counts 6-connected (face-adjacent) voxels; a thin high-pitch cuboid
   voxelized by centre sampling can touch only diagonally, splitting a geometrically single
   solid. Diagonal-only contact is not a solid connection, so the check stands.
3. Real-art verification done (2026-12-19): `132-box` converts with the crate + `front: "right"`
   recipe (12/12 tris, sil 0.975, col 42; the no-hint control turns the tall face forward, so the
   hint demonstrably drives orientation), and the full 162-sprite `newart-2x` batch through the
   UI proto's worker (`--batch-test`, fresh binary) came back 162/162 with report + mesh.

## 10. imp-tex report (session 3/4, merged as `773d436`)

Full agent report: `X:\voximesh-wt\imp-tex\NOTES.md` (untracked). Condensed:

Feature (`fc9b2d7`, parent `f45274b`): opt-in crate textures — `--crate-texture` (CLI) /
`"crate_texture": true` (recipe, TOP_KEYS 16). Without it, every output is byte-identical.
`CrateUV` (`src/texture.rs`) maps a written position + face normal back to the crate's
drawn frame (near corner + 3 edges, imaged through `to_vox` and the `stand_up` turn):
face pair from the normal (max |dot|), position from the orthogonal edge projections.
A visible face samples its own sector of the drawn hexagon; a hidden face reuses the
visible face's sector with sj mirrored (reads the same from outside either face of the
pair; mirror edge j = min(others(a)), deterministic). Crate faces always take the
atlas's front (left) half. `convert::stand_up_turn` recomputes the turn from the crate
alone — `stand_up` itself untouched (byte-identical guarantee). Also: `--texture-square`
added to OPTIONS (missing since imp-e; a forgotten value after it went uncaught).

Design decisions worth keeping: the 6-face mapping inverts the pipeline by orthogonal
edge projections; the hidden-face mirror choice is argued in the worktree report and
pinned by a unit test; the stand_up-turn duplication is deliberate (agrees to ~1e-15,
not bit-exact — the bounds it centres on are the eight corners' vs the mesh's).

Bugs found and fixed while implementing: (1) `CrateUV::new` turned `near` but left
`edge[a]` un-turned; (2) the mapping unit test used a probe point valid only for pair 0;
(3) the CLI recipe-key test put `crate_texture` inside the part object (it is a
top-level key; the parser rejects unknown part keys).

Test status on `fc9b2d7`: bin 211 ok + the then-known pre-polish crate failure (fixed
on the imp-g line since); cli 74 (new `crate_texture_flag`: gate ok, UVs all in the
front atlas half, geometry identical to flat, byte-identical re-run, recipe-key run
produces identical UVs + PNG bytes); docs 2; golden `040-crate` failed identically on
clean `f45274b` (stale table — re-pinned on the imp-g line in `cde3976`).

Merge into imp-g (`773d436`): conflicts in README + main.rs usage/options docs (both
branches had documented `--texture-square`); took imp-tex's wording + the new
`--crate-texture` lines. Suite on the merge: 214 unit + 74 cli + 191 crate_props-target
+ 2 docs + 3 golden, 0 failures; harness unchanged (feature off by default).

Open items from the agent's report, dispositioned: golden staleness — resolved (`cde3976`);
PLANK/DIAMOND debug prints — removed (`5940f1f`). Still open: nobody has eyeballed a
textured crate (no viewer overnight) — worth a look at 040-crate with `--crate-texture`
and a texture sheet; mixed/odd cases untested (several crates in one solid — first match
wins; `--crate-texture` + `--texture-square` combined; crate row with other parts).

## 11. imp-perf report (session 4, merged as `d556216`)

Goal: ~20% faster. Agent ran in `X:/voximesh-wt/imp-perf` off `f45274b`; six commits,
all output-identical by construction and by measurement:

- `6379b02` VXPERF instrumentation (`src/perf.rs`, env-gated, zero cost when off).
- `2390cae` decimate: six output-identical optimisations (collapse-loop restructuring;
  counters identical after each change: dec-best-n 144,256 / dec-valid-n 269,608).
- `3f5da94` dc: mixed-flag flood + symmetric covariance eigen-solve.
- `60be9ee` stage0: bbox pre-filter + sorted claim buckets.
- `d568674` dc normal flood in parallel (chunked, disjoint output slots; spawn gate keeps
  small items serial; workers = 2 spawns + main = 3 per item — brief's "max 3 threads"
  read per-item; `--jobs` default unchanged).
- `9ae6ef1` stage0 smooth-owner column loop in parallel (same pattern).

Measured on the agent's branch vs a fresh `f45274b` base (interleaved medians of 15,
`--jobs 2`): A32 −22.4%, B128 −23.4%, C32tex −21.1%, D128tex −21.3%; serial B128 −18.1%.
All six workloads byte-identical; deterministic across `--jobs` 1/4/16.

Merge into imp-g (`d556216`): one conflict, `src/job.rs` stand-up block — imp-perf wrapped
it in a `perf!` timer, HEAD had added the crate-texture `crate_uv` block after it; kept
both (timer first). Follow-up `6cf36a0`: the crate_props harness `#[path]`-includes the
src modules, so `crate::perf!` needed the test crate's own `perf` module declared —
added. Post-merge suite: 214 unit + 74 cli + 191 crate_props + 2 docs + 3 golden, all
green; harness identical (bar 107/142/172, gate 184/183/194, built 191/191/198).

Parent re-verification on the merged binary (interleaved medians of 5, `--jobs 2`,
recipes confirmed identical between worktrees):
- A32 (p4 `in`, uwr32): output byte-identical; 959 → 781 ms median = −18.6%.
- B128 (p4 `in128`, uwr128): only 132-box differs, and it improved (sil 1.000 both,
  colour 7 → 6) — the imp-g crate-fit changes doing their intended work on real art;
  2019 → 1648 ms median = −18.4%.
So the merged build keeps ≈ −18–19% wall-clock while additionally running the improved
crate fit; the pure-perf round measured −21 to −23% with crate fit held constant.

Scaling curve for the controller (agent, B128-class): jobs=1 2106 / 2 1769 / 4 1041 /
8 779 / 16 727 ms (2.90× at 16). The largest remaining lever is the `--jobs` default,
left unchanged per the brief's thread cap — morning decision for the user.

Open items: VXPERF instrumentation merged (zero-cost when off; keep or strip before the
final merge to main is a morning call, same bucket as the VXDBG eprintln cleanup);
sliver-case refusals (pos==1 dots) still need sign-flip reconstruction; Task C single-
crate depth false positives untouched; the 16-row real-art batch remains approval-
blocked.

## 12. Morning items, 2026-12-16 (user-approved: batch run, texture eyeball, decisions)

### 12.1 The 16-row real-art batch — RUN, 8/8 ok

User consented (the former approval block is lifted). Merged imp-g binary,
`--batch list16.txt --recipes recipes/uwr --target uwr`, jobs 16 (the default):

    004-shortsword    56/56   sil 0.957  col 47   tries 2
    060-wooden-shield 80/80   sil 0.973  col 35   tries 1
    132-box          138/138  sil 1.000  col 42   tries 1
    183-popcorn       48/48   sil 1.000  col  0   tries 3
    198-pile-of-bones 272/272 sil 0.968  col 41   tries 4
    204-piece-of-wood 84/84   sil 0.958  col 14   tries 3
    298-campfire     176/176  sil 0.970  col 29   tries 2
    312-scroll        68/68   sil 0.952  col 47   tries 1

Every silhouette clears the game gate (0.95) and every colour count is far
under COL_MAX. The earlier failures were all upscaled-input artifacts; the
real 16 px originals convert cleanly through `recipes/uwr`. Output:
`L:\tmp\voximesh\imp-g\batch16\`.

### 12.2 Crate-texture visual check — done programmatically (no vision on the local model)

The local model serves without image input, so "eyeball" became a measured
audit plus an offline viewer page for the user's own eyes.

Inputs: golden `040-crate` replica (crate_box() redrawn pixel-exact + the
CRATE recipe) and real art `132-box.png` (recipes/uwr), both converted with
`--crate-texture`. Atlas outputs: 040 → 64x32 RGB, 132 → 32x16 RGB.

Per-face-direction UV audit (centroid sampling of the atlas per triangle,
faces classified by world normal):

- 132-box (real art): EVERY face-centroid colour is inside the source
  sprite's 12-colour opaque palette — zero off-palette samples. Faces carry
  real drawn pixels; +y/-y share one uv range (mirrored sector), +z/-z take
  separate bands, ±x thin strips (u width 0.03-0.04).
- 040-crate (replica): faces sample only the drawn lid (200,140,70) and body
  (160,100,45) colours. +y/-y identical uv range (mirror pair confirmed);
  ±x mirror around the sector centre (u 0.59 vs 0.91); +z band sits over the
  lid-strip region of the sector, as it should.
- FINDING (worth a ticket, not a blocker): the 040 replica's ±x side faces
  map to a CONSTANT u=0.906 column — a zero-width uv mapping, so the sides
  render as vertical stripes of one atlas column. 132's sides at least get
  thin real strips. Plausibly intentional (a flat front-view sprite has no
  drawn side content to map), but nobody decided it explicitly.

Viewer page (offline software rasteriser, no CDN, sprites beside renders,
3 views each: front iso / opposite side / underside):
`X:\showme\2026-12-16-crate-texture.html`. Scripts: scratch
`crate_tex_check.py`, `verify_crate_uv.py`, `build_crate_viewer.py`.

### 12.3 Decisions (user: "if it makes sense do it")

- VXDBG prints: KEEP, recorded decision. Env-gated (batch ran clean without
  VXDBG set), zero cost when off, and the remaining open items (13 sliver
  refusals at pos==1, Task C depth false positives) are diagnosed with
  exactly these lines; the crate_fit_dbg_refusals scan test parses them.
  Removal would be throwing away the tools the next round needs. Revisit
  only if a clean diff before the main merge is required.
- `--jobs` default: NO CHANGE. The default is already one thread per CPU
  capped at 16 (the batch report line reads "jobs 16"); the agent's scaling
  curve measured explicit values for comparison, the default already
  saturates this machine. The brief's 3-thread cap was per-item worker
  spawns, not the batch default.
- Gateway restart: DONE (separate process tree from the CLI session; the
  webapp build had been waiting since last night).
