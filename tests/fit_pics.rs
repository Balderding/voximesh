//! Visual evidence for the degenerate-corner-depth fix in the crate fit (commit 48e9842).
//!
//! Set VXPICS=1 and run this test to render the story as PNGs into fitfix_pics/ at the repo
//! root: the repro drawing, the garbage needle the pre-fix solver produced, the shadow that
//! let the sprite gate pass it, the true box, and one good case from the 32 px suite end to
//! end. Without VXPICS the test does nothing, so a bare `cargo test` stays quiet.
//!
//! Same #[path] module inclusion as crate_props.rs (the crate is binary-only; the src modules'
//! own #[cfg(test)] tests are compiled into this binary as a side effect, so keep runs
//! filtered: `cargo test --test fit_pics`).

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
#[path = "../src/perf.rs"]
mod perf;
#[path = "../tests/common/mod.rs"]
mod testutil;

use crate::convert::{convert, uwr_mesh};
use crate::png::png_encode_rgba;
use crate::recipe::parse_recipe;
use crate::sprite::Sprite;
use crate::spritegate::sprite_match;
use crate::stage0::{build, test_crate_drawing};

// ---------------------------------------------------------------------------
// Case generation: verbatim from tests/crate_props.rs (deterministic suite).
// ---------------------------------------------------------------------------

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
const DIM_LO: i64 = 8;
const DIM_HI: i64 = 64;
const YAW_LO: f64 = 10.0;
const YAW_HI: f64 = 80.0;
const PITCH_LO: f64 = 10.0;
const PITCH_HI: f64 = 80.0;
const MARGIN: f64 = 1.0;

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
}

/// Deterministic case generation, verbatim from crate_props.rs.
fn gen(size: usize, n: usize, seed: u64) -> Gen {
    let mut rng = Rng::new(seed);
    let mut cases = Vec::new();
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
            continue;
        }
        let near = [
            rng.float(MARGIN - lo[0], size as f64 - MARGIN - hi[0]),
            rng.float(MARGIN - lo[1], size as f64 - MARGIN - hi[1]),
        ];
        cases.push(Params { size, dims, yaw, pitch, near });
    }
    assert_eq!(cases.len(), n, "canvas {size} px cannot hold {n} boxes");
    Gen { cases }
}

fn len3(e: [f64; 3]) -> f64 {
    (e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt()
}

struct Outcome {
    p: Params,
    drawn: usize,
    err: Option<String>,
    sil: f64,
    col: f64,
    near_err: f64,
    len_err: f64,
    z_err: f64,
}

/// One case end to end, verbatim from crate_props.rs.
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
    let c = convert(&so, &r, 4096);
    let mesh = uwr_mesh(&c, &so);
    let score = sprite_match(&mesh, &s);
    o.sil = score.silhouette;
    o.col = score.colour;
    o
}

// ---------------------------------------------------------------------------
// The garbage fit, transcribed from the pre-fix VXDBG dump (dbg32.txt).
// Outline: [(3.06,4.95), (20.95,4.95), (28.06,14.52), (28.06,27.01), (10.17,27.01), (3.06,17.45)]
// Winner:  cand near=(20.95,17.45) len=(12.50,11.92,17.89) z=(0.03,4364.20,0.03)
// The corner rule: ea=c1-c0, eb=c2-c1, ec=c3-c2, d = [-ec, eb, -ea]; depths from
// z_i^2 = (-d_i.d_j)(-d_i.d_k)/(d_j.d_k). Outline coords are rounded to 0.01 px by the dump,
// so the 2D directions carry that rounding and the depths are the solver's printed output.
// ---------------------------------------------------------------------------

const GARBAGE_NEAR: [f64; 3] = [20.95, 17.45, 0.0];
const GARBAGE_D: [[f64; 2]; 3] = [[0.0, -12.49], [7.11, 9.57], [-17.89, 0.0]];
const GARBAGE_Z: [f64; 3] = [0.03, 4364.20, 0.03];

fn garbage_edge(i: usize) -> [f64; 3] {
    [GARBAGE_D[i][0], GARBAGE_D[i][1], GARBAGE_Z[i]]
}

// ---------------------------------------------------------------------------
// Tiny raster helpers (all drawing happens on plain [u8;4] buffers).
// ---------------------------------------------------------------------------

type Raster = Vec<[u8; 4]>;

const BG: [u8; 4] = [24, 24, 28, 255];
const NEEDLE: [u8; 4] = [255, 92, 92, 255];
const TRUTH: [u8; 4] = [96, 255, 148, 255];
// The sprite faces are pure red/green/blue (stage0::test_crate_drawing), so the shadow hulls
// use magenta and cyan to stay distinct from them: magenta = fitted (needle) shadow,
// cyan = true-box shadow.
const HULL_RED: [u8; 4] = [255, 0, 255, 255];
const HULL_GREEN: [u8; 4] = [0, 255, 255, 255];

fn put(buf: &mut Raster, w: usize, h: usize, x: i64, y: i64, c: [u8; 4]) {
    if x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h {
        buf[y as usize * w + x as usize] = c;
    }
}

fn dot_block(buf: &mut Raster, w: usize, h: usize, x: i64, y: i64, t: i64, c: [u8; 4]) {
    for dy in 0..t {
        for dx in 0..t {
            put(buf, w, h, x + dx, y + dy, c);
        }
    }
}

fn line(buf: &mut Raster, w: usize, h: usize, x0: i64, y0: i64, x1: i64, y1: i64, t: i64, c: [u8; 4]) {
    let (mut x, mut y) = (x0, y0);
    let dx = (x1 - x0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let dy = -(y1 - y0).abs();
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    loop {
        dot_block(buf, w, h, x, y, t, c);
        if x == x1 && y == y1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x += sx;
        }
        if e2 <= dx {
            err += dx;
            y += sy;
        }
    }
}

/// The sprite upscaled by k with transparency shown as a checkerboard.
fn upscale(s: &Sprite, k: usize) -> Raster {
    let (a, b) = ([42u8, 42, 48, 255], [56u8, 56, 62, 255]);
    let w = s.w * k;
    let h = s.h * k;
    let mut buf = vec![BG; w * h];
    for y in 0..h {
        for x in 0..w {
            let px = s.px[(y / k) * s.w + x / k];
            buf[y * w + x] = if px[3] != 0 { px } else { if (x / 8 + y / 8) % 2 == 0 { a } else { b } };
        }
    }
    buf
}

/// Convex hull (monotone chain) of 2D points; vertex indices in CCW order, no repeats.
fn hull(pts: &[(f64, f64)]) -> Vec<usize> {
    let mut idx: Vec<usize> = (0..pts.len()).collect();
    idx.sort_by(|&a, &b| {
        pts[a]
            .0
            .partial_cmp(&pts[b].0)
            .unwrap()
            .then(pts[a].1.partial_cmp(&pts[b].1).unwrap())
    });
    let cross = |o: usize, a: usize, b: usize| {
        (pts[a].0 - pts[o].0) * (pts[b].1 - pts[o].1) - (pts[a].1 - pts[o].1) * (pts[b].0 - pts[o].0)
    };
    let mut lo: Vec<usize> = Vec::new();
    for &i in &idx {
        while lo.len() >= 2 && cross(lo[lo.len() - 2], lo[lo.len() - 1], i) <= 0.0 {
            lo.pop();
        }
        lo.push(i);
    }
    let mut up: Vec<usize> = Vec::new();
    for &i in idx.iter().rev() {
        while up.len() >= 2 && cross(up[up.len() - 2], up[up.len() - 1], i) <= 0.0 {
            up.pop();
        }
        up.push(i);
    }
    lo.pop();
    up.pop();
    lo.extend(up);
    lo
}

/// The eight corners of the box near + a*e0 + b*e1 + c*e2, a,b,c in {0,1}.
fn corners(near: [f64; 3], e: &[[f64; 3]; 3]) -> [[f64; 3]; 8] {
    std::array::from_fn(|m| {
        let mut p = near;
        for i in 0..3 {
            if m & (1 << i) != 0 {
                for k in 0..3 {
                    p[k] += e[i][k];
                }
            }
        }
        p
    })
}

/// Orthonormal screen basis for a camera looking along `view` (world up is +v = (0,1,0)).
fn basis(view: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let n = |v: [f64; 3]| {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        [v[0] / l, v[1] / l, v[2] / l]
    };
    let w = n(view);
    let up = [0.0, 1.0, 0.0];
    let r = n([up[1] * w[2] - up[2] * w[1], up[2] * w[0] - up[0] * w[2], up[0] * w[1] - up[1] * w[0]]);
    let u = [w[1] * r[2] - w[2] * r[1], w[2] * r[0] - w[0] * r[2], w[0] * r[1] - w[1] * r[0]];
    (r, u)
}

/// Wireframe of the eight corners (12 edges) projected along the basis, fitted and centred
/// into a w x h canvas with a margin.
fn wireframe(buf: &mut Raster, w: usize, h: usize, pts: &[[f64; 3]], r: [f64; 3], u: [f64; 3], t: i64, c: [u8; 4]) {
    let sp: Vec<(f64, f64)> = pts
        .iter()
        .map(|p| (p[0] * r[0] + p[1] * r[1] + p[2] * r[2], p[0] * u[0] + p[1] * u[1] + p[2] * u[2]))
        .collect();
    let (minx, maxx) = sp.iter().fold((f64::MAX, f64::MIN), |(a, b), &(x, _)| (a.min(x), b.max(x)));
    let (miny, maxy) = sp.iter().fold((f64::MAX, f64::MIN), |(a, b), &(_, y)| (a.min(y), b.max(y)));
    let m = 12.0f64;
    let scale = ((w as f64 - 2.0 * m) / (maxx - minx)).min(((h as f64 - 2.0 * m) / (maxy - miny)).max(1e-9));
    let ox = m + ((w as f64 - 2.0 * m) - (maxx - minx) * scale) / 2.0 - minx * scale;
    let oy = m + ((h as f64 - 2.0 * m) - (maxy - miny) * scale) / 2.0;
    let px = |i: usize| ((sp[i].0 * scale + ox).round() as i64, (h as f64 - (sp[i].1 * scale + oy)).round() as i64);
    for axis in 0..3 {
        for base in 0..4 {
            let other: Vec<usize> = [0, 1, 2].into_iter().filter(|&j| j != axis).collect();
            let lo = base & 1;
            let hi = (base >> 1) & 1;
            let a: usize = lo << axis | (hi << other[0]);
            let b = a | (1 << axis);
            let (x0, y0) = px(a);
            let (x1, y1) = px(b);
            line(buf, w, h, x0, y0, x1, y1, t, c);
        }
    }
}

/// Draw the convex hull of projected (u, v) box corners onto a k-times-upscaled sprite canvas.
fn hull_overlay(buf: &mut Raster, w: usize, h: usize, k: usize, near: [f64; 3], e: &[[f64; 3]; 3], t: i64, c: [u8; 4]) {
    let pts = corners(near, e);
    let uv: Vec<(f64, f64)> = pts.iter().map(|p| (p[0], p[1])).collect();
    let h_idx = hull(&uv);
    assert!(h_idx.len() == 6, "a zonogon of three non-parallel edges is a hexagon, got {}", h_idx.len());
    for e_i in 0..h_idx.len() {
        let a = uv[h_idx[e_i]];
        let b = uv[h_idx[(e_i + 1) % h_idx.len()]];
        line(
            buf,
            w,
            h,
            (a.0 * k as f64).round() as i64,
            (h as f64 - a.1 * k as f64).round() as i64,
            (b.0 * k as f64).round() as i64,
            (h as f64 - b.1 * k as f64).round() as i64,
            t,
            c,
        );
    }
}

fn write_png(dir: &std::path::Path, name: &str, buf: &[[u8; 4]], w: usize, h: usize) {
    let bytes = png_encode_rgba(w, h, buf);
    let path = dir.join(name);
    std::fs::write(&path, &bytes).expect("write png");
    println!("wrote {} ({}x{})", path.display(), w, h);
}

// ---------------------------------------------------------------------------

#[test]
fn fit_fix_pictures() {
    if std::env::var_os("VXPICS").is_none() {
        println!("set VXPICS=1 to render the crate-fit fix pictures into fitfix_pics/");
        return;
    }
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("fitfix_pics");
    std::fs::create_dir_all(&dir).expect("create fitfix_pics/");

    // -- the repro case, found exactly as the regression test finds it --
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
    let (sprite, true_near, true_e) =
        test_crate_drawing(case.size, case.dims, case.yaw, case.pitch, (case.near[0], case.near[1]));
    println!(
        "repro: dims={:?} yaw={:.1} pitch={:.1} true near=({:.2},{:.2})",
        case.dims, case.yaw, case.pitch, true_near.0, true_near.1
    );

    // -- sanity: the transcribed garbage geometry is self-consistent --
    for (i, j) in [(0, 1), (1, 2), (0, 2)] {
        let d = (0..2).map(|k| GARBAGE_D[i][k] * GARBAGE_D[j][k]).sum::<f64>();
        let perp = d + garbage_edge(i)[2] * garbage_edge(j)[2];
        assert!(
            perp.abs() < 0.15 * d.abs().max(1.0),
            "transcribed edges {i},{j} are not perpendicular: d.d' = {d:.2}, +zz = {perp:.2}"
        );
    }
    let d2 = |i: usize| (GARBAGE_D[i][0] * GARBAGE_D[i][0] + GARBAGE_D[i][1] * GARBAGE_D[i][1]).sqrt();
    assert!((d2(1) - 11.92).abs() < 0.02, "edge 1 length drifted from the dump");
    assert!(GARBAGE_Z[1] > 4000.0 && GARBAGE_Z[1] < 5000.0, "the needle depth drifted from the dump");
    println!(
        "garbage fit: near=({:.2},{:.2}) z=({:.2},{:.2},{:.2}) - edge 1 is {:.0} px deep on a 32 px canvas",
        GARBAGE_NEAR[0], GARBAGE_NEAR[1], GARBAGE_Z[0], GARBAGE_Z[1], GARBAGE_Z[2], GARBAGE_Z[1]
    );

    // -- the repro case must now be refused by the fixed fit --
    let o = run(case);
    assert!(o.err.is_some(), "the repro case built again: {:?}", o.err);
    println!("repro case after the fix: build refused - {}", o.err.as_ref().unwrap());

    // -- 1. the repro drawing, upscaled --
    let k = 10;
    let buf = upscale(&sprite, k);
    write_png(&dir, "1_repro_drawing.png", &buf, sprite.w * k, sprite.h * k);

    // -- 2. the needle in 3D, side view, with the true box at its base for scale --
    // Camera nearly along +u so the t axis (the needle, 4364 px) projects almost fully
    // horizontal; the cross-section and the true box (~40 px) stay visible at the root.
    let (r, u) = basis([0.95, 0.25, -0.18]);
    let needle_pts = corners(GARBAGE_NEAR, &[garbage_edge(0), garbage_edge(1), garbage_edge(2)]);
    let true_pts = corners([true_near.0, true_near.1, 0.0], &true_e);
    let all: Vec<[f64; 3]> = needle_pts.iter().chain(true_pts.iter()).cloned().collect();
    let (w2, h2) = (1400usize, 220usize);
    let mut buf = vec![BG; w2 * h2];
    // One shared projection for both boxes (wireframe() fits its own scale per call, which
    // would rescale the true box against the needle), so project manually: framing from the
    // combined extent, then each box's 12 edges.
    let sp_all: Vec<(f64, f64)> = all
        .iter()
        .map(|p| (p[0] * r[0] + p[1] * r[1] + p[2] * r[2], p[0] * u[0] + p[1] * u[1] + p[2] * u[2]))
        .collect();
    let (minx, maxx) = sp_all.iter().fold((f64::MAX, f64::MIN), |(a, b), &(x, _)| (a.min(x), b.max(x)));
    let (miny, maxy) = sp_all.iter().fold((f64::MAX, f64::MIN), |(a, b), &(_, y)| (a.min(y), b.max(y)));
    let m = 12.0f64;
    let scale = ((w2 as f64 - 2.0 * m) / (maxx - minx)).min(((h2 as f64 - 2.0 * m) / (maxy - miny)).max(1e-9));
    let ox = m + ((w2 as f64 - 2.0 * m) - (maxx - minx) * scale) / 2.0 - minx * scale;
    let oy = m + ((h2 as f64 - 2.0 * m) - (maxy - miny) * scale) / 2.0;
    let proj = |p: &[f64; 3]| -> (i64, i64) {
        (
            ((p[0] * r[0] + p[1] * r[1] + p[2] * r[2]) * scale + ox).round() as i64,
            (h2 as f64 - ((p[0] * u[0] + p[1] * u[1] + p[2] * u[2]) * scale + oy)).round() as i64,
        )
    };
    // needle wireframe, 1 px so the 4364 px sliver stays a hairline
    for axis in 0..3 {
        for base in 0..4 {
            let other: Vec<usize> = [0, 1, 2].into_iter().filter(|&j| j != axis).collect();
            let a: usize = (base & 1) << axis | (((base >> 1) & 1) << other[0]);
            let b = a | (1 << axis);
            let (x0, y0) = proj(&needle_pts[a]);
            let (x1, y1) = proj(&needle_pts[b]);
            line(&mut buf, w2, h2, x0, y0, x1, y1, 1, NEEDLE);
        }
    }
    // true box wireframe, 3 px: at needle scale the ~11 px box is a few px wide, so it needs
    // weight to be seen at all - which is exactly the point of the picture.
    for axis in 0..3 {
        for base in 0..4 {
            let other: Vec<usize> = [0, 1, 2].into_iter().filter(|&j| j != axis).collect();
            let a: usize = (base & 1) << axis | (((base >> 1) & 1) << other[0]);
            let b = a | (1 << axis);
            let (x0, y0) = proj(&true_pts[a]);
            let (x1, y1) = proj(&true_pts[b]);
            line(&mut buf, w2, h2, x0, y0, x1, y1, 3, TRUTH);
        }
    }
    write_png(&dir, "2_needle_3d.png", &buf, w2, h2);

    // -- 3. the gate view: fitted-needle shadow (red) vs true-box shadow (green) on the sprite --
    let mut buf = upscale(&sprite, k);
    let w3 = sprite.w * k;
    let h3 = sprite.h * k;
    hull_overlay(&mut buf, w3, h3, k, GARBAGE_NEAR, &[garbage_edge(0), garbage_edge(1), garbage_edge(2)], 4, HULL_RED);
    hull_overlay(&mut buf, w3, h3, k, [true_near.0, true_near.1, 0.0], &true_e, 2, HULL_GREEN);
    write_png(&dir, "3_needle_shadow.png", &buf, w3, h3);

    // -- 4. the true box in 3D, three-quarter view: sane depths (~39 / 3 / 3 px) --
    let (r4, u4) = basis([0.9, 0.6, 0.75]);
    let (w4, h4) = (420usize, 420usize);
    let mut buf = vec![BG; w4 * h4];
    wireframe(&mut buf, w4, h4, &true_pts, r4, u4, 2, TRUTH);
    write_png(&dir, "4_true_box_3d.png", &buf, w4, h4);
    println!(
        "true box depths (t components): {:.1} / {:.1} / {:.1} px",
        true_e[0][2], true_e[1][2], true_e[2][2]
    );

    // -- 5. a good case from the same 32 px suite, end to end --
    let good = gen
        .cases
        .iter()
        .map(run)
        .find(|o| o.err.is_none() && o.sil >= 0.99 && o.col <= 25.0)
        .expect("the 32 px suite contains a clean passing case");
    println!(
        "good case: dims={:?} yaw={:.1} pitch={:.1} near=({:.2},{:.2}) -> sil={:.4} col={:.1} len_err={:.3} z_err={:.3}",
        good.p.dims, good.p.yaw, good.p.pitch, good.p.near[0], good.p.near[1], good.sil, good.col, good.len_err, good.z_err
    );
    let (sprite5, near5, e5) =
        test_crate_drawing(good.p.size, good.p.dims, good.p.yaw, good.p.pitch, (good.p.near[0], good.p.near[1]));
    let w5 = sprite5.w * k;
    let h5 = sprite5.h * k;
    let mut buf = upscale(&sprite5, k);
    hull_overlay(&mut buf, w5, h5, k, [near5.0, near5.1, 0.0], &e5, 2, HULL_GREEN);
    write_png(&dir, "5_good_case.png", &buf, w5, h5);

    println!("done: 5 pictures in {}", dir.display());
}