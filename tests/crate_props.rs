//! Property tests for the crate fit: random boxes drawn on canvases of different sizes, fitted,
//! meshed through the crate recipe path (build -> convert -> uwr_mesh) and scored by the sprite
//! gate, exactly as the game sees them.
//!
//! The crate is binary-only (no lib target), so the modules under test are included here with
//! #[path]. A side effect: their own #[cfg(test)] tests are compiled into this test binary too,
//! so a bare `cargo test` runs them twice (and the known
//! crate_is_twelve_triangles_posed_as_drawn failure shows up twice until the parent's polish
//! lands). Filtered runs (`cargo test crate_props`) are unaffected.
//!
//! Determinism: cases come from a hand-rolled splitmix64 with fixed seeds; the pipeline itself
//! has no randomness and no threads. The aggregate bounds are loose on purpose - see NOTES.md
//! for the data behind them. VXPROP=1 prints per-case detail plus a summary; VXPROP_N overrides
//! the case count per size (exploration only; the committed default is fixed and asserts).

#![allow(dead_code, unused_imports)]

#[path = "../src/mesh.rs"]
mod mesh;
#[path = "../src/grid.rs"]
mod grid;
#[path = "../src/vox.rs"]
mod vox;
#[path = "../src/inflate.rs"]
mod inflate;
#[path = "../src/png.rs"]
mod png;
#[path = "../src/flat.rs"]
mod flat;
#[path = "../src/sprite.rs"]
mod sprite;
#[path = "../src/json.rs"]
mod json;
#[path = "../src/recipe.rs"]
mod recipe;
#[path = "../src/outline2d.rs"]
mod outline2d;
#[path = "../src/stage0.rs"]
mod stage0;
#[path = "../src/dc.rs"]
mod dc;
#[path = "../src/decimate.rs"]
mod decimate;
#[path = "../src/out_obj.rs"]
mod out_obj;
#[path = "../src/check.rs"]
mod check;
#[path = "../src/convert.rs"]
mod convert;
#[path = "../src/spritegate.rs"]
mod spritegate;
// the perf module is needed by the src modules above once they carry VXPERF timers
// (macro_export'd `perf!` resolves `$crate::perf::...` against THIS test crate's root)
#[path = "../src/perf.rs"]
mod perf;
#[path = "../tests/common/mod.rs"]
mod testutil;

use crate::convert::{convert, uwr_mesh};
use crate::recipe::parse_recipe;
use crate::spritegate::{gate, sprite_match, SpriteScore};
use crate::stage0::{build, test_crate_drawing};

/// splitmix64: a seeded PRNG, std-only (this project never takes a crates.io dependency).
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed ^ 0xA555_5555_5555_5555)
    }
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    /// Integer in [lo, hi] (inclusive).
    fn int(&mut self, lo: i64, hi: i64) -> i64 {
        let span = (hi - lo + 1) as u64;
        lo + (self.next() % span) as i64
    }
    /// f64 in [lo, hi).
    fn float(&mut self, lo: f64, hi: f64) -> f64 {
        lo + (hi - lo) * (self.next() as f64 / (u64::MAX as f64))
    }
}

const CASES: usize = 200;
/// Box dimensions in pixels per axis. The drawn hexagon must fit the canvas: a box too big for
/// its canvas gets clipped by the canvas edge and is no longer a recoverable drawing, so the
/// generator rejects those (the rejection rate per size is itself a finding).
const DIM_LO: i64 = 8;
const DIM_HI: i64 = 64;
/// Poses: at yaw or pitch 0/90 a face vanishes and the silhouette stops being a hexagon (the
/// drawing then has fewer than six corners by construction), so the range stays strictly inside.
const YAW_LO: f64 = 10.0;
const YAW_HI: f64 = 80.0;
const PITCH_LO: f64 = 10.0;
const PITCH_HI: f64 = 80.0;
/// Keep the drawn hexagon this far from the canvas edge: pixels whose centre lies outside are
/// not drawn, so a clipped box is not a recoverable drawing.
const MARGIN: f64 = 1.0;
/// The 80 px crate test's bar (src/convert.rs): silhouette >= 0.97 with colour <= 20.
const BAR: f64 = 0.97;
const COL_BAR: f64 = 20.0;

#[derive(Clone, Copy)]
struct Params {
    size: usize,
    dims: [f64; 3],
    yaw: f64,
    pitch: f64,
    near: [f64; 2],
}

/// The three drawn edges in screen coordinates (x right, y up): the same formula
/// stage0::test_crate_drawing draws with.
fn edges2d(dims: [f64; 3], yaw: f64, pitch: f64) -> [[f64; 2]; 3] {
    let (th, ph) = (yaw.to_radians(), pitch.to_radians());
    [
        [dims[0] * th.cos(), dims[0] * th.sin() * ph.sin()],
        [-dims[1] * th.sin(), dims[1] * th.cos() * ph.sin()],
        [0.0, -dims[2] * ph.cos()],
    ]
}

/// Bounding box of the eight box corners relative to the near corner.
fn extent(dims: [f64; 3], yaw: f64, pitch: f64) -> ([f64; 2], [f64; 2]) {
    let e = edges2d(dims, yaw, pitch);
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for a in 0..2 {
        for b in 0..2 {
            for c in 0..2 {
                let p = [
                    a as f64 * e[0][0] + b as f64 * e[1][0] + c as f64 * e[2][0],
                    a as f64 * e[0][1] + b as f64 * e[1][1] + c as f64 * e[2][1],
                ];
                for k in 0..2 {
                    lo[k] = lo[k].min(p[k]);
                    hi[k] = hi[k].max(p[k]);
                }
            }
        }
    }
    (lo, hi)
}

struct Gen {
    cases: Vec<Params>,
    rejected: usize,
}

/// Deterministic case generation: uniform dims and pose, rejection when the hexagon does not fit
/// the canvas, then the near corner uniform inside the range that keeps the drawing inside the
/// margin. The loop cannot run forever: an 8 px box at 10 degrees always fits every canvas.
fn gen(size: usize, n: usize, seed: u64) -> Gen {
    let mut rng = Rng::new(seed);
    let mut cases = Vec::new();
    let mut rejected = 0;
    let room = size as f64 - 2.0 * MARGIN;
    for _ in 0..n * 60 {
        if cases.len() == n {
            break;
        }
        let dims = [
            rng.int(DIM_LO, DIM_HI) as f64,
            rng.int(DIM_LO, DIM_HI) as f64,
            rng.int(DIM_LO, DIM_HI) as f64,
        ];
        let yaw = rng.float(YAW_LO, YAW_HI);
        let pitch = rng.float(PITCH_LO, PITCH_HI);
        let (lo, hi) = extent(dims, yaw, pitch);
        if hi[0] - lo[0] > room || hi[1] - lo[1] > room {
            rejected += 1;
            continue;
        }
        let near = [
            rng.float(MARGIN - lo[0], size as f64 - MARGIN - hi[0]),
            rng.float(MARGIN - lo[1], size as f64 - MARGIN - hi[1]),
        ];
        cases.push(Params { size, dims, yaw, pitch, near });
    }
    assert_eq!(cases.len(), n, "canvas {size} px cannot hold {n} boxes with dims {DIM_LO}..={DIM_HI}");
    Gen { cases, rejected }
}

struct Outcome {
    p: Params,
    /// Drawn (non-transparent) pixels of the sprite.
    drawn: usize,
    /// Build error, if the fit refused the drawing.
    err: Option<String>,
    sil: f64,
    col: f64,
    /// Distance of the fitted near corner from the true one, in px.
    near_err: f64,
    /// Largest relative error among the three edge lengths (sorted; sign-free).
    len_err: f64,
    /// Largest relative error among the three edge z components (sorted; sign-free).
    z_err: f64,
}

fn len3(e: [f64; 3]) -> f64 {
    (e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt()
}

/// One case end to end: draw, fit, convert, gate, and compare the fit's geometry with the truth
/// the drawing was made from.
fn run(p: &Params) -> Outcome {
    let (s, true_near, true_e) = test_crate_drawing(p.size, p.dims, p.yaw, p.pitch, (p.near[0], p.near[1]));
    let drawn = s.px.iter().filter(|c| c[3] != 0).count();
    let mut o = Outcome {
        p: *p,
        drawn,
        err: None,
        sil: f64::NAN,
        col: f64::NAN,
        near_err: f64::NAN,
        len_err: f64::NAN,
        z_err: f64::NAN,
    };
    let r = parse_recipe(
        r#"{"voximesh_recipe":1,"scale":1,"parts":[{"name":"p","rest":true,"recipe":"crate"}]}"#,
    )
    .expect("the crate recipe parses");
    let so = match build(&s, &r) {
        Ok(so) => so,
        Err(e) => {
            o.err = Some(e);
            return o;
        }
    };
    let [cr] = so.crates.as_slice() else {
        o.err = Some(format!("expected one crate in the solid, got {}", so.crates.len()));
        return o;
    };
    // geometry against the truth the drawing was made from
    let fit_near = [cr.near[0], cr.near[1]];
    o.near_err = (((fit_near[0] - true_near.0).powi(2)) + ((fit_near[1] - true_near.1).powi(2))).sqrt();
    let mut fl = [len3(cr.edge[0]), len3(cr.edge[1]), len3(cr.edge[2])];
    let mut tl = [len3(true_e[0]), len3(true_e[1]), len3(true_e[2])];
    fl.sort_by(f64::total_cmp);
    tl.sort_by(f64::total_cmp);
    o.len_err = [0, 1, 2]
        .map(|i| ((fl[i] - tl[i]) / tl[i]).abs())
        .into_iter()
        .fold(0.0, f64::max);
    let mut fz = [cr.edge[0][2], cr.edge[1][2], cr.edge[2][2]].map(f64::abs);
    let mut tz = [true_e[0][2], true_e[1][2], true_e[2][2]].map(f64::abs);
    fz.sort_by(f64::total_cmp);
    tz.sort_by(f64::total_cmp);
    o.z_err = [0, 1, 2]
        .map(|i| ((fz[i] - tz[i]) / tz[i]).abs())
        .into_iter()
        .fold(0.0, f64::max);
    // the pipeline the game sees
    let c = convert(&so, &r, 4096);
    let mesh = uwr_mesh(&c, &so);
    let score = sprite_match(&mesh, &s);
    o.sil = score.silhouette;
    o.col = score.colour;
    o
}

fn pct(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return f64::NAN;
    }
    sorted[(((sorted.len() - 1) as f64) * q).round() as usize]
}

/// Runs one size's cases. `floor` is the committed minimum number of cases that must pass the
/// 0.97 bar (calibrated on the pre-polish fit with margin; see NOTES.md). With VXPROP_N set the
/// run is exploration only: it prints everything and asserts nothing.
fn props(size: usize, seed: u64, floor: usize) {
    let explore = std::env::var("VXPROP_N").ok().and_then(|v| v.parse::<usize>().ok());
    let n = explore.unwrap_or(CASES);
    let detail = std::env::var_os("VXPROP").is_some() || explore.is_some();
    let gen = gen(size, n, seed);
    let outs: Vec<Outcome> = gen.cases.iter().map(run).collect();

    let mut built: Vec<&Outcome> = Vec::new();
    let mut bar = 0usize;
    let mut gate_ok = 0usize;
    let mut errs: Vec<String> = Vec::new();
    for o in &outs {
        match &o.err {
            Some(e) => errs.push(e.clone()),
            None => {
                built.push(o);
                if o.sil >= BAR && o.col <= COL_BAR {
                    bar += 1;
                }
                if gate(&SpriteScore { silhouette: o.sil, colour: o.col }).is_ok() {
                    gate_ok += 1;
                }
            }
        }
    }

    if detail {
        for o in &outs {
            let (b, g) = match &o.err {
                Some(e) => (format!("err|{}", e.replace(char::is_numeric, "#")), String::new()),
                None => (
                    "ok".to_string(),
                    format!(
                        "bar={} gate={}",
                        usize::from(o.sil >= BAR && o.col <= COL_BAR),
                        usize::from(gate(&SpriteScore { silhouette: o.sil, colour: o.col }).is_ok())
                    ),
                ),
            };
            let f = |v: f64| if v.is_nan() { "nan".to_string() } else { format!("{v:.4}") };
            println!(
                "case size={} dims={:.0},{:.0},{:.0} yaw={:.1} pitch={:.1} near={:.2},{:.2} drawn={} build={} sil={} col={} near_err={} len_err={} z_err={} {}",
                o.p.size, o.p.dims[0], o.p.dims[1], o.p.dims[2], o.p.yaw, o.p.pitch, o.p.near[0],
                o.p.near[1], o.drawn, b, f(o.sil), f(o.col), f(o.near_err), f(o.len_err), f(o.z_err), g
            );
        }
        let mut sils: Vec<f64> = built.iter().map(|o| o.sil).collect();
        sils.sort_by(f64::total_cmp);
        let mut cols: Vec<f64> = built.iter().map(|o| o.col).collect();
        cols.sort_by(f64::total_cmp);
        println!(
            "summary size={} cases={} rejected={} built={} bar={} gate={} sil_min={} sil_p5={} sil_p25={} sil_med={} sil_p75={} sil_p95={} sil_max={} col_med={} col_max={}",
            size,
            outs.len(),
            gen.rejected,
            built.len(),
            bar,
            gate_ok,
            pct(&sils, 0.0),
            pct(&sils, 0.05),
            pct(&sils, 0.25),
            pct(&sils, 0.5),
            pct(&sils, 0.75),
            pct(&sils, 0.95),
            pct(&sils, 1.0),
            pct(&cols, 0.5),
            pct(&cols, 1.0),
        );
        built.sort_by(|a, b| a.sil.total_cmp(&b.sil));
        for o in built.iter().take(10) {
            println!(
                "worst size={} dims={:.0},{:.0},{:.0} yaw={:.1} pitch={:.1} near={:.2},{:.2} drawn={} sil={:.4} col={:.2} near_err={:.3} len_err={:.4} z_err={:.4}",
                o.p.size, o.p.dims[0], o.p.dims[1], o.p.dims[2], o.p.yaw, o.p.pitch, o.p.near[0],
                o.p.near[1], o.drawn, o.sil, o.col, o.near_err, o.len_err, o.z_err
            );
        }
        errs.sort();
        errs.dedup();
        for e in &errs {
            println!("build_error|{}|{}", e, errs.iter().filter(|x| *x == e).count());
        }
    }

    if explore.is_none() {
        // Loose aggregate bounds, fixed seeds: the fit must keep passing the bar on at least
        // this many cases per canvas. (Exploration mode with VXPROP_N asserts nothing.)
        assert!(
            bar >= floor,
            "size {size} px: only {bar} of {} fitted cases reached the {BAR} bar (floor {floor})",
            built.len()
        );
    }
}

#[test]
fn crate_props_32_px() {
    props(32, 0xC0FF_EE00_0000_0032, FLOOR_32);
}

#[test]
fn crate_props_64_px() {
    props(64, 0xC0FF_EE00_0000_0064, FLOOR_64);
}

#[test]
fn crate_props_128_px() {
    props(128, 0xC0FF_EE00_0000_0128, FLOOR_128);
}

/// Regression for the 32 px drawing of a 41x18x12 box at yaw 79.3 / pitch 14.6 (near corner
/// 20.59, 16.20): two outline edges came out nearly perpendicular, the depth solve divides by
/// their dot product, and the near-zero denominator blew one depth up to ~4364 px on a 32 px
/// canvas - len_err > 100 - yet the fabricated solid still passed the sprite gate on silhouette.
/// The fit must now either refuse the drawing or produce sane geometry; this case is refused by
/// the depth bound (|z| > 8 * canvas rejects the degenerate corner solve). Legitimate fits in
/// these suites top out near len_err 0.93, so the sanity bar below sits between the two classes.
#[test]
fn crate_fit_rejects_degenerate_corner_depth() {
    let gen = gen(32, CASES, 0xC0FF_EE00_0000_0032);
    let case = gen
        .cases
        .iter()
        .find(|c| {
            c.dims == [41.0, 18.0, 12.0]
                && (c.yaw - 79.3).abs() < 0.05
                && (c.pitch - 14.6).abs() < 0.05
        })
        .expect("the 32 px suite contains the degenerate-corner repro case");
    let o = run(case);
    if o.err.is_none() {
        assert!(
            o.len_err < 2.0 && o.z_err < 2.0,
            "repro case built with len_err {:.2} / z_err {:.2}: degenerate depths leaked through",
            o.len_err,
            o.z_err
        );
    }
}

// Calibrated on the polished fit (cde3976 + merge, 200 cases/size, seeds above). Observed bar
// passes (silhouette >= 0.97 and colour <= 20): 32 px = 106, 64 px = 139, 128 px = 169. The
// pre-polish fit (f45274b) gave 106 / 132 / 165: the gate-cell polish lifts 64 and 128 px and
// leaves 32 px alone (sprites up to 32 px skip it). The floors sit at roughly nine-tenths of the
// observed counts: a loose regression guard that locks in the polish and still trips if a change
// regresses a whole batch. See NOTES.md for the full distribution and the worst cases.
const FLOOR_32: usize = 95;
const FLOOR_64: usize = 125;
const FLOOR_128: usize = 150;
