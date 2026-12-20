//! Stage 0: a sprite plus a recipe become 3D voxels (slab, box, roll, blade, dome, ball, rim).

use crate::outline2d::{block_factor, edge_dist, inside, smooth_loops_k, soften_loops, Cells, Loop};
use crate::recipe::{assign, regions_of, Axis, ColourMode, PartSpec, Pieces, Recipe, Shape};
use crate::sprite::{RegionMap, Sprite};
use crate::vox::VoxModel;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Debug, Clone, PartialEq)]
pub struct Gradient {
    pub lo: [u8; 3],
    pub hi: [u8; 3],
    /// t = a + b*u + c*v over front units (u = px + 0.5, v = h_px - py - 0.5).
    pub plane: [f64; 3],
}

#[derive(Debug, Clone, PartialEq)]
pub struct PartInfo {
    pub name: String,
    pub colour: [u8; 3],
    pub gradient: Option<Gradient>,
}

pub struct Solid {
    pub w: usize,
    pub d: usize,
    pub h: usize,
    pub scale: usize,
    /// The sprite plane, `d / 2` (d is even).
    pub y_mid: f64,
    /// Index `x + w*(y + d*z)`; 0 empty, k = `parts[k-1]`.
    pub part: Vec<u16>,
    /// 0 empty, k = body k-1 (always 1 when pieces = one).
    pub body: Vec<u16>,
    pub parts: Vec<PartInfo>,
    pub bodies: usize,
    /// Per sprite pixel (row-major, row 0 top): part + 1 or 0.
    pub px_part: Vec<u16>,
    /// Per sprite pixel: in a region the recipe drops (not modelled, background for the gates).
    pub dropped: Vec<bool>,
    /// Per sprite pixel: left out of the sprite gate like a black pixel: `dropped`, plus the outline of a
    /// recipe `outline_dark` above 0 (with 0 this equals `dropped`).
    pub ignore: Vec<bool>,
    /// Per body (index = body - 1), `pieces: separate` only: front footprint in sprite pixels and
    /// the region ids in it (ascending). Empty for `pieces: one`.
    pub body_px: Vec<(usize, Vec<u16>)>,
    /// Built from smooth outlines (recipe `smooth`); `front_ok` then checks pixel majority.
    pub smooth: bool,
    /// Per front column `x + w*z`: the sprite pixel (index into `px_part`) whose part owns the
    /// column and whose colour it takes, or `u32::MAX` when the column is empty.
    pub col_px: Vec<u32>,
    /// Boxes rebuilt as true cuboids (recipe `crate`); their voxels are only a stand-in for the
    /// exact mesh `convert` writes.
    pub crates: Vec<Crate>,
    /// Recipe `soften`: above 0 the outlines were straightened over steps this long, so a pixel no
    /// longer keeps its majority and `front_ok` leaves the coverage check to the sprite gate.
    pub soften: f64,
}

/// A box drawn in 3/4 view, rebuilt as a true cuboid that is posed so the sprite camera sees the
/// drawing: its three visible faces project onto the drawn ones. Points are (u, v, t) in sprite
/// pixels: u right, v up, t = depth behind the sprite plane.
#[derive(Debug, Clone, PartialEq)]
pub struct Crate {
    /// Part (index + 1) of the two faces across edge i: the visible face not holding edge i, and
    /// the hidden face opposite to it.
    pub parts: [u16; 3],
    pub body: u16,
    /// The face pair drawn highest (the lid and the bottom).
    pub lid: usize,
    /// Explicit front face. Its opposite uses the plain side instead of duplicating hardware.
    pub front: Option<usize>,
    /// The corner nearest to the camera.
    pub near: [f64; 3],
    /// The three edges from `near`: at right angles to each other, every t above 0.
    pub edge: [[f64; 3]; 3],
    /// Colour cells along each edge (1 = one colour per face).
    pub cells: [usize; 3],
    /// Per face pair a: the colours of its cells, index cj + cells[j] * ck over the other two edges
    /// j < k; empty when every face has one colour.
    pub cell_colour: [Vec<[u8; 3]>; 3],
}

impl Crate {
    /// Map an upright chest to the three painted faces. The rear borrows
    /// the unadorned side. Inset the lid by one sprite pixel along the
    /// front seam so hardware touching that seam cannot bleed onto the lid.
    pub fn chest_coords(front: usize, lid: usize, d: [[f64; 2]; 3], a: usize, mut c: [f64; 3]) -> [f64; 3] {
        let side = 3 - front - lid;
        let hidden = c[a] > 0.5;
        c[a] = 0.0;
        if hidden && a == front {
            c.swap(front, side);
        } else if a == lid {
            let [x, y] = d[side];
            let [u, v] = d[front];
            let inset = (x.hypot(y) / (x * v - y * u).abs().max(1e-9)).min(0.25);
            c[front] = inset + (1.0 - inset) * c[front];
        } else if hidden {
            c[front] = 1.0 - c[front];
        }
        c
    }

    /// The other two edges of face pair `a`, ascending.
    pub fn others(a: usize) -> (usize, usize) {
        [(1, 2), (0, 2), (0, 1)][a]
    }

    /// Position of p along the three edges (0 to 1 inside the cuboid).
    pub fn coords(&self, p: [f64; 3]) -> [f64; 3] {
        [0, 1, 2].map(|i| {
            let e = self.edge[i];
            (0..3).map(|k| (p[k] - self.near[k]) * e[k]).sum::<f64>() / (0..3).map(|k| e[k] * e[k]).sum::<f64>()
        })
    }

    /// The point at edge coordinates `s`.
    pub fn point(&self, s: [f64; 3]) -> [f64; 3] {
        [0, 1, 2].map(|k| self.near[k] + (0..3).map(|i| s[i] * self.edge[i][k]).sum::<f64>())
    }

    /// The face pair whose face is nearest to the inside point at `s` (ties: the lower pair).
    pub fn nearest_pair(&self, s: [f64; 3]) -> usize {
        let dist = |i: usize| s[i].min(1.0 - s[i]) * (0..3).map(|k| self.edge[i][k].powi(2)).sum::<f64>().sqrt();
        (0..3).fold(0, |b, i| if dist(i) < dist(b) { i } else { b })
    }

    /// Colour cell of face pair `a` at `s`.
    pub fn cell(&self, a: usize, s: [f64; 3]) -> usize {
        let (j, k) = Crate::others(a);
        let at = |i: usize| ((s[i].clamp(0.0, 1.0) * self.cells[i] as f64) as usize).min(self.cells[i] - 1);
        at(j) + self.cells[j] * at(k)
    }

    /// (crate, face pair) of a part id.
    pub fn of_part(crates: &[Crate], part: u16) -> Option<(&Crate, usize)> {
        crates.iter().find_map(|c| c.parts.iter().position(|&p| p == part).map(|a| (c, a)))
    }
}

/// The drawn face holding the front point q, seen from the near corner with the drawn edges `d`:
/// (face pair a, position along the other two edges j < k).
fn crate_sector(q: (f64, f64), near: (f64, f64), d: &[(f64, f64); 3]) -> (usize, f64, f64) {
    let (x, y) = (q.0 - near.0, q.1 - near.1);
    let mut best = (0, 0.0, 0.0, f64::NEG_INFINITY);
    for a in 0..3 {
        let (j, k) = Crate::others(a);
        let det = d[j].0 * d[k].1 - d[j].1 * d[k].0;
        if det.abs() < 1e-12 {
            continue;
        }
        let sj = (x * d[k].1 - y * d[k].0) / det;
        let sk = (d[j].0 * y - d[j].1 * x) / det;
        if sj.min(sk) > best.3 {
            best = (a, sj, sk, sj.min(sk));
        }
    }
    (best.0, best.1, best.2)
}

/// Convex hull (counter-clockwise, no collinear points) of integer points.
fn convex_hull(pts: &BTreeSet<(i64, i64)>) -> Vec<(f64, f64)> {
    let p: Vec<(i64, i64)> = pts.iter().copied().collect();
    if p.len() < 3 {
        return p.iter().map(|&(x, y)| (x as f64, y as f64)).collect();
    }
    let cross = |o: (i64, i64), a: (i64, i64), b: (i64, i64)| (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0);
    let mut hull: Vec<(i64, i64)> = Vec::new();
    for pass in 0..2 {
        let start = hull.len();
        let it: Box<dyn Iterator<Item = &(i64, i64)>> = if pass == 0 { Box::new(p.iter()) } else { Box::new(p.iter().rev()) };
        for &q in it {
            while hull.len() >= start + 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], q) <= 0 {
                hull.pop();
            }
            hull.push(q);
        }
        hull.pop();
    }
    hull.iter().map(|&(x, y)| (x as f64, y as f64)).collect()
}

/// The drawn box of a `crate` part: near corner and the three drawn edges from it (front units),
/// and each edge's depth away from the camera.
struct CrateFit {
    near: (f64, f64),
    d: [(f64, f64); 3],
    z: [f64; 3],
}

/// Share of the pixels in the six-sided fit or the part that are in both (the fit must cover the
/// drawing this well, or the part is not a box in 3/4 view).
const CRATE_FIT_MIN: f64 = 0.9;

/// Fits a cuboid seen in 3/4 view to the part's pixels (`mask`). The outline's convex hull is cut
/// down to six corners and made point-symmetric (opposite edges parallel and equal, as every
/// parallel view of a cuboid is). Its three edge directions are the drawn edges; the corner inside
/// the outline where the three visible faces meet is one of two points, and the one whose three
/// faces are more even in colour wins (`skip` pixels are not counted). The depths follow from the
/// edges being at right angles in space: d_i . d_j + z_i z_j = 0.
fn crate_fit(s: &Sprite, mask: &[bool], skip: &[bool], name: &str, upright: bool) -> Result<CrateFit, String> {
    let (w, h) = (s.w, s.h);
    let dbg = std::env::var_os("VXDBG").is_some();
    let err = |why: &str| format!("part {name}: crate needs a box drawn in 3/4 view ({why})");
    let mut pts: BTreeSet<(i64, i64)> = BTreeSet::new();
    for py in 0..h {
        for px in 0..w {
            if mask[px + py * w] {
                let (u, v) = (px as i64, (h - 1 - py) as i64);
                pts.extend([(u, v), (u + 1, v), (u, v + 1), (u + 1, v + 1)]);
            }
        }
    }
    let mut hull = convex_hull(&pts);
    if dbg {
        eprintln!("[VXDBG] crate {name}: hull has {} corners", hull.len());
    }
    if hull.len() < 6 {
        return Err(err("its outline has fewer than six corners"));
    }
    while hull.len() > 6 {
        let n = hull.len();
        let area = |i: usize| {
            let (a, b, c) = (hull[(i + n - 1) % n], hull[i], hull[(i + 1) % n]);
            ((b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0)).abs()
        };
        let drop = (0..n).fold(0, |b, i| if area(i) < area(b) { i } else { b });
        hull.remove(drop);
    }
    // centre and three half diagonals: corners centre +- half[i]
    let mut q = [0.0f64; 8];
    q[0] = hull.iter().map(|p| p.0).sum::<f64>() / 6.0;
    q[1] = hull.iter().map(|p| p.1).sum::<f64>() / 6.0;
    for i in 0..3 {
        q[2 + 2 * i] = (hull[i].0 - hull[i + 3].0) / 2.0;
        q[3 + 2 * i] = (hull[i].1 - hull[i + 3].1) / 2.0;
    }
    let corners = |q: &[f64; 8]| -> Vec<(f64, f64)> {
        (0..6).map(|i| { let sg = if i < 3 { 1.0 } else { -1.0 }; (q[0] + sg * q[2 + 2 * (i % 3)], q[1] + sg * q[3 + 2 * (i % 3)]) }).collect()
    };
    // the hull sits up to a pixel outside the drawing: move the eight numbers in steps of 1, 1/2 and
    // 1/4 px while that lowers the area between the six-sided outline and the drawn pixels (the area
    // the outline covers of each pixel, against the pixel being drawn or not). Counting pixel centres
    // on the wrong side instead leaves every edge anywhere within a pixel of the drawn one, and the
    // gate, which judges cells by area, then sees the cuboid stick out or fall short.
    let (u0, u1) = (pts.iter().map(|p| p.0).min().unwrap_or(0).max(1) as usize - 1, (pts.iter().map(|p| p.0).max().unwrap_or(0) as usize + 1).min(w));
    let wrong = |c: &[(f64, f64)]| -> f64 {
        if c.len() != 6 {
            return f64::INFINITY;
        }
        // per edge: inside where a . (u, v) + b <= 0, a of unit length (so the value is the distance)
        let lines: Vec<(f64, f64, f64)> = (0..6)
            .map(|i| {
                let (a, b) = (c[i], c[(i + 1) % 6]);
                let (nx, ny) = (b.1 - a.1, -(b.0 - a.0));
                let l = (nx * nx + ny * ny).sqrt().max(1e-12);
                (nx / l, ny / l, -(nx * a.0 + ny * a.1) / l)
            })
            .collect();
        let out = |u: f64, v: f64| lines.iter().map(|&(x, y, k)| x * u + y * v + k).fold(f64::NEG_INFINITY, f64::max);
        let mut n = 0.0;
        for py in 0..h {
            for px in u0..u1 {
                let (u, v) = (px as f64 + 0.5, (h - py) as f64 - 0.5);
                let m = out(u, v);
                // a pixel whose centre is over half a diagonal inside every edge is covered, over half a
                // diagonal outside one edge not; the others are sampled 8 x 8
                let cov = if m <= -0.7072 {
                    1.0
                } else if m >= 0.7072 {
                    0.0
                } else {
                    let mut k = 0;
                    for sy in 0..8 {
                        for sx in 0..8 {
                            k += (out(px as f64 + (sx as f64 + 0.5) / 8.0, (h - 1 - py) as f64 + (sy as f64 + 0.5) / 8.0) <= 0.0) as usize;
                        }
                    }
                    k as f64 / 64.0
                };
                n += if mask[px + py * w] { 1.0 - cov } else { cov };
            }
        }
        n
    };
    // the outline as three slabs about one centre (point symmetric): p = centre (2), the outward normal
    // angle of edges 0, 1, 2 (3) and their distances from the centre (3); edge i + 3 is edge i mirrored.
    // Corner k is where edges k - 1 and k meet.
    let c0 = corners(&q);
    let mut p = [0.0f64; 8];
    (p[0], p[1]) = (q[0], q[1]);
    for i in 0..3 {
        let (a, b) = (c0[i], c0[i + 1]);
        let (nx, ny) = (b.1 - a.1, a.0 - b.0);
        p[2 + i] = ny.atan2(nx);
        p[5 + i] = (nx * (a.0 - q[0]) + ny * (a.1 - q[1])) / (nx * nx + ny * ny).sqrt().max(1e-12);
    }
    let slab_corners = |p: &[f64; 8]| -> Vec<(f64, f64)> {
        let line = |m: usize| {
            let sg = if m < 3 { 1.0 } else { -1.0 };
            (sg * p[2 + m % 3].cos(), sg * p[2 + m % 3].sin(), p[5 + m % 3])
        };
        let mut c = Vec::with_capacity(6);
        for k in 0..6 {
            let ((ax, ay, ad), (bx, by, bd)) = (line((k + 5) % 6), line(k));
            let det = ax * by - ay * bx;
            if det.abs() < 1e-9 {
                return Vec::new();
            }
            c.push((p[0] + (ad * by - bd * ay) / det, p[1] + (ax * bd - bx * ad) / det));
        }
        c
    };
    // moves: the centre, one edge in or out (its slab half as wide again, the centre after it), and an
    // edge turned about the centre so its ends move about a step
    let moves_at = |p: &[f64; 8], step: f64| -> Vec<[f64; 8]> {
        let c = slab_corners(p);
        let mut moves: Vec<[f64; 8]> = Vec::new();
        for k in 0..2 {
            for sg in [1.0, -1.0] {
                let mut d = [0.0; 8];
                d[k] = sg * step;
                moves.push(d);
            }
        }
        for i in 0..3 {
            let (nx, ny) = (p[2 + i].cos(), p[2 + i].sin());
            for (side, sg) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
                let mut d = [0.0; 8];
                d[5 + i] = sg * step / 2.0;
                (d[0], d[1]) = (side * sg * step / 2.0 * nx, side * sg * step / 2.0 * ny);
                moves.push(d);
            }
            let len = if c.len() == 6 { ((c[i + 1].0 - c[i].0).powi(2) + (c[i + 1].1 - c[i].1).powi(2)).sqrt().max(1.0) } else { 1.0 };
            for sg in [1.0, -1.0] {
                let mut d = [0.0; 8];
                d[2 + i] = sg * step / len;
                moves.push(d);
            }
        }
        moves
    };
    let mut best_wrong = wrong(&slab_corners(&p));
    for step in [1.0, 0.5, 0.25, 0.125] {
        loop {
            let mut moved = false;
            for d in moves_at(&p, step) {
                let t: [f64; 8] = std::array::from_fn(|k| p[k] + d[k]);
                let n = wrong(&slab_corners(&t));
                if n < best_wrong {
                    (p, best_wrong, moved) = (t, n, true);
                }
            }
            if !moved {
                break;
            }
        }
    }
    // The area objective still leaves an edge wherever the gate's cells change their verdict: the polish
    // moves the outline while the gate's own cell mismatches on the cells the part is drawn on go down (the
    // gate's 4 x 4 sub-sample rule, model coverage against the sprite's body cells; a cell counts when at
    // least one sprite pixel under its sub-samples is a pixel of this part, so other parts' cells are left
    // alone). Only sprites larger than the picture are polished: at 32 px the gate judges pixels one to one
    // and the area objective already reads them.
    if h > 32 {
        let (cols, rows, body, care, _) = crate::spritegate::cells(s);
        let sx = 32.0 / h as f64;
        let at = |c: usize, k: usize, n: usize| (((c as f64 + (k as f64 + 0.5) / 4.0) / sx).floor() as usize).min(n - 1);
        let mut idx: Vec<usize> = Vec::new();
        let mut subs: Vec<(f64, f64)> = Vec::new();
        for r in 0..rows {
            for x in 0..cols {
                let (px0, px1) = (at(x, 0, w), at(x, 3, w));
                let (py0, py1) = (at(r, 0, h), at(r, 3, h));
                if !(py0..=py1).any(|py| (px0..=px1).any(|px| mask[px + py * w])) {
                    continue;
                }
                idx.push(x + r * cols);
                for j in 0..4 {
                    for i in 0..4 {
                        // the gate's sub-sample of the cell, in sprite pixels (v up)
                        subs.push(((x as f64 + (i as f64 + 0.5) / 4.0) / sx, h as f64 - (r as f64 + (j as f64 + 0.5) / 4.0) / sx));
                    }
                }
            }
        }
        // the gate's silhouette loss (mismatches over everything it cares about) for the outline
        let loss = |c: &[(f64, f64)]| -> f64 {
            if c.len() != 6 {
                return f64::INFINITY;
            }
            let lines: Vec<(f64, f64, f64)> = (0..6)
                .map(|i| {
                    let (a, b) = (c[i], c[(i + 1) % 6]);
                    let (nx, ny) = (b.1 - a.1, -(b.0 - a.0));
                    let l = (nx * nx + ny * ny).sqrt().max(1e-12);
                    (nx / l, ny / l, -(nx * a.0 + ny * a.1) / l)
                })
                .collect();
            let (mut mm, mut inter) = (0usize, 0usize);
            for (n, &k) in idx.iter().enumerate() {
                if !care[k] {
                    continue;
                }
                let mut hit = 0usize;
                for &(u, v) in &subs[n * 16..n * 16 + 16] {
                    hit += lines.iter().all(|&(x, y, b)| x * u + y * v + b <= 0.0) as usize;
                }
                let cov = hit * 2 >= 16;
                if cov == body[k] {
                    inter += cov as usize;
                } else {
                    mm += 1;
                }
            }
            mm as f64 / (inter + mm).max(1) as f64
        };
        let mut best_loss = loss(&slab_corners(&p));
        let base_p = p;
        if std::env::var_os("VXDBG").is_some() {
            eprintln!("[VXDBG] crate fit polish: pre-loss {best_loss:.4} over {} cells", idx.len());
        }
        // The polish trades colour for silhouette: the sector rays run through the outline's corners,
        // so moving them can flip a boundary pixel between two flat-coloured faces and move the face
        // mean. Only polish a fit that misses the crate gate's 0.97 silhouette target (loss 0.03):
        // below it the outline already reads well and the colour risk is not worth it.
        if best_loss > 0.03 {
            for step in [0.125, 0.0625] {
                loop {
                    let mut moved = false;
                    for d in moves_at(&p, step) {
                        let t: [f64; 8] = std::array::from_fn(|k| p[k] + d[k]);
                        let n = loss(&slab_corners(&t));
                        if n < best_loss {
                            (p, best_loss, moved) = (t, n, true);
                        }
                    }
                    if !moved {
                        break;
                    }
                }
            }
            if std::env::var_os("VXDBG").is_some() {
                let drift = (0..8).map(|k| (p[k] - base_p[k]).abs()).fold(0.0f64, f64::max);
                eprintln!("[VXDBG] crate fit polish: post-loss {best_loss:.4} drift {drift:.3}");
            }
        }
    }
    let mut c = slab_corners(&p);
    if c.len() != 6 {
        return Err(err("its outline has fewer than six corners"));
    }
    if dbg {
        eprintln!(
            "[VXDBG] crate {name}: outline {:?}",
            c.iter().map(|(a, b)| format!("({a:.2},{b:.2})")).collect::<Vec<_>>()
        );
    }
    let sub = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0, a.1 - b.1);
    let add = |a: (f64, f64), b: (f64, f64)| (a.0 + b.0, a.1 + b.1);
    let neg = |a: (f64, f64)| (-a.0, -a.1);
    let dot = |a: (f64, f64), b: (f64, f64)| a.0 * b.0 + a.1 * b.1;
    // A box drawn in 3/4 view projects to a convex hexagon, so the fitted outline must be
    // convex too. A reflex corner means the fit did not land on a box drawing: the corner
    // test below reads the three directions meeting at a candidate as box edges, and on a
    // non-convex outline their angles can come out in a pattern no box ever produces.
    let cross = |a: (f64, f64), b: (f64, f64)| a.0 * b.1 - a.1 * b.0;
    let convex = |c: &[(f64, f64)]| -> bool {
        if c.len() != 6 { return false; }
        let turn = (0..6).map(|i| {
            let (a, b) = (sub(c[(i + 1) % 6], c[i]), sub(c[(i + 2) % 6], c[(i + 1) % 6]));
            cross(a, b) / (dot(a, a).sqrt() * dot(b, b).sqrt()).max(1e-12)
        }).collect::<Vec<f64>>();
        let cw = turn.iter().filter(|&&x| x < -1e-9).count();
        let ccw = turn.iter().filter(|&&x| x > 1e-9).count();
        cw == 0 || ccw == 0
    };
    // Corner validity (the test below): at least one candidate must have all three pairwise
    // dots negative and none degenerate. The area polish steers by coverage alone, so a sliver
    // face -- one projected angle a hair past 90 degrees, or a ~1 px edge whose turn flips --
    // can land a dot a few thousandths above zero or a reflex corner, and refuse a genuine box.
    // Repair the outline by descending on a defect (convexity plus corner validity) with the
    // same moves the polish uses, but only ever within a coverage budget of the polished fit,
    // and only swap the repaired outline in if it is both convex and corner-valid. The
    // candidate loop's own gates (coverage, colour, depth cap) still decide whether it is a
    // crate. Only a sliver is worth repairing; a substantial positive dot is no box corner.
    let corner_dots = |d: &[(f64, f64); 3]| -> [f64; 3] {
        let len = |a: (f64, f64)| dot(a, a).sqrt();
        let ll = [len(d[0]), len(d[1]), len(d[2])];
        [(0usize, 1usize), (1, 2), (0, 2)].map(|(i, j)| dot(d[i], d[j]) / (ll[i] * ll[j]).max(1e-12))
    };
    let candidates = |c: &[(f64, f64)]| -> [((f64, f64), [(f64, f64); 3]); 2] {
        let (ea, eb, ec) = (sub(c[1], c[0]), sub(c[2], c[1]), sub(c[3], c[2]));
        [(add(c[0], eb), [neg(eb), ea, ec]), (add(add(c[0], ea), ec), [neg(ec), eb, neg(ea)])]
    };
    let corner_valid = |c: &[(f64, f64)]| -> bool {
        candidates(c).iter().any(|(_, d)| {
            let nrm = corner_dots(d);
            nrm.iter().all(|&x| x.abs() >= 1e-9) && nrm.iter().all(|&x| x < 0.0)
        })
    };
    // Defect of an outline: zero exactly when it is convex and some candidate has all three
    // pairwise dots negative. Convexity contributes the minority-sign turn mass; corner
    // validity contributes the smallest positive-dot excess over the two candidates.
    let defect = |c: &[(f64, f64)]| -> f64 {
        if c.len() != 6 { return f64::INFINITY; }
        let turn = (0..6).map(|i| {
            let (a, b) = (sub(c[(i + 1) % 6], c[i]), sub(c[(i + 2) % 6], c[(i + 1) % 6]));
            cross(a, b) / (dot(a, a).sqrt() * dot(b, b).sqrt()).max(1e-12)
        }).collect::<Vec<f64>>();
        let neg: f64 = turn.iter().filter(|&&x| x < -1e-9).map(|x| x.abs()).sum();
        let pos: f64 = turn.iter().filter(|&&x| x > 1e-9).map(|x| x.abs()).sum();
        let conv = if neg == 0.0 || pos == 0.0 { 0.0 } else { neg.min(pos) };
        // positive-dot excess, plus a penalty per degenerate dot (within a hair of zero): a
        // degenerate dot makes the depth solve divide by ~0, so the descent must be steered
        // off it even though it is not a positive excess
        let corner: f64 = candidates(c).iter().map(|(_, d)| {
            corner_dots(d).iter().map(|&x| {
                if x > 0.0 { x } else if x.abs() < 1e-9 { 0.5 } else { 0.0 }
            }).sum::<f64>()
        }).fold(f64::INFINITY, f64::min);
        conv + corner
    };
    let mut repaired_any = false;
    if !convex(&c) || !corner_valid(&c) {
        // smallest positive-dot excess; a substantial one is no box corner at all
        let excess: f64 = candidates(&c).iter().map(|(_, d)| {
            corner_dots(d).iter().filter(|&&x| x > 0.0).sum::<f64>()
        }).fold(f64::INFINITY, f64::min);
        if excess <= 0.12 {
            let base_wrong = wrong(&c);
            // One-shot: the best-coverage single move that is corner-valid. (Convexity is
            // checked on the polished outline below only when no repair lands; a nudge may
            // land a corner-valid non-convex outline, as the candidate loop then decides.)
            let mut repaired: Option<Vec<(f64, f64)>> = None;
            for step in [1.0, 0.5, 0.25, 0.125] {
                for d in moves_at(&p, step) {
                    let t: [f64; 8] = std::array::from_fn(|k| p[k] + d[k]);
                    let tc = slab_corners(&t);
                    if tc.len() == 6 && corner_valid(&tc) {
                        let w = wrong(&tc);
                        if w <= base_wrong + 5.0 && repaired.as_ref().map_or(true, |r| w < wrong(r)) {
                            repaired = Some(tc);
                        }
                    }
                }
            }
            // Multi-move fallback, only when one move cannot reach a usable corner: a small
            // beam search over the polish's moves, descending on the defect within a coverage
            // budget of the polished fit. A single greedy path is myopic about which first
            // move to take (a larger budget can steer it into a worse basin), so keep the
            // best few partial outlines by defect and expand all of them. It runs only where
            // the one-shot already failed, so a case it "fixes" with a worse outline cannot
            // lose a fit the one-shot would have kept.
            if repaired.is_none() {
                let mut beam: Vec<([f64; 8], Vec<(f64, f64)>, f64)> = vec![(p, c.clone(), defect(&c))];
                'outer: for step in [1.0, 0.5, 0.25, 0.125] {
                    loop {
                        let mut next: Vec<([f64; 8], Vec<(f64, f64)>, f64)> = Vec::new();
                        for (cur_p, _, cur_defect) in &beam {
                            for d in moves_at(cur_p, step) {
                                let t: [f64; 8] = std::array::from_fn(|k| cur_p[k] + d[k]);
                                let tc = slab_corners(&t);
                                if tc.len() != 6 { continue; }
                                if wrong(&tc) > base_wrong + 8.0 { continue; }
                                let def = defect(&tc);
                                if def < *cur_defect {
                                    next.push((t, tc, def));
                                }
                            }
                        }
                        if next.is_empty() { break; }
                        next.sort_by(|a, b| {
                            a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal)
                                .then_with(|| wrong(&a.1).partial_cmp(&wrong(&b.1)).unwrap_or(std::cmp::Ordering::Equal))
                        });
                        next.truncate(4);
                        if next.iter().any(|(_, tc, _)| corner_valid(tc)) {
                            if let Some((_, tc, _)) = next.into_iter().find(|(_, tc, _)| corner_valid(tc)) {
                                repaired = Some(tc);
                            }
                            break 'outer;
                        }
                        beam = next;
                    }
                }
            }
            if let Some(tc) = repaired {
                c = tc;
                repaired_any = true;
            }
        }
    }
    if !convex(&c) && !repaired_any {
        return Err(err("its outline is not convex"));
    }
    let cands = candidates(&c);
    let mut best: Option<(f64, CrateFit)> = None;
    for (near, d) in cands {
        // A front hint describes a chest seen from above: the two lid edges
        // recede upwards from the near corner and the height goes down.
        if upright && d.iter().filter(|e| e.1 > 0.0).count() != 2 {
            continue;
        }
        // The depths solve d_i . d_j + z_i z_j = 0 with every z above 0 exactly when the three
        // pairwise dots are all negative (every projected angle obtuse): then z_i z_j = -d_i . d_j
        // is positive for every pair and the depths agree in sign. Two positive dots would force
        // one depth negative, which no box corner of a convex outline produces - at the near
        // corner all three edges run away from the viewer, at the far corner all three run toward
        // it. Dots within a hair of 0 are degenerate and the candidate stays out.
        let len = |a: (f64, f64)| dot(a, a).sqrt();
        let ll = [len(d[0]), len(d[1]), len(d[2])];
        let nrm = [(0usize, 1usize), (1, 2), (0, 2)].map(|(i, j)| dot(d[i], d[j]) / (ll[i] * ll[j]).max(1e-12));
        let pos = nrm.iter().filter(|&&x| x > 0.0).count();
        let corner = nrm.iter().all(|&x| x.abs() >= 1e-9) && pos == 0;
        if !corner {
            if dbg {
                eprintln!(
                    "[VXDBG] crate {name}: cand near=({:.2},{:.2}) rejected: no box corner d01={:.4} d12={:.4} d02={:.4}",
                    near.0, near.1, nrm[0], nrm[1], nrm[2]
                );
            }
            continue;
        }
        let z = [0, 1, 2].map(|i| {
            let (j, k) = Crate::others(i);
            (-dot(d[i], d[j]) * dot(d[i], d[k]) / dot(d[j], d[k])).sqrt()
        });
        // Scale sanity: the solve above divides by d_j . d_k, so an edge pair that comes out
        // nearly perpendicular - their dot a hair below zero, which the corner test allows -
        // blows one depth up without bound, and the fitted "box" runs thousands of pixels deep
        // on a canvas only `size` wide. No drawn box does that: with yaw and pitch inside the
        // drawing code's 3/4-view range each depth is at most about four edge lengths long and
        // an edge is at most a canvas diagonal, so |z| stays under 6 * size. Past 8 * size the
        // candidate is a degenerate solve, not a crate.
        let zmax = 8.0 * w.max(h) as f64;
        if z.iter().any(|&v| v > zmax) {
            if dbg {
                eprintln!(
                    "[VXDBG] crate {name}: cand near=({:.2},{:.2}) rejected: depth ({:.1},{:.1},{:.1}) exceeds {zmax:.0} (degenerate corner)",
                    near.0, near.1, z[0], z[1], z[2]
                );
            }
            continue;
        }
        // colour evenness of the three drawn faces, and how well the six-sided fit covers the part
        let mut sum = [([0.0f64; 3], [0.0f64; 3], 0usize); 3];
        // colour agreement: histogram of the colours inside each face's sector parallelogram
        // (diagnostic only: the sector test and the histogram stay behind `dbg`, out of the hot loop)
        let mut hist: [std::collections::HashMap<[u8; 3], usize>; 3] = Default::default();
        let (mut both, mut either) = (0usize, 0usize);
        let mut sect_px = 0usize;
        let mut sect_bg = 0usize;
        let mut sect_n = [0usize; 3];
        for py in 0..h {
            for px in 0..w {
                let i = px + py * w;
                let (a, sj, sk) = crate_sector((px as f64 + 0.5, (h - py) as f64 - 0.5), near, &d);
                let in_fit = sj <= 1.0 && sk <= 1.0;
                both += (in_fit && mask[i]) as usize;
                either += (in_fit || mask[i]) as usize;
                let in_sect = dbg && sj >= 0.0 && sj <= 1.0 && sk >= 0.0 && sk <= 1.0;
                if in_sect && !mask[i] {
                    sect_bg += 1;
                }
                if mask[i] && !skip[i] {
                    let e = &mut sum[a];
                    for k in 0..3 {
                        let x = s.px[i][k] as f64;
                        e.0[k] += x;
                        e.1[k] += x * x;
                    }
                    e.2 += 1;
                    if in_sect {
                        sect_px += 1;
                        sect_n[a] += 1;
                        *hist[a].entry([s.px[i][0], s.px[i][1], s.px[i][2]]).or_insert(0) += 1;
                    }
                }
            }
        }
        if (both as f64) < CRATE_FIT_MIN * either as f64 {
            if dbg {
                eprintln!("[VXDBG] crate {name}: cand near=({:.2},{:.2}) rejected: coverage {both}/{either} below {CRATE_FIT_MIN}", near.0, near.1);
            }
            continue;
        }
        let score: f64 = sum.iter().filter(|e| e.2 > 0).map(|e| (0..3).map(|k| e.1[k] - e.0[k] * e.0[k] / e.2 as f64).sum::<f64>()).sum();
        if dbg {
            // colour-agreement diagnostics: share of each face's sector pixels that share its
            // dominant colour. The right corner/pose lands every face sector on one drawn colour;
            // measured on the harness worst cases this signal TIES or misfires (thin faces make
            // sector boundaries cut pixels), so it is diagnostic only — see NOTES.md task A.
            let mode_n: [usize; 3] = [0, 1, 2].map(|a| hist[a].values().max().copied().unwrap_or(0));
            let pur = if sect_px > 0 { mode_n.iter().sum::<usize>() as f64 / sect_px as f64 } else { 0.0 };
            let modes: Vec<[u8; 3]> = hist
                .iter()
                .map(|hh| hh.iter().max_by_key(|(_, c)| *c).map(|(c, _)| *c).unwrap_or([0, 0, 0]))
                .collect();
            let fpur = [0, 1, 2].map(|a| if sect_n[a] > 0 { mode_n[a] as f64 / sect_n[a] as f64 } else { 0.0 });
            let drawn_px: usize = sum.iter().map(|e| e.2).sum();
            eprintln!(
                "[VXDBG] crate {name}: cand near=({:.2},{:.2}) len=({:.2},{:.2},{:.2}) z=({:.2},{:.2},{:.2}) cov={both}/{either} var={score:.0} wpur={pur:.3} fpur={fpur:.2?} modes={:?} sect={sect_px}/{drawn_px} bg={sect_bg}",
                near.0, near.1,
                len(d[0]), len(d[1]), len(d[2]),
                z[0], z[1], z[2],
                modes
            );
        }
        if best.as_ref().is_none_or(|b| score < b.0) {
            best = Some((score, CrateFit { near, d, z }));
        }
    }
    if dbg {
        if let Some((score, f)) = &best {
            eprintln!("[VXDBG] crate {name}: chose near=({:.2},{:.2}) var={score:.0}", f.near.0, f.near.1);
        }
    }
    best.map(|b| b.1).ok_or_else(|| err("no six-sided outline with three faces meeting at a corner fits it"))
}

const NB: [(i32, i32); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];

fn luma(c: [u8; 3]) -> f64 {
    0.299 * c[0] as f64 + 0.587 * c[1] as f64 + 0.114 * c[2] as f64
}

/// 4-connected components of the pixels where `px_part != 0`, numbered from 1 by first pixel
/// (row-major). Returns (label per pixel, count).
fn front_components(w: usize, h: usize, px_part: &[u16]) -> (Vec<u32>, usize) {
    let mut lab = vec![0u32; w * h];
    let mut n = 0u32;
    for i in 0..w * h {
        if px_part[i] == 0 || lab[i] != 0 {
            continue;
        }
        n += 1;
        lab[i] = n;
        let mut stack = vec![i];
        while let Some(k) = stack.pop() {
            let (x, y) = ((k % w) as i32, (k / w) as i32);
            for (dx, dy) in NB {
                let (nx, ny) = (x + dx, y + dy);
                if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                    continue;
                }
                let j = nx as usize + ny as usize * w;
                if px_part[j] != 0 && lab[j] == 0 {
                    lab[j] = n;
                    stack.push(j);
                }
            }
        }
    }
    (lab, n as usize)
}

/// Joins separate front pieces through outline pixels (not dropped ones); adds the part "bridge" when needed.
fn bridge(
    m: &RegionMap,
    dropped: &[bool],
    px_part: &mut [u16],
    specs: &mut Vec<PartSpec>,
    n_recipe: usize,
) -> Result<(), String> {
    let (w, h) = (m.w, m.h);
    loop {
        let (lab, n) = front_components(w, h, px_part);
        if n <= 1 {
            return Ok(());
        }
        let mut visited = vec![false; w * h];
        let mut parent = vec![usize::MAX; w * h];
        let mut q = VecDeque::new();
        for i in 0..w * h {
            if lab[i] == 1 {
                visited[i] = true;
                q.push_back(i);
            }
        }
        let mut found = None;
        'bfs: while let Some(i) = q.pop_front() {
            let (x, y) = ((i % w) as i32, (i / w) as i32);
            for (dx, dy) in NB {
                let (nx, ny) = (x + dx, y + dy);
                if nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 {
                    continue;
                }
                let j = nx as usize + ny as usize * w;
                if px_part[j] != 0 {
                    if lab[j] != 1 {
                        found = Some(i);
                        break 'bfs;
                    }
                    continue;
                }
                if !m.outline[j] || dropped[j] || visited[j] {
                    continue;
                }
                visited[j] = true;
                parent[j] = i;
                q.push_back(j);
            }
        }
        let Some(mut at) = found else {
            return Err(format!(
                "parts are not connected: {n} pieces (use \"pieces\": \"separate\" or \"outline\": \"keep\")"
            ));
        };
        if specs.len() == n_recipe {
            specs.push(PartSpec {
                name: "bridge".to_string(),
                regions: vec![],
                colours: vec![],
                rest: false,
                shape: Shape::Slab { thickness: 1.0 },
                shift: 0.0,
            });
        }
        let bi = specs.len() as u16;
        while px_part[at] == 0 {
            px_part[at] = bi;
            at = parent[at];
        }
    }
}

/// Pixel (px, py) of the front point (u, v) when it lies inside part `pi1` (part index + 1).
fn in_part(px_part: &[u16], w: usize, h: usize, pi1: u16, u: f64, v: f64) -> bool {
    let (fu, fv) = (u.floor(), v.floor());
    if fu < 0.0 || fv < 0.0 || fu >= w as f64 || fv >= h as f64 {
        return false;
    }
    let (px, py) = (fu as usize, h - 1 - fv as usize);
    px_part[px + py * w] == pi1
}

fn seg_dist(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l2 = dx * dx + dy * dy;
    let t = if l2 == 0.0 { 0.0 } else { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / l2).clamp(0.0, 1.0) };
    let (cx, cy) = (a.0 + t * dx, a.1 + t * dy);
    ((p.0 - cx).powi(2) + (p.1 - cy).powi(2)).sqrt()
}

fn principal_axis(pts: &[(f64, f64)]) -> (f64, f64) {
    let n = pts.len() as f64;
    let (mu, mv) = (pts.iter().map(|p| p.0).sum::<f64>() / n, pts.iter().map(|p| p.1).sum::<f64>() / n);
    let (mut a, mut b, mut c) = (0.0, 0.0, 0.0);
    for p in pts {
        let (du, dv) = (p.0 - mu, p.1 - mv);
        a += du * du;
        b += du * dv;
        c += dv * dv;
    }
    if (a - c).abs() < 1e-9 && b.abs() < 1e-9 {
        return (1.0, 0.0);
    }
    let th = 0.5 * (2.0 * b).atan2(a - c);
    let (mut x, mut y) = (th.cos(), th.sin());
    let flip = if x.abs() > 1e-9 { x < 0.0 } else { y < 0.0 };
    if flip {
        x = -x;
        y = -y;
    }
    (x, y)
}

/// Half-thickness (px) of every column of part `pi1`, written into `hh` (columns `x + cw*z`).
fn part_geometry(px_part: &[u16], w: usize, h: usize, scale: usize, pi1: u16, spec: &PartSpec, hh: &mut [f64]) {
    let cw = w * scale;
    let sc = scale as f64;
    let mut pixels: Vec<(usize, usize)> = Vec::new();
    for py in 0..h {
        for px in 0..w {
            if px_part[px + py * w] == pi1 {
                pixels.push((px, py));
            }
        }
    }
    let centres: Vec<(f64, f64)> = pixels.iter().map(|&(px, py)| (px as f64 + 0.5, (h - py) as f64 - 0.5)).collect();
    let mut cols: Vec<(usize, usize)> = Vec::new();
    for z in 0..h * scale {
        for x in 0..cw {
            if px_part[x / scale + (h - 1 - z / scale) * w] == pi1 {
                cols.push((x, z));
            }
        }
    }
    let at = |&(x, z): &(usize, usize)| ((x as f64 + 0.5) / sc, (z as f64 + 0.5) / sc);

    // boundary distance, only when the shape needs it
    let need_e = matches!(spec.shape, Shape::Dome { .. } | Shape::Rim { .. } | Shape::Puff { .. });
    let mut e = Vec::new();
    if need_e {
        let mut edges: Vec<((f64, f64), (f64, f64))> = Vec::new();
        for &(px, py) in &pixels {
            let (u0, v0) = (px as f64, (h - py - 1) as f64);
            let out = |dx: i32, dy: i32| -> bool {
                let (nx, ny) = (px as i32 + dx, py as i32 + dy);
                nx < 0 || ny < 0 || nx >= w as i32 || ny >= h as i32 || px_part[nx as usize + ny as usize * w] != pi1
            };
            if out(1, 0) {
                edges.push(((u0 + 1.0, v0), (u0 + 1.0, v0 + 1.0)));
            }
            if out(-1, 0) {
                edges.push(((u0, v0), (u0, v0 + 1.0)));
            }
            if out(0, -1) {
                edges.push(((u0, v0 + 1.0), (u0 + 1.0, v0 + 1.0)));
            }
            if out(0, 1) {
                edges.push(((u0, v0), (u0 + 1.0, v0)));
            }
        }
        for c in &cols {
            let p = at(c);
            e.push(edges.iter().map(|&(a, b)| seg_dist(p, a, b)).fold(f64::INFINITY, f64::min));
        }
    }
    let emax = e.iter().cloned().fold(0.0, f64::max);

    // axis and slice
    let axis = match &spec.shape {
        Shape::Roll { axis, .. } | Shape::Blade { axis, .. } => Some(*axis),
        _ => None,
    };
    let n_dir = axis.map(|a| {
        let ax = match a {
            Axis::X => (1.0, 0.0),
            Axis::Z => (0.0, 1.0),
            Axis::Auto => principal_axis(&centres),
        };
        (-ax.1, ax.0)
    });
    let step = 1.0 / (4.0 * sc);
    let cap = (w + h) * 4 * scale + 4;
    // (offset of the slice centre from p, half length) along n
    let slice = |p: (f64, f64)| -> (f64, f64) {
        let n = n_dir.unwrap();
        let run = |sign: f64| -> f64 {
            let mut k = 0usize;
            while k < cap && in_part(px_part, w, h, pi1, p.0 + sign * (k + 1) as f64 * step * n.0, p.1 + sign * (k + 1) as f64 * step * n.1) {
                k += 1;
            }
            k as f64 * step + step / 2.0
        };
        let (t1, t0) = (run(1.0), -run(-1.0));
        (-(t0 + t1) / 2.0, (t1 - t0) / 2.0)
    };

    // ball
    let (cen, ball_r) = {
        let n = centres.len() as f64;
        let c = (centres.iter().map(|p| p.0).sum::<f64>() / n, centres.iter().map(|p| p.1).sum::<f64>() / n);
        let mut far: f64 = 0.0;
        for p in &centres {
            for (dx, dy) in [(-0.5, -0.5), (0.5, -0.5), (-0.5, 0.5), (0.5, 0.5)] {
                far = far.max(((p.0 + dx - c.0).powi(2) + (p.1 + dy - c.1).powi(2)).sqrt());
            }
        }
        (c, far)
    };

    for (k, c) in cols.iter().enumerate() {
        let p = at(c);
        let v = profile(&spec.shape, || slice(p), || e[k], emax, || (p, (cen, ball_r)));
        hh[c.0 + cw * c.1] = v.max(0.5 / sc);
    }
}

/// Front point of column (x, z).
fn col_at(x: usize, z: usize, sc: f64) -> (f64, f64) {
    ((x as f64 + 0.5) / sc, (z as f64 + 0.5) / sc)
}

/// Distance from (u, v) to the square of pixel (px, py).
fn pixel_dist(w: usize, h: usize, i: usize, u: f64, v: f64) -> f64 {
    let (px, py) = (i % w, i / w);
    let (u0, v0) = (px as f64, (h - 1 - py) as f64);
    let du = (u0 - u).max(u - (u0 + 1.0)).max(0.0);
    let dv = (v0 - v).max(v - (v0 + 1.0)).max(0.0);
    (du * du + dv * dv).sqrt()
}

/// Smoothed and pixel-path loops of a mask: straightened over `soften` px when that is above 0
/// (the gate cells are then not kept), else `smooth_loops_k`.
fn loops_of(mask: &[bool], w: usize, h: usize, cells: Option<&Cells>, k: usize, soften: f64) -> (Vec<Loop>, Vec<Loop>) {
    if soften > 0.0 { soften_loops(mask, w, h, soften) } else { smooth_loops_k(mask, w, h, cells, k) }
}

/// Smooth mode column owners. Each body (4-connected front piece, bridge pixels included) is
/// smoothed as one union mask; a column inside it goes to the part of the pixel under it, or,
/// over a non-part pixel, to the nearest part pixel of that body (recipe parts before bridge
/// pixels, then nearest; ties: lower part, then lower pixel index). Returns the source pixel per
/// column (`u32::MAX` = empty). The unions also keep the sprite gate's picture cells (32 rows over
/// the sprite, black pixels not scored) on the right side of half. A dropped pixel counts as
/// background for the unions, and its own columns always stay empty.
///
/// Inner borders: where two parts of a body meet, each part's own mask in that body is smoothed
/// too (same cells), and a column near the border goes to the one part whose smoothed outline
/// holds it (its nearest pixel of that part gives the colour). Where none does (the
/// part outlines differ slightly), it keeps the part of the pixel under it; on a shared outline
/// the part holding the point strictly wins, else the lower part. So the border is
/// smooth like an outer outline, and every column still has exactly one owner.
#[allow(clippy::too_many_arguments)]
fn smooth_owners(s: &Sprite, px_part: &[u16], dropped: &[bool], dark_line: &[bool], lab: &[u32], nb: usize, scale: usize, n_recipe: usize, k: usize, soften: f64) -> Vec<u32> {
    let (w, h) = (s.w, s.h);
    let (cw, ch, sc) = (w * scale, h * scale, scale as f64);
    // the gate does not score black pixels, nor a dark outline (recipe outline_dark)
    let care: Vec<bool> =
        s.px.iter().zip(dark_line).map(|(p, &d)| !d && !(p[3] > 0 && p[0] as u32 + p[1] as u32 + p[2] as u32 == 0)).collect();
    let cells = Cells { size: h as f64 / 32.0, care: &care };
    let unions: Vec<Vec<Loop>> = (1..=nb as u32)
        .map(|b| {
            let m: Vec<bool> = lab.iter().map(|&l| l == b).collect();
            loops_of(&m, w, h, Some(&cells), k, soften).0
        })
        .collect();
    // bounding box of each body's smoothed union: a column outside the box can never be inside
    // the loops (the even-odd parity and the on-edge test both fail for a point beyond every
    // segment), so the column loop's ray-cast only runs when the cheap box test passes
    let bboxes: Vec<((f64, f64), (f64, f64))> = unions
        .iter()
        .map(|loops| {
            let mut lo = (f64::INFINITY, f64::INFINITY);
            let mut hi = (f64::NEG_INFINITY, f64::NEG_INFINITY);
            for lp in loops {
                for &(u, v) in lp {
                    lo.0 = lo.0.min(u);
                    lo.1 = lo.1.min(v);
                    hi.0 = hi.0.max(u);
                    hi.1 = hi.1.max(v);
                }
            }
            (lo, hi)
        })
        .collect();
    let in_box = |b: usize, u: f64, v: f64| {
        let ((lu, lv), (hu, hv)) = bboxes[b];
        u >= lu && u <= hu && v >= lv && v <= hv
    };
    // smoothed outline of each part within each body that holds more than one part
    let mut body_parts: Vec<BTreeSet<u16>> = vec![BTreeSet::new(); nb];
    for (i, &l) in lab.iter().enumerate() {
        if l != 0 {
            body_parts[l as usize - 1].insert(px_part[i]);
        }
    }
    let mut part_loops: BTreeMap<(u32, u16), Vec<Loop>> = BTreeMap::new();
    for (bi, ps) in body_parts.iter().enumerate() {
        if ps.len() < 2 {
            continue;
        }
        let b = bi as u32 + 1;
        for &p in ps {
            let m: Vec<bool> = (0..w * h).map(|i| lab[i] == b && px_part[i] == p).collect();
            part_loops.insert((b, p), loops_of(&m, w, h, Some(&cells), k, soften).0);
        }
    }
    // a part outline stays within half a block of its pixels
    let reach = (k as i64).max((soften / 2.0).ceil() as i64 + 1);
    let lone = if soften > 0.0 { reach } else { 2 };
    let nearest = |b: u32, i: usize, u: f64, v: f64, part: Option<u16>| -> Option<usize> {
        let (px, py) = ((i % w) as i64, (i / w) as i64);
        let mut best: Option<(bool, f64, u16, usize)> = None;
        let r = 2.max(reach + 1);
        for dy in -r..=r {
            for dx in -r..=r {
                let (x, y) = (px + dx, py + dy);
                if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 {
                    continue;
                }
                let j = x as usize + y as usize * w;
                if lab[j] != b || part.is_some_and(|p| px_part[j] != p) {
                    continue;
                }
                if part.is_none() && (dx.abs() > lone || dy.abs() > lone) {
                    continue;
                }
                // a bridge pixel (black) only when no recipe part pixel is near
                let key = (px_part[j] as usize > n_recipe, pixel_dist(w, h, j, u, v), px_part[j], j);
                if best.map_or(true, |bk| {
                    key.0 < bk.0 || (key.0 == bk.0 && (key.1 < bk.1 || (key.1 == bk.1 && (key.2, key.3) < (bk.2, bk.3))))
                }) {
                    best = Some(key);
                }
            }
        }
        best.map(|b| b.3)
    };
    // the one part of body b whose own smoothed outline holds (u, v), when parts meet near pixel i
    let claim = |b: u32, i: usize, u: f64, v: f64| -> Option<u16> {
        if body_parts[b as usize - 1].len() < 2 {
            return None;
        }
        let (px, py) = ((i % w) as i64, (i / w) as i64);
        // nearby parts in ascending order: a small sorted vec instead of a BTreeSet, which
        // allocates a node per insert; the iteration order is the same, so the result is unchanged
        let mut near: Vec<u16> = Vec::new();
        for y in (py - reach).max(0)..=(py + reach).min(h as i64 - 1) {
            for x in (px - reach).max(0)..=(px + reach).min(w as i64 - 1) {
                let j = x as usize + y as usize * w;
                if lab[j] == b {
                    near.push(px_part[j]);
                }
            }
        }
        near.sort_unstable();
        near.dedup();
        if near.len() < 2 {
            return None;
        }
        let hit: Vec<u16> = near.into_iter().filter(|&p| inside(&part_loops[&(b, p)], u, v)).collect();
        if hit.len() < 2 {
            return hit.first().copied();
        }
        // on a shared outline (or where outlines overlap): the part that holds the point
        // strictly, else the lower part, so a shared line is not split pixel by pixel
        let strict: Vec<u16> = hit.iter().copied().filter(|&p| edge_dist(&part_loops[&(b, p)], u, v) > 1e-9).collect();
        Some(if strict.len() == 1 { strict[0] } else { hit[0] })
    };
    // Columns are independent: every captured state is read-only and each column writes one
    // slot, so the column range splits across worker threads and the owner map is identical
    // for any thread count. Each worker returns its own rows (merged back in order below);
    // workers are spawned only when the grid is big enough to amortise the spawn.
    let body = |zlo: usize, zhi: usize| -> Vec<u32> {
        if zhi <= zlo {
            return Vec::new();
        }
        let mut out = vec![u32::MAX; cw * (zhi - zlo)];
        for z in zlo..zhi {
            for x in 0..cw {
                let (u, v) = col_at(x, z, sc);
                let i = x / scale + (h - 1 - z / scale) * w;
                if dropped[i] {
                    continue;
                }
                let c = lab[i];
                let b = if c != 0 && in_box((c - 1) as usize, u, v) && inside(&unions[c as usize - 1], u, v) {
                    c
                } else if let Some(b) = (1..=nb as u32).find(|&b| b != c && in_box((b - 1) as usize, u, v) && inside(&unions[b as usize - 1], u, v)) {
                    b
                } else {
                    continue;
                };
                let base = if b == c { Some(i) } else { nearest(b, i, u, v, None) };
                let own = match (claim(b, i, u, v), base) {
                    (Some(p), Some(j)) if px_part[j] != p => nearest(b, i, u, v, Some(p)).or(base),
                    _ => base,
                };
                if let Some(j) = own {
                    out[x + cw * (z - zlo)] = j as u32;
                }
            }
        }
        out
    };
    let col_px;
    let workers = if cw * ch >= 4096 { 3 } else { 1 };
    if workers == 1 {
        col_px = body(0, ch);
    } else {
        let merged = std::thread::scope(|s| {
            let mut handles = Vec::new();
            for t in 1..workers {
                let zlo = (t * ch) / workers;
                let zhi = ((t + 1) * ch) / workers;
                let b = &body;
                handles.push(s.spawn(move || b(zlo, zhi)));
            }
            let mut parts = vec![body(0, ch / workers)];
            for jh in handles {
                parts.push(jh.join().expect("colpx worker panicked"));
            }
            let mut all = Vec::with_capacity(cw * ch);
            for p in parts {
                all.extend_from_slice(&p);
            }
            all
        });
        col_px = merged;
    }
    col_px
}

/// Smooth-mode half-thickness of every column owned by part `pi1` (see `part_geometry`): the
/// profiles use the part's own smoothed loops, worked out per 4-connected blob of the part.
#[allow(clippy::too_many_arguments)]
fn part_geometry_smooth(px_part: &[u16], w: usize, h: usize, scale: usize, k: usize, soften: f64, pi1: u16, spec: &PartSpec, col_px: &[u32], hh: &mut [f64]) {
    let cw = w * scale;
    let sc = scale as f64;
    let mask: Vec<bool> = px_part.iter().map(|&p| p == pi1).collect();
    let mask16: Vec<u16> = mask.iter().map(|&b| b as u16).collect();
    let (blob, nblob) = front_components(w, h, &mask16);
    let (loops, paths) = loops_of(&mask, w, h, None, k, soften);
    // Blob of each loop: the pixel left of (inside) its first unit edge on the pixel path.
    let mut blob_loops: Vec<Vec<Loop>> = vec![Vec::new(); nblob];
    for (lp, path) in loops.iter().zip(paths) {
        let (a, b) = (path[0], path[1]);
        let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        let (dx, dy) = ((b.0 - a.0) / len, (b.1 - a.1) / len);
        let (u, v) = (a.0 + 0.5 * dx - 0.5 * dy, a.1 + 0.5 * dy + 0.5 * dx);
        let i = u.floor() as usize + (h - 1 - v.floor() as usize) * w;
        blob_loops[blob[i] as usize - 1].push(lp.clone());
    }
    let cols: Vec<(usize, usize, usize)> = (0..col_px.len())
        .filter(|&k| col_px[k] != u32::MAX && px_part[col_px[k] as usize] == pi1)
        .map(|k| (k % cw, k / cw, blob[col_px[k] as usize] as usize - 1))
        .collect();

    let need_e = matches!(spec.shape, Shape::Dome { .. } | Shape::Rim { .. } | Shape::Puff { .. });
    // A column the body union gives this part but that lies outside the part's own smoothed loops
    // (a cut stair corner at a part border) counts as on the part's edge.
    let ins: Vec<bool> = cols.iter().map(|&(x, z, _)| { let p = col_at(x, z, sc); inside(&loops, p.0, p.1) }).collect();
    let e: Vec<f64> = if need_e {
        cols.iter()
            .zip(&ins)
            .map(|(&(x, z, _), &i)| {
                let p = col_at(x, z, sc);
                if i { edge_dist(&loops, p.0, p.1) } else { 0.0 }
            })
            .collect()
    } else {
        Vec::new()
    };
    let emax = e.iter().cloned().fold(0.0, f64::max);

    // per blob: pixel centres, slice normal, ball centre and radius
    let mut centres: Vec<Vec<(f64, f64)>> = vec![Vec::new(); nblob];
    for py in 0..h {
        for px in 0..w {
            if mask[px + py * w] {
                centres[blob[px + py * w] as usize - 1].push((px as f64 + 0.5, (h - py) as f64 - 0.5));
            }
        }
    }
    let axis = match &spec.shape {
        Shape::Roll { axis, .. } | Shape::Blade { axis, .. } => Some(*axis),
        _ => None,
    };
    let n_dir: Vec<(f64, f64)> = centres
        .iter()
        .map(|c| {
            let ax = match axis {
                Some(Axis::X) => (1.0, 0.0),
                Some(Axis::Z) => (0.0, 1.0),
                _ => principal_axis(c),
            };
            (-ax.1, ax.0)
        })
        .collect();
    let balls: Vec<((f64, f64), f64)> = blob_loops
        .iter()
        .map(|ls| {
            // area centroid of the smoothed blob (hole loops have negative area)
            let (mut a, mut cx, mut cy) = (0.0, 0.0, 0.0);
            for lp in ls {
                let n = lp.len();
                for i in 0..n {
                    let (p, q) = (lp[i], lp[(i + 1) % n]);
                    let cr = p.0 * q.1 - q.0 * p.1;
                    a += cr;
                    cx += (p.0 + q.0) * cr;
                    cy += (p.1 + q.1) * cr;
                }
            }
            let c = (cx / (3.0 * a), cy / (3.0 * a));
            let far = ls.iter().flatten().map(|p| ((p.0 - c.0).powi(2) + (p.1 - c.1).powi(2)).sqrt()).fold(0.0, f64::max);
            (c, far)
        })
        .collect();
    // The slice through p along n, cut exactly where the line meets the blob's smoothed loops
    // (Plan 2 walks in steps of 1/(4 scale); on smooth outlines the exact cut keeps the profile
    // within half a voxel).
    let slice = |p: (f64, f64), b: usize| -> (f64, f64) {
        let n = n_dir[b];
        let (mut t1, mut t0) = (f64::INFINITY, f64::NEG_INFINITY);
        for lp in &blob_loops[b] {
            for i in 0..lp.len() {
                let (a, c) = (lp[i], lp[(i + 1) % lp.len()]);
                let (ex, ey) = (c.0 - a.0, c.1 - a.1);
                let den = n.0 * ey - n.1 * ex;
                if den.abs() < 1e-12 {
                    continue;
                }
                // p + t n = a + s e
                let (qx, qy) = (a.0 - p.0, a.1 - p.1);
                let t = (qx * ey - qy * ex) / den;
                let sg = (qx * n.1 - qy * n.0) / den;
                if !(-1e-12..=1.0 + 1e-12).contains(&sg) {
                    continue;
                }
                if t >= 0.0 {
                    t1 = t1.min(t);
                }
                if t <= 0.0 {
                    t0 = t0.max(t);
                }
            }
        }
        if !t1.is_finite() || !t0.is_finite() {
            return (0.0, 0.0);
        }
        (-(t0 + t1) / 2.0, (t1 - t0) / 2.0)
    };
    // outside the part's own loops a roll/blade column sits on the slice's end: the edge thickness
    let slice_at = |p: (f64, f64), b: usize, i: bool| -> (f64, f64) { if i { slice(p, b) } else { (1.0, 1.0) } };
    for (k, &(x, z, b)) in cols.iter().enumerate() {
        let p = col_at(x, z, sc);
        hh[x + cw * z] = profile(&spec.shape, || slice_at(p, b, ins[k]), || e[k], emax, || (p, balls[b])).max(0.5 / sc);
    }
}

/// Half-thickness of one column for a shape. `slice` gives (offset, half length) across the part,
/// `e` the boundary distance, `ball` (point, (centre, radius)).
fn profile(
    shape: &Shape,
    slice: impl Fn() -> (f64, f64),
    e: impl Fn() -> f64,
    emax: f64,
    ball: impl Fn() -> ((f64, f64), ((f64, f64), f64)),
) -> f64 {
    match shape {
        Shape::Slab { thickness } => thickness / 2.0,
        Shape::Box { depth } => depth / 2.0,
        Shape::Roll { radius, .. } => {
            let (dv, r) = slice();
            let rr = radius.unwrap_or(r);
            (rr * rr - dv * dv).max(0.0).sqrt()
        }
        Shape::Blade { spine, edge, .. } => {
            let (dv, r) = slice();
            let f = if r > 0.0 { 1.0 - dv.abs() / r } else { 0.0 };
            (edge + (spine - edge) * f) / 2.0
        }
        Shape::Dome { centre, rim, falloff } => {
            let t = if emax > 0.0 { e() / emax } else { 0.0 };
            (rim + (centre - rim) * (1.0 - (1.0 - t).powf(*falloff))) / 2.0
        }
        Shape::Ball { radius } => {
            let (p, (cen, r)) = ball();
            let rr = radius.unwrap_or(r);
            (rr * rr - (p.0 - cen.0).powi(2) - (p.1 - cen.1).powi(2)).max(0.0).sqrt()
        }
        Shape::Rim { width, rim, inner } => (if e() <= *width { *rim } else { *inner }) / 2.0,
        // a stand-in: `build` replaces the columns of a crate with its cuboid
        Shape::Crate { .. } => 0.0,
        Shape::Puff { depth } => {
            let t = if emax > 0.0 { (e() / emax).clamp(0.0, 1.0) } else { 0.0 };
            depth.unwrap_or(2.0 * emax) / 2.0 * (1.0 - (1.0 - t) * (1.0 - t)).sqrt()
        }
    }
}

fn part_info(s: &Sprite, px_part: &[u16], dark_line: &[bool], pi1: u16, name: &str, mode: ColourMode, bridge: bool) -> PartInfo {
    let (w, h) = (s.w, s.h);
    let mut count: BTreeMap<[u8; 3], usize> = BTreeMap::new();
    let mut tones: Vec<([u8; 3], f64, f64)> = Vec::new(); // (rgb, u, v) of every part pixel
    for py in 0..h {
        for px in 0..w {
            if px_part[px + py * w] != pi1 || dark_line[px + py * w] {
                continue;
            }
            let p = s.px[px + py * w];
            let c = [p[0], p[1], p[2]];
            if c != [0, 0, 0] {
                *count.entry(c).or_insert(0) += 1;
            }
            tones.push((c, px as f64 + 0.5, (h - py) as f64 - 0.5));
        }
    }
    // The flat part colour is the part's representative tone: of the part's own colours (black and
    // dark-outline pixels left out), the one with the smallest sum of colour distances to the part's
    // mean colour in each gate block (8 x 8 cells of the 32-row picture, h / 4 sprite pixels; ties: the
    // lower colour). Shading averages out within a block and every block counts once, so a part
    // shaded with many dark pixels is not pulled toward its darkest (often most common) tone.
    let colour = if bridge {
        [0, 0, 0]
    } else {
        // mean colour of the part in each gate block (8 x 8 cells of the 32-row picture = h / 4 px)
        let bs = (h / 4).max(1);
        let (bw, bh) = (w.div_ceil(bs), h.div_ceil(bs));
        let mut sums = vec![([0.0f64; 3], 0usize); bw * bh];
        for &(c, u, v) in &tones {
            if c == [0, 0, 0] {
                continue;
            }
            let (px, py) = (u as usize, h - 1 - v as usize);
            let s = &mut sums[px / bs + (py / bs) * bw];
            for k in 0..3 {
                s.0[k] += c[k] as f64;
            }
            s.1 += 1;
        }
        let means: Vec<[f64; 3]> = sums.iter().filter(|s| s.1 > 0).map(|s| s.0.map(|x| x / s.1 as f64)).collect();
        let mut best: Option<([u8; 3], f64)> = None;
        for c in count.keys() {
            let d: f64 = means.iter().map(|m| (0..3).map(|k| (c[k] as f64 - m[k]).abs()).sum::<f64>()).sum();
            if best.is_none_or(|b| d < b.1) {
                best = Some((*c, d));
            }
        }
        best.map(|b| b.0).unwrap_or([0, 0, 0])
    };
    let mut gradient = None;
    if mode == ColourMode::Gradient && count.len() >= 2 {
        let total: usize = count.values().sum();
        let mean = count.iter().map(|(&c, &n)| luma(c) * n as f64).sum::<f64>() / total as f64;
        // most frequent, ties toward the extreme (lo: lower L, hi: higher L)
        let mut lo: Option<([u8; 3], usize)> = None;
        let mut hi: Option<([u8; 3], usize)> = None;
        for (&c, &n) in &count {
            let l = luma(c);
            if l < mean {
                if lo.map_or(true, |(b, bn)| n > bn || (n == bn && l < luma(b))) {
                    lo = Some((c, n));
                }
            } else if hi.map_or(true, |(b, bn)| n > bn || (n == bn && l > luma(b))) {
                hi = Some((c, n));
            }
        }
        if let (Some((lo, _)), Some((hi, _))) = (lo, hi) {
            let (ll, lh) = (luma(lo), luma(hi));
            let ts: Vec<f64> = tones.iter().map(|t| ((luma(t.0) - ll) / (lh - ll)).clamp(0.0, 1.0)).collect();
            gradient = Some(Gradient { lo, hi, plane: fit_plane(&tones, &ts) });
        }
    }
    PartInfo { name: name.to_string(), colour, gradient }
}

/// Least squares t = a + b*u + c*v.
fn fit_plane(pts: &[([u8; 3], f64, f64)], t: &[f64]) -> [f64; 3] {
    let n = pts.len() as f64;
    let mu = pts.iter().map(|p| p.1).sum::<f64>() / n;
    let mv = pts.iter().map(|p| p.2).sum::<f64>() / n;
    let mt = t.iter().sum::<f64>() / n;
    let (mut suu, mut suv, mut svv, mut stu, mut stv) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for (p, &tt) in pts.iter().zip(t) {
        let (du, dv, dt) = (p.1 - mu, p.2 - mv, tt - mt);
        suu += du * du;
        suv += du * dv;
        svv += dv * dv;
        stu += dt * du;
        stv += dt * dv;
    }
    let det = suu * svv - suv * suv;
    let (b, c) = if det.abs() > 1e-9 * (suu * svv).max(1e-12) {
        ((stu * svv - stv * suv) / det, (stv * suu - stu * suv) / det)
    } else if suu > 1e-9 {
        (stu / suu, 0.0)
    } else if svv > 1e-9 {
        (0.0, stv / svv)
    } else {
        (0.0, 0.0)
    };
    [mt - b * mu - c * mv, b, c]
}

/// Colour distance within which a crate cell takes a colour another cell already has.
const CELL_MERGE: u32 = 36;

/// A crate face without counted pixels takes a sibling face's colour; with colour cells, every
/// cell of a drawn face takes one of the sprite's own colours: the pixel colour of the cell
/// nearest to the cell's mean, or a colour an earlier cell took when that is within `CELL_MERGE`
/// of the mean (cells in face, row, column order). A cell without pixels has the face's colour.
fn crate_colours(s: &Sprite, px_part: &[u16], ignore: &[bool], cr: &mut Crate, parts: &mut [PartInfo]) {
    let (w, h) = (s.w, s.h);
    let counted = |i: usize| !ignore[i] && s.px[i][3] > 0 && s.px[i][0] as u32 + s.px[i][1] as u32 + s.px[i][2] as u32 > 0;
    let has: Vec<bool> = cr.parts.iter().map(|&p| (0..w * h).any(|i| px_part[i] == p && counted(i))).collect();
    if let Some(src) = (0..3).find(|&a| has[a]) {
        let from = parts[cr.parts[src] as usize - 1].clone();
        for a in (0..3).filter(|&a| !has[a]) {
            let name = parts[cr.parts[a] as usize - 1].name.clone();
            parts[cr.parts[a] as usize - 1] = PartInfo { name, ..from.clone() };
        }
    }
    if cr.cells.iter().all(|&n| n == 1) {
        return;
    }
    let near = (cr.near[0], cr.near[1]);
    let d = cr.edge.map(|e| (e[0], e[1]));
    let mut cell_px: [Vec<Vec<[u8; 3]>>; 3] =
        [0, 1, 2].map(|a| { let (j, k) = Crate::others(a); vec![Vec::new(); cr.cells[j] * cr.cells[k]] });
    for py in 0..h {
        for px in 0..w {
            let i = px + py * w;
            if !cr.parts.contains(&px_part[i]) || !counted(i) {
                continue;
            }
            let (a, sj, sk) = crate_sector((px as f64 + 0.5, (h - py) as f64 - 0.5), near, &d);
            let (j, k) = Crate::others(a);
            let mut sc = [0.0; 3];
            sc[j] = sj;
            sc[k] = sk;
            cell_px[a][cr.cell(a, sc)].push([s.px[i][0], s.px[i][1], s.px[i][2]]);
        }
    }
    let dist = |c: [u8; 3], m: [f64; 3]| (0..3).map(|k| (c[k] as f64 - m[k]).abs()).sum::<f64>();
    let mut palette: Vec<[u8; 3]> = Vec::new();
    for a in 0..3 {
        let face = parts[cr.parts[a] as usize - 1].colour;
        let mut out = Vec::with_capacity(cell_px[a].len());
        for px in &cell_px[a] {
            if px.is_empty() {
                out.push(face);
                continue;
            }
            let n = px.len() as f64;
            let mean = [0, 1, 2].map(|k| px.iter().map(|c| c[k] as f64).sum::<f64>() / n);
            let nearest = |list: &[[u8; 3]]| list.iter().copied().fold(None, |b: Option<[u8; 3]>, c| match b {
                Some(b) if dist(b, mean) <= dist(c, mean) => Some(b),
                _ => Some(c),
            });
            let col = match nearest(&palette) {
                Some(c) if dist(c, mean) <= CELL_MERGE as f64 => c,
                _ => {
                    let c = nearest(px).expect("cell has pixels");
                    palette.push(c);
                    c
                }
            };
            out.push(col);
        }
        cr.cell_colour[a] = out;
    }
}

pub fn build(s: &Sprite, r: &Recipe) -> Result<Solid, String> {
    if s.w == 0 || s.h == 0 {
        return Err("sprite is empty".to_string());
    }
    let (w, h, scale) = (s.w, s.h, r.scale);
    let m = crate::perf!("s0-regions", {
        let m = regions_of(s, r)?;
        let reg_part = assign(r, &m)?;
        (m, reg_part)
    });
    let (m, reg_part) = m;
    let mut px_part: Vec<u16> = m.id.iter().map(|&k| if k == 0 { 0 } else { reg_part[k as usize - 1] }).collect();
    let dropped: Vec<bool> = m.id.iter().map(|&k| k != 0 && reg_part[k as usize - 1] == 0).collect();
    // a dark (not pure black) outline counts like black: not scored, not a part colour
    let dark_line: Vec<bool> = m.outline.iter().map(|&o| o && r.outline_dark > 0).collect();
    let ignore: Vec<bool> = dropped.iter().zip(&dark_line).map(|(&a, &b)| a || b).collect();
    let mut specs = r.parts.clone();
    if r.pieces == Pieces::One {
        bridge(&m, &dropped, &mut px_part, &mut specs, r.parts.len())?;
    }
    let (cw, ch) = (w * scale, h * scale);
    // smooth outlines work in the picture's pixel-art blocks (a 2x upscale smooths like its 1x)
    let (lab, nb, mut col_px, hh) = crate::perf!("s0-geometry", {
        let k = crate::perf!("s0-blockfactor", block_factor(w, h, |i, j| s.px[i] == s.px[j]));
        let (lab, nb) = crate::perf!("s0-front", front_components(w, h, &px_part));
        let col_px: Vec<u32> = crate::perf!("s0-colpx", if r.smooth {
            smooth_owners(s, &px_part, &dropped, &dark_line, &lab, nb, scale, r.parts.len(), k, r.soften)
        } else {
            (0..cw * ch)
                .map(|k| {
                    let i = (k % cw) / scale + (h - 1 - (k / cw) / scale) * w;
                    if px_part[i] != 0 { i as u32 } else { u32::MAX }
                })
                .collect()
        });
        let hh = crate::perf!("s0-partgeo", {
            let mut hh = vec![0.0f64; cw * ch];
            for (pi, spec) in specs.iter().enumerate() {
                if r.smooth {
                    part_geometry_smooth(&px_part, w, h, scale, k, r.soften, pi as u16 + 1, spec, &col_px, &mut hh);
                } else {
                    part_geometry(&px_part, w, h, scale, pi as u16 + 1, spec, &mut hh);
                }
            }
            hh
        });
        (lab, nb, col_px, hh)
    });
    // crates: fit the drawn box, give each drawn face its own part, and take the part's columns back
    // (the cuboid fills them below)
    let bridge_at = (specs.len() > r.parts.len()).then_some(r.parts.len());
    let mut fits: Vec<(CrateFit, [u16; 3], u16, usize, u32, usize, Option<usize>)> = Vec::new();
    crate::perf!("s0-crate", for pi in 0..r.parts.len() {
        let Shape::Crate { cells, front } = specs[pi].shape else { continue };
        let pi1 = pi as u16 + 1;
        let name = specs[pi].name.clone();
        let mask: Vec<bool> = px_part.iter().map(|&p| p == pi1).collect();
        let anchor = mask.iter().position(|&b| b).expect("a part has pixels");
        let body = lab[anchor];
        if (0..w * h).any(|i| (lab[i] == body) != mask[i]) {
            return Err(format!("part {name}: a crate must be one connected piece and the only part of its body"));
        }
        let skip: Vec<bool> = (0..w * h).map(|i| dark_line[i] || s.px[i][0] as u32 + s.px[i][1] as u32 + s.px[i][2] as u32 == 0).collect();
        let fit = crate_fit(s, &mask, &skip, &name, front.is_some())?;
        // face pair a shows between the other two edges: name it by where it is drawn
        let mid: Vec<(f64, f64)> = (0..3)
            .map(|a| {
                let (j, k) = Crate::others(a);
                (fit.near.0 + (fit.d[j].0 + fit.d[k].0) / 2.0, fit.near.1 + (fit.d[j].1 + fit.d[k].1) / 2.0)
            })
            .collect();
        let top = (0..3).fold(0, |b, a| if mid[a].1 > mid[b].1 { a } else { b });
        let left = (0..3).filter(|&a| a != top).fold(usize::MAX, |b, a| if b == usize::MAX || mid[a].0 < mid[b].0 { a } else { b });
        let mut ids = [pi1; 3];
        for a in 0..3 {
            let face = if a == top { "top" } else if a == left { "left" } else { "right" };
            if a == 0 {
                specs[pi].name = format!("{name} {face}");
            } else {
                let mut sp = specs[pi].clone();
                sp.name = format!("{name} {face}");
                specs.push(sp);
                ids[a] = specs.len() as u16;
            }
        }
        for c in col_px.iter_mut() {
            if *c != u32::MAX && mask[*c as usize] {
                *c = u32::MAX;
            }
        }
        for py in 0..h {
            for px in 0..w {
                if mask[px + py * w] {
                    px_part[px + py * w] = ids[crate_sector((px as f64 + 0.5, (h - py) as f64 - 0.5), fit.near, &fit.d).0];
                }
            }
        }
        let front = front.map(|side| match side {
            crate::recipe::Front::Left => left,
            crate::recipe::Front::Right => 3 - top - left,
        });
        fits.push((fit, ids, body as u16, cells, anchor as u32, top, front));
    });
    let max_shift = specs.iter().map(|p| p.shift.abs()).fold(0.0, f64::max);
    let crate_half = fits.iter().map(|f| f.0.z.iter().sum::<f64>() / 2.0).fold(0.0, f64::max);
    let hmax = (hh.iter().cloned().fold(0.0, f64::max) + max_shift).max(crate_half);
    let d = 2 * (hmax * scale as f64).ceil() as usize + 2;
    let y_mid = (d / 2) as f64;
    let mut part = crate::perf!("s0-fill", {
        let mut part = vec![0u16; cw * d * ch];
        for z in 0..ch {
            for x in 0..cw {
                let src = col_px[x + cw * z];
                if src == u32::MAX {
                    continue;
                }
                let pi1 = px_part[src as usize];
                let (hv, shift) = (hh[x + cw * z], specs[pi1 as usize - 1].shift);
                for y in 0..d {
                    let c = ((y as f64 + 0.5) - y_mid) / scale as f64 - shift;
                    if c.abs() <= hv + 1e-9 {
                        part[x + cw * (y + d * z)] = pi1;
                    }
                }
            }
        }
        part
    });
    // the cuboids, centred in depth on the sprite plane
    let mut crates: Vec<Crate> = Vec::new();
    crate::perf!("s0-cratefill", for (fit, ids, body, cells, anchor, lid, front) in fits {
        let near = [fit.near.0, fit.near.1, -fit.z.iter().sum::<f64>() / 2.0];
        let edge = [0, 1, 2].map(|i| [fit.d[i].0, fit.d[i].1, fit.z[i]]);
        let len = edge.map(|e| (e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt());
        let longest = len.iter().cloned().fold(0.0, f64::max);
        let cr = Crate {
            parts: ids,
            body,
            lid,
            front,
            near,
            edge,
            cells: len.map(|l| ((cells as f64 * l / longest).round() as usize).max(1)),
            cell_colour: [Vec::new(), Vec::new(), Vec::new()],
        };
        for z in 0..ch {
            for x in 0..cw {
                let i = x / scale + (h - 1 - z / scale) * w;
                if col_px[x + cw * z] != u32::MAX || dropped[i] {
                    continue;
                }
                let (u, v) = col_at(x, z, scale as f64);
                let mut any = false;
                for y in 0..d {
                    let t = ((y as f64 + 0.5) - y_mid) / scale as f64;
                    let sc = cr.coords([u, v, t]);
                    if sc.iter().all(|&c| (0.0..=1.0).contains(&c)) {
                        part[x + cw * (y + d * z)] = ids[cr.nearest_pair(sc)];
                        any = true;
                    }
                }
                if any {
                    col_px[x + cw * z] = if ids.contains(&px_part[i]) { i as u32 } else { anchor };
                }
            }
        }
        crates.push(cr);
    });
    // bodies
    let mut body = vec![0u16; part.len()];
    let mut body_px: Vec<(usize, Vec<u16>)> = Vec::new();
    let bodies;
    crate::perf!("s0-body", {
    if r.pieces == Pieces::One {
        for (b, p) in body.iter_mut().zip(&part) {
            if *p != 0 {
                *b = 1;
            }
        }
        bodies = 1;
    } else {
        bodies = nb;
        let mut px_regions: Vec<(usize, BTreeSet<u16>)> = vec![(0, BTreeSet::new()); nb];
        for (i, &l) in lab.iter().enumerate() {
            if l != 0 {
                let e = &mut px_regions[l as usize - 1];
                e.0 += 1;
                if m.id[i] != 0 {
                    e.1.insert(m.id[i]);
                }
            }
        }
        body_px = px_regions.into_iter().map(|(c, ids)| (c, ids.into_iter().collect())).collect();
        for z in 0..ch {
            for x in 0..cw {
                let src = col_px[x + cw * z];
                if src == u32::MAX {
                    continue;
                }
                let l = lab[src as usize] as u16;
                for y in 0..d {
                    let i = x + cw * (y + d * z);
                    if part[i] != 0 {
                        body[i] = l;
                    }
                }
            }
        }
    }
    });
    let parts = crate::perf!("s0-info", {
        let mut parts: Vec<PartInfo> = specs
            .iter()
            .enumerate()
            .map(|(pi, sp)| part_info(s, &px_part, &dark_line, pi as u16 + 1, &sp.name, r.colour, bridge_at == Some(pi)))
            .collect();
        for cr in crates.iter_mut() {
            crate_colours(s, &px_part, &ignore, cr, &mut parts);
        }
        parts
    });
    let so = crate::perf!("s0-solid", {
        let so = Solid {
            w: cw,
            d,
            h: ch,
            scale,
            y_mid,
            part,
            body,
            parts,
            bodies,
            px_part,
            dropped,
            ignore,
            body_px,
            smooth: r.smooth,
            col_px,
            crates,
            soften: r.soften,
        };
        if r.pieces == Pieces::One && components(&so) != 1 {
            return Err("parts do not touch in depth (check shift)".to_string());
        }
        so
    });
    Ok(so)
}

/// The voxel columns over every sprite pixel are filled exactly where the pixel is a body pixel
/// (or a bridge pixel), and the voxels belong to that pixel's part. In smooth mode: a body or
/// bridge pixel has at least half of its columns filled, a transparent pixel at most half, and
/// every column holds one part (black outline pixels that are not bridges are not checked).
pub fn front_ok(so: &Solid, s: &Sprite, m: &RegionMap) -> Result<(), String> {
    let (w, h, sc) = (s.w, s.h, so.scale);
    if (so.w, so.h) != (w * sc, h * sc) || so.px_part.len() != w * h || so.dropped.len() != w * h || m.id.len() != w * h {
        return Err("front: solid and sprite sizes differ".to_string());
    }
    if so.smooth {
        return front_majority(so, s, m);
    }
    let is_crate = |p: u16| Crate::of_part(&so.crates, p).is_some();
    for py in 0..h {
        for px in 0..w {
            let i = px + py * w;
            let p = so.px_part[i];
            if m.id[i] != 0 && p == 0 && !so.dropped[i] {
                return Err(format!("front: body pixel ({px},{py}) has no part"));
            }
            if m.id[i] == 0 && p != 0 && !(m.outline[i] && s.px[i][3] > 0) {
                return Err(format!("front: pixel ({px},{py}) is not body or outline but has a part"));
            }
            // a crate is a cuboid fitted to its drawing, not a copy of its pixels: `build` checked the fit
            if is_crate(p) {
                continue;
            }
            for dz in 0..sc {
                for dx in 0..sc {
                    let (x, z) = (px * sc + dx, (h - 1 - py) * sc + dz);
                    let mut filled = 0;
                    if (0..so.d).any(|y| is_crate(so.part[x + so.w * (y + so.d * z)])) {
                        continue;
                    }
                    for y in 0..so.d {
                        let k = so.part[x + so.w * (y + so.d * z)];
                        if k != 0 {
                            filled += 1;
                            if k != p {
                                return Err(format!("front: voxel ({x},{y},{z}) is in the wrong part"));
                            }
                        }
                    }
                    if (p != 0) != (filled > 0) {
                        return Err(format!("front: column ({x},{z}) of pixel ({px},{py}) has {filled} voxels, part {p}"));
                    }
                }
            }
        }
    }
    Ok(())
}

/// Pixel majority. On a picture made of k x k blocks (`block_factor`) the outlines are smoothed
/// in blocks, so a pixel also passes when its whole block holds the majority.
fn front_majority(so: &Solid, s: &Sprite, m: &RegionMap) -> Result<(), String> {
    let (w, h, sc) = (s.w, s.h, so.scale);
    let k = block_factor(w, h, |i, j| s.px[i] == s.px[j]);
    let is_crate = |p: u16| Crate::of_part(&so.crates, p).is_some();
    let crate_column = |x: usize, z: usize| (0..so.d).any(|y| is_crate(so.part[x + so.w * (y + so.d * z)]));
    let column_filled = |x: usize, z: usize| -> Result<bool, String> {
        let mut first = 0u16;
        for y in 0..so.d {
            let p = so.part[x + so.w * (y + so.d * z)];
            if p != 0 {
                if first != 0 && p != first && !(is_crate(p) && is_crate(first)) {
                    return Err(format!("front: column ({x},{z}) holds two parts"));
                }
                first = p;
            }
        }
        Ok(first != 0)
    };
    // filled fraction of each k x k block (index: block of the pixel)
    let (bw, bh) = (w / k, h / k);
    let mut block_f = vec![0.0f64; bw * bh];
    if k > 1 {
        for (b, f) in block_f.iter_mut().enumerate() {
            let (bx, by) = (b % bw, b / bw);
            let mut n = 0usize;
            for z in (h - (by + 1) * k) * sc..(h - by * k) * sc {
                for x in bx * k * sc..(bx + 1) * k * sc {
                    n += column_filled(x, z)? as usize;
                }
            }
            *f = n as f64 / (k * k * sc * sc) as f64;
        }
    }
    for py in 0..h {
        for px in 0..w {
            let i = px + py * w;
            let p = so.px_part[i];
            if m.id[i] != 0 && p == 0 && !so.dropped[i] {
                return Err(format!("front: body pixel ({px},{py}) has no part"));
            }
            if m.id[i] == 0 && p != 0 && !(m.outline[i] && s.px[i][3] > 0) {
                return Err(format!("front: pixel ({px},{py}) is not body or outline but has a part"));
            }
            let mut filled = 0usize;
            let mut in_crate = is_crate(p);
            for dz in 0..sc {
                for dx in 0..sc {
                    filled += column_filled(px * sc + dx, (h - 1 - py) * sc + dz)? as usize;
                    in_crate |= !so.crates.is_empty() && crate_column(px * sc + dx, (h - 1 - py) * sc + dz);
                }
            }
            // a crate is a cuboid fitted to its drawing, not a copy of its pixels (`build` checked the
            // fit), and softened outlines leave the pixels by design: the sprite gate scores both
            if in_crate || so.soften > 0.0 {
                if so.dropped[i] && filled > 0 {
                    return Err(format!("pixel ({px}, {py}) is dropped but has {filled} columns"));
                }
                continue;
            }
            let f = filled as f64 / (sc * sc) as f64;
            let fb = if k > 1 { block_f[px / k + (py / k) * bw] } else { f };
            if p != 0 && f < 0.5 && fb < 0.5 {
                return Err(format!("pixel ({px}, {py}) coverage {f:.2} < 0.5"));
            }
            if so.dropped[i] && filled > 0 {
                return Err(format!("pixel ({px}, {py}) is dropped but has {filled} columns"));
            }
            if s.px[i][3] == 0 && f > 0.5 && fb > 0.5 {
                return Err(format!("pixel ({px}, {py}) coverage {f:.2} > 0.5"));
            }
        }
    }
    Ok(())
}

/// 6-connected components over all filled voxels.
pub fn components(so: &Solid) -> usize {
    let (w, d, h) = (so.w, so.d, so.h);
    let mut seen = vec![false; so.part.len()];
    let mut n = 0;
    for start in 0..so.part.len() {
        if so.part[start] == 0 || seen[start] {
            continue;
        }
        n += 1;
        seen[start] = true;
        let mut stack = vec![start];
        while let Some(i) = stack.pop() {
            let (x, y, z) = (i % w, (i / w) % d, i / (w * d));
            let mut push = |j: usize| {
                if so.part[j] != 0 && !seen[j] {
                    seen[j] = true;
                    stack.push(j);
                }
            };
            if x > 0 {
                push(i - 1);
            }
            if x + 1 < w {
                push(i + 1);
            }
            if y > 0 {
                push(i - w);
            }
            if y + 1 < d {
                push(i + w);
            }
            if z > 0 {
                push(i - w * d);
            }
            if z + 1 < h {
                push(i + w * d);
            }
        }
    }
    n
}

/// Every voxel in the exact colour of the sprite pixel in front of it.
pub fn to_vox(so: &Solid, s: &Sprite) -> Result<VoxModel, String> {
    if so.w > 256 || so.d > 256 || so.h > 256 {
        return Err(format!("model size {}x{}x{} exceeds 256 per axis", so.w, so.d, so.h));
    }
    // a column takes the colour of its source pixel (the pixel in front of it in Plan 2 mode)
    let colour_at = |x: usize, z: usize| -> [u8; 3] {
        let p = s.px[so.col_px[x + so.w * z] as usize];
        [p[0], p[1], p[2]]
    };
    // a crate voxel takes the pixel its nearest face shows there (a hidden face copies the drawn
    // face opposite to it), or the face colour where that pixel is not a counted crate pixel
    let voxel_colour = |x: usize, y: usize, z: usize| -> [u8; 3] {
        let Some((cr, a)) = Crate::of_part(&so.crates, so.part[x + so.w * (y + so.d * z)]) else { return colour_at(x, z) };
        // The exposed voxel already projects onto the correct source texel.
        // Reprojecting its centre onto a slanted plane can skip one-pixel lines.
        if cr.front.is_some() && (y == 0 || so.part[x + so.w * (y - 1 + so.d * z)] == 0) {
            let i = x / so.scale + (s.h - 1 - z / so.scale) * s.w;
            if cr.parts.contains(&so.px_part[i]) && !so.ignore[i] && s.px[i][3] > 0 {
                let [r, g, b, _] = s.px[i];
                return [r, g, b];
            }
        }
        let sc = so.scale as f64;
        let mut c = cr.coords([(x as f64 + 0.5) / sc, (z as f64 + 0.5) / sc, ((y as f64 + 0.5) - so.y_mid) / sc]);
        if let Some(front) = cr.front {
            c = Crate::chest_coords(front, cr.lid, cr.edge.map(|e| [e[0], e[1]]), a, c);
        } else {
            c[a] = 0.0;
        }
        let p = cr.point(c);
        let (pu, pv) = (p[0].floor(), p[1].floor());
        if pu >= 0.0 && pv >= 0.0 && pu < s.w as f64 && pv < s.h as f64 {
            let i = pu as usize + (s.h - 1 - pv as usize) * s.w;
            let q = s.px[i];
            if cr.parts.contains(&so.px_part[i]) && !so.ignore[i] && q[3] > 0 {
                return [q[0], q[1], q[2]];
            }
        }
        so.parts[cr.parts[a] as usize - 1].colour
    };
    let mut cols: BTreeSet<[u8; 3]> = BTreeSet::new();
    for z in 0..so.h {
        for y in 0..so.d {
            for x in 0..so.w {
                if so.part[x + so.w * (y + so.d * z)] != 0 {
                    cols.insert(voxel_colour(x, y, z));
                }
            }
        }
    }
    if cols.len() > 255 {
        return Err(format!("sprite has {} colours (max 255)", cols.len()));
    }
    let list: Vec<[u8; 3]> = cols.into_iter().collect();
    let mut palette = [[0u8; 4]; 256];
    for (i, c) in list.iter().enumerate() {
        palette[i] = [c[0], c[1], c[2], 255];
    }
    let mut voxels = Vec::new();
    for z in 0..so.h {
        for y in 0..so.d {
            for x in 0..so.w {
                if so.part[x + so.w * (y + so.d * z)] != 0 {
                    let ci = list.binary_search(&voxel_colour(x, y, z)).unwrap() + 1;
                    voxels.push([x as u8, y as u8, z as u8, ci as u8]);
                }
            }
        }
    }
    Ok(VoxModel { size: [so.w as u32, so.d as u32, so.h as u32], voxels, palette, warnings: Vec::new() })
}

/// An 80 x 80 drawing of a 28 x 24 x 20 box seen from 35 degrees above and turned 40 degrees: the
/// top red, the two sides green and blue. Returns the sprite, the near corner and the three edges
/// (u, v, t) it was drawn from.
#[cfg(test)]
pub fn test_crate_sprite() -> (Sprite, (f64, f64), [[f64; 3]; 3]) {
    test_crate_drawing(80, [28.0, 24.0, 20.0], 40.0, 35.0, (40.0, 44.0))
}

/// A `size` x `size` drawing of a box `dims` (width, depth, height) seen from `pitch` degrees above and
/// turned `yaw` degrees, its near corner at `near`; faces coloured as `test_crate_sprite`.
#[cfg(test)]
pub fn test_crate_drawing(size: usize, dims: [f64; 3], yaw: f64, pitch: f64, near: (f64, f64)) -> (Sprite, (f64, f64), [[f64; 3]; 3]) {
    let (th, ph) = (yaw.to_radians(), pitch.to_radians());
    let e = [
        [dims[0] * th.cos(), dims[0] * th.sin() * ph.sin(), dims[0] * th.sin() * ph.cos()],
        [-dims[1] * th.sin(), dims[1] * th.cos() * ph.sin(), dims[1] * th.cos() * ph.cos()],
        [0.0, -dims[2] * ph.cos(), dims[2] * ph.sin()],
    ];
    let d = e.map(|v| (v[0], v[1]));
    let (w, h) = (size, size);
    let mut px = vec![[0u8, 0, 0, 0]; w * h];
    for py in 0..h {
        for x in 0..w {
            let (a, sj, sk) = crate_sector((x as f64 + 0.5, (h - py) as f64 - 0.5), near, &d);
            if sj <= 1.0 && sk <= 1.0 {
                // face pair 2 lies between the two level edges: the top
                px[x + py * w] = [[0, 255, 0, 255], [0, 0, 255, 255], [255, 0, 0, 255]][a];
            }
        }
    }
    (Sprite { w, h, px }, near, e)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recipe::parse_recipe;
    use crate::sprite::region_map;
    use crate::testutil::data_sprites;
    use crate::vox;

    /// Rows of chars: `.` transparent, `r g b` colours, `k` black, `a` dark red, `c` light red.
    fn sp(rows: &[&str]) -> Sprite {
        let h = rows.len();
        let w = rows[0].len();
        let mut px = Vec::new();
        for r in rows {
            assert_eq!(r.len(), w);
            for ch in r.chars() {
                px.push(match ch {
                    '.' => [0, 0, 0, 0],
                    'r' => [255, 0, 0, 255],
                    'g' => [0, 255, 0, 255],
                    'b' => [0, 0, 255, 255],
                    'k' => [0, 0, 0, 255],
                    'a' => [100, 0, 0, 255],
                    'c' => [200, 0, 0, 255],
                    'd' => [30, 20, 10, 255],
                    'm' => [150, 0, 0, 255],
                    o => panic!("bad char {o}"),
                });
            }
        }
        Sprite { w, h, px }
    }

    fn rc(scale: usize, extra: &str, parts: &str) -> Recipe {
        parse_recipe(&format!(r#"{{"voximesh_recipe":1,"scale":{scale}{extra},"parts":[{parts}]}}"#)).unwrap()
    }

    fn rest(shape: &str) -> String {
        format!(r#"{{"name":"p","rest":true,"recipe":{shape}}}"#)
    }

    fn rect(w: usize, h: usize) -> Sprite {
        let row = "r".repeat(w);
        sp(&vec![row.as_str(); h])
    }

    /// Filled voxels in column (x, z).
    fn depth(so: &Solid, x: usize, z: usize) -> usize {
        (0..so.d).filter(|&y| so.part[x + so.w * (y + so.d * z)] != 0).count()
    }

    fn checks(so: &Solid, s: &Sprite, r: &Recipe) {
        let m = regions_of(s, r).unwrap();
        front_ok(so, s, &m).unwrap();
        let v = to_vox(so, s).unwrap();
        let sprite_cols: BTreeSet<[u8; 3]> = s.px.iter().filter(|p| p[3] > 0).map(|p| [p[0], p[1], p[2]]).collect();
        let used: BTreeSet<usize> = v.voxels.iter().map(|x| x[3] as usize).collect();
        for u in used {
            let c = v.palette[u - 1];
            assert!(sprite_cols.contains(&[c[0], c[1], c[2]]), "palette colour not in sprite");
        }
    }

    #[test]
    fn crate_is_a_true_cuboid() {
        let (s, near, e) = test_crate_sprite();
        let r = rc(1, "", &rest(r#""crate""#));
        let so = build(&s, &r).unwrap();
        assert_eq!(so.crates.len(), 1);
        let c = &so.crates[0];
        // the edges are at right angles and all lead away from the camera
        for i in 0..3 {
            let j = (i + 1) % 3;
            let dot: f64 = (0..3).map(|k| c.edge[i][k] * c.edge[j][k]).sum();
            assert!(dot.abs() < 1e-9, "edges {i} and {j}: {dot}");
            assert!(c.edge[i][2] > 0.0);
        }
        // and they are the drawn box: 28, 24 and 20 px long, the near corner where it was drawn
        let mut len: Vec<f64> = c.edge.iter().map(|v| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()).collect();
        len.sort_by(|a, b| a.total_cmp(b));
        for (got, want) in len.iter().zip([20.0, 24.0, 28.0]) {
            assert!((got - want).abs() < 1.5, "lengths {len:?}");
        }
        assert!((c.near[0] - near.0).abs() < 0.75 && (c.near[1] - near.1).abs() < 0.75, "near {:?}", c.near);
        let deep: f64 = e.iter().map(|v| v[2]).sum();
        assert!((c.edge.iter().map(|v| v[2]).sum::<f64>() - deep).abs() < 1.5);
        // one part per drawn face, in the face's colour, named by where it is drawn
        let face = |n: &str| so.parts.iter().find(|p| p.name == format!("p {n}")).unwrap_or_else(|| panic!("no face {n}")).colour;
        assert_eq!((face("top"), face("left"), face("right")), ([255, 0, 0], [0, 255, 0], [0, 0, 255]));
        assert_eq!(so.parts.len(), 3);
        checks(&so, &s, &r);
        // the stage 0 voxels show the drawn faces, hidden faces the face opposite
        let v = to_vox(&so, &s).unwrap();
        let used: BTreeSet<u8> = v.voxels.iter().map(|x| x[3]).collect();
        assert_eq!(used.len(), 3);
    }

    #[test]
    fn crate_needs_a_box_drawing() {
        // a rectangle has four corners, a ring is not six-sided
        let e = build(&rect(8, 6), &rc(1, "", &rest(r#""crate""#))).err().unwrap();
        assert!(e.contains("part p: crate needs a box drawn in 3/4 view"), "{e}");
        let rows: Vec<String> = (0..24)
            .map(|y| (0..24).map(|x| if (5.0..=11.0).contains(&((x as f64 - 11.5).powi(2) + (y as f64 - 11.5).powi(2)).sqrt()) { 'r' } else { '.' }).collect())
            .collect();
        let refs: Vec<&str> = rows.iter().map(|s| s.as_str()).collect();
        let e = build(&sp(&refs), &rc(1, "", &rest(r#""crate""#))).err().unwrap();
        assert!(e.contains("crate needs a box drawn in 3/4 view"), "{e}");
        // a crate shares its body with no other part
        let (mut s, _, _) = test_crate_sprite();
        for p in s.px.iter_mut().filter(|p| p[1] == 255) {
            *p = [100, 0, 0, 255];
        }
        let parts = r#"{"name":"a","colours":["640000"],"recipe":"slab","thickness":1},{"name":"p","rest":true,"recipe":"crate"}"#;
        let e = build(&s, &rc(1, "", parts)).err().unwrap();
        assert!(e.contains("the only part of its body"), "{e}");
    }

    /// VXDBG-gated diagnostics: replays the property harness's documented worst cases through
    /// `crate_fit` (the VXPROP run prints them). Prints per-candidate detail; asserts nothing.
    /// The cases are re-generated with the harness's own splitmix64 sequence (the harness only
    /// prints near rounded to 2 decimals, which shifts the drawing enough to change the fit).
    #[test]
    fn crate_fit_dbg_worst_cases() {
        if std::env::var_os("VXDBG").is_none() {
            return;
        }
        struct Drng(u64);
        impl Drng {
            fn new(seed: u64) -> Drng {
                Drng(seed ^ 0xA555_5555_5555_5555)
            }
            fn next(&mut self) -> u64 {
                self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
                let mut z = self.0;
                z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                z ^ (z >> 31)
            }
            fn int(&mut self, lo: i64, hi: i64) -> i64 {
                lo + (self.next() % (hi - lo + 1) as u64) as i64
            }
            fn float(&mut self, lo: f64, hi: f64) -> f64 {
                lo + (hi - lo) * (self.next() as f64 / (u64::MAX as f64))
            }
        }
        // the harness's case generation, verbatim (tests/crate_props.rs)
        let edges2d = |dims: [f64; 3], yaw: f64, pitch: f64| -> [[f64; 2]; 3] {
            let (th, ph) = (yaw.to_radians(), pitch.to_radians());
            [
                [dims[0] * th.cos(), dims[0] * th.sin() * ph.sin()],
                [-dims[1] * th.sin(), dims[1] * th.cos() * ph.sin()],
                [0.0, -dims[2] * ph.cos()],
            ]
        };
        let extent = |dims: [f64; 3], yaw: f64, pitch: f64| -> ([f64; 2], [f64; 2]) {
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
        };
        // find the case with the wanted dims in one size's generation sequence
        let find = |size: usize, seed: u64, want: [i64; 3]| -> ([f64; 3], f64, f64, [f64; 2]) {
            let mut rng = Drng::new(seed);
            let room = size as f64 - 2.0;
            for _ in 0..20000 {
                let dims = [rng.int(8, 64) as f64, rng.int(8, 64) as f64, rng.int(8, 64) as f64];
                let yaw = rng.float(10.0, 80.0);
                let pitch = rng.float(10.0, 80.0);
                let (lo, hi) = extent(dims, yaw, pitch);
                if hi[0] - lo[0] > room || hi[1] - lo[1] > room {
                    continue;
                }
                let near = [
                    rng.float(1.0 - lo[0], size as f64 - 1.0 - hi[0]),
                    rng.float(1.0 - lo[1], size as f64 - 1.0 - hi[1]),
                ];
                if [dims[0] as i64, dims[1] as i64, dims[2] as i64] == want {
                    return (dims, yaw, pitch, near);
                }
            }
            panic!("no case with dims {want:?} at {size} px");
        };
        let cases: [(usize, u64, [i64; 3]); 6] = [
            (64, 0xC0FF_EE00_0000_0064, [8, 37, 10]),
            (128, 0xC0FF_EE00_0000_0128, [43, 8, 54]),
            (64, 0xC0FF_EE00_0000_0064, [18, 63, 13]),
            (128, 0xC0FF_EE00_0000_0128, [57, 36, 12]),
            (32, 0xC0FF_EE00_0000_0032, [21, 13, 22]),
            (64, 0xC0FF_EE00_0000_0064, [54, 9, 22]),
        ];
        for (size, seed, want) in cases {
            let (dims, yaw, pitch, near) = find(size, seed, want);
            let (s, true_near, true_e) = test_crate_drawing(size, dims, yaw, pitch, (near[0], near[1]));
            eprintln!(
                "[VXDBG] === case {size}px dims={dims:?} yaw={yaw:.6} pitch={pitch:.6} near={:.6},{:.6}",
                near[0], near[1]
            );
            let mask: Vec<bool> = s.px.iter().map(|p| p[3] > 0).collect();
            let skip = vec![false; s.w * s.h];
            match crate_fit(&s, &mask, &skip, "p", false) {
                Ok(f) => {
                    let err_near = ((f.near.0 - true_near.0).powi(2) + (f.near.1 - true_near.1).powi(2)).sqrt();
                    let fl = [0, 1, 2].map(|i| (f.d[i].0.powi(2) + f.d[i].1.powi(2)).sqrt());
                    let tl = true_e.map(|e| (e[0].powi(2) + e[1].powi(2) + e[2].powi(2)).sqrt());
                    eprintln!("[VXDBG]   fit near=({:.3},{:.3}) near_err={err_near:.3}", f.near.0, f.near.1);
                    eprintln!("[VXDBG]   fit lens={fl:.3?} z={:?}  true lens={tl:.3?} true z={:?}", f.z, true_e.map(|e| e[2]));
                    eprintln!("[VXDBG]   true edges 2d={:?}", true_e.map(|e| (e[0], e[1])));
                }
                Err(e) => eprintln!("[VXDBG]   fit refused: {e}"),
            }
        }
    }

    /// Regression for the sliver-corner refusal: a 32 px drawing of a 12x23x9 box at yaw 18.66 /
    /// pitch 75.37, where the two horizontal edges project nearly perpendicular (one pairwise
    /// dot a few thousandths above zero) and the area polish lands a hair past a valid corner.
    /// The fit must now nudge the outline into a valid corner instead of refusing the box.
    #[test]
    fn crate_fit_recovers_sliver_corner() {
        let (s, true_near, _) = test_crate_drawing(32, [12.0, 23.0, 9.0], 18.664475, 75.366687, (14.243598, 4.108111));
        let mask: Vec<bool> = s.px.iter().map(|p| p[3] > 0).collect();
        let skip = vec![false; s.w * s.h];
        let f = crate_fit(&s, &mask, &skip, "p", false)
            .expect("sliver corner should be recovered by a nudge, not refused");
        let err = ((f.near.0 - true_near.0).powi(2) + (f.near.1 - true_near.1).powi(2)).sqrt();
        assert!(err < 2.0, "sliver fit near error {err:.3} px, expected under 2 px");
    }

    /// Task B diagnostic: scan every harness case of every size and print the ones crate_fit
    /// refuses, with the VXDBG detail crate_fit emits (hull corner count, outline, per-candidate
    /// rejection reason). Reproduces the harness generation exactly (MARGIN = 1.0).
    #[test]
    fn crate_fit_dbg_refusals() {
        if std::env::var_os("VXDBG").is_none() {
            return;
        }
        struct Drng(u64);
        impl Drng {
            fn new(seed: u64) -> Drng {
                Drng(seed ^ 0xA555_5555_5555_5555)
            }
            fn next(&mut self) -> u64 {
                self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
                let mut z = self.0;
                z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                z ^ (z >> 31)
            }
            fn int(&mut self, lo: i64, hi: i64) -> i64 {
                lo + (self.next() % (hi - lo + 1) as u64) as i64
            }
            fn float(&mut self, lo: f64, hi: f64) -> f64 {
                lo + (hi - lo) * (self.next() as f64 / (u64::MAX as f64))
            }
        }
        let edges2d = |dims: [f64; 3], yaw: f64, pitch: f64| -> [[f64; 2]; 3] {
            let (th, ph) = (yaw.to_radians(), pitch.to_radians());
            [
                [dims[0] * th.cos(), dims[0] * th.sin() * ph.sin()],
                [-dims[1] * th.sin(), dims[1] * th.cos() * ph.sin()],
                [0.0, -dims[2] * ph.cos()],
            ]
        };
        let extent = |dims: [f64; 3], yaw: f64, pitch: f64| -> ([f64; 2], [f64; 2]) {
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
        };
        let sizes = [
            (32usize, 0xC0FF_EE00_0000_0032u64),
            (64, 0xC0FF_EE00_0000_0064),
            (128, 0xC0FF_EE00_0000_0128),
        ];
        for (size, seed) in sizes {
            let mut rng = Drng::new(seed);
            let room = size as f64 - 2.0;
            let mut accepted = 0;
            let mut refused = 0;
            for _ in 0..12000 {
                if accepted == 200 {
                    break;
                }
                let dims = [rng.int(8, 64) as f64, rng.int(8, 64) as f64, rng.int(8, 64) as f64];
                let yaw = rng.float(10.0, 80.0);
                let pitch = rng.float(10.0, 80.0);
                let (lo, hi) = extent(dims, yaw, pitch);
                if hi[0] - lo[0] > room || hi[1] - lo[1] > room {
                    continue;
                }
                let near = [
                    rng.float(1.0 - lo[0], size as f64 - 1.0 - hi[0]),
                    rng.float(1.0 - lo[1], size as f64 - 1.0 - hi[1]),
                ];
                accepted += 1;
                let (s, true_near, true_e) = test_crate_drawing(size, dims, yaw, pitch, (near[0], near[1]));
                let mask: Vec<bool> = s.px.iter().map(|p| p[3] > 0).collect();
                let skip = vec![false; s.w * s.h];
                match crate_fit(&s, &mask, &skip, "p", false) {
                    Ok(f) => {
                        let err_near = ((f.near.0 - true_near.0).powi(2) + (f.near.1 - true_near.1).powi(2)).sqrt();
                        let _ = err_near;
                    }
                    Err(e) => {
                        refused += 1;
                        eprintln!(
                            "[VXDBG] REFUSAL {size}px dims={:?} yaw={yaw:.6} pitch={pitch:.6} near={:.6},{:.6} err={e}",
                            dims, near[0], near[1]
                        );
                    }
                }
            }
            eprintln!("[VXDBG] === size {size}px: {accepted} cases, {refused} refused");
        }
    }

    #[test]
    fn puff_is_round() {
        // a 9 px disc as a puff: about as deep as wide in the middle, thin at the edge
        let rows: Vec<String> = (0..9)
            .map(|y| (0..9).map(|x| if ((x as f64 - 4.0).powi(2) + (y as f64 - 4.0).powi(2)).sqrt() <= 4.5 { 'r' } else { '.' }).collect())
            .collect();
        let refs: Vec<&str> = rows.iter().map(|s| s.as_str()).collect();
        let s = sp(&refs);
        let r = rc(4, "", &rest(r#""puff""#));
        let so = build(&s, &r).unwrap();
        let mid = depth(&so, 18, 18) as i32;
        assert!((mid - 36).abs() <= 4, "middle depth {mid}");
        let mut prev = 0;
        for x in 0..=18 {
            let dp = depth(&so, x, 18);
            assert!(dp >= prev, "depth falls toward the middle at {x}");
            prev = dp;
        }
        assert!(depth(&so, 1, 18) <= 16, "edge depth {}", depth(&so, 1, 18));
        checks(&so, &s, &r);
        let r = rc(4, "", &rest(r#""puff","depth":4"#));
        let mid = depth(&build(&s, &r).unwrap(), 18, 18) as i32;
        assert!((mid - 16).abs() <= 1, "depth 4 px gives {mid}");
    }

    #[test]
    fn slab_depth() {
        let s = rect(4, 2);
        for (t, want) in [(1, 2), (2, 4)] {
            let r = rc(2, "", &rest(&format!(r#""slab","thickness":{t}"#)));
            let so = build(&s, &r).unwrap();
            for z in 0..so.h {
                for x in 0..so.w {
                    assert_eq!(depth(&so, x, z), want, "thickness {t} at {x},{z}");
                }
            }
        }
    }

    #[test]
    fn roll_is_round() {
        let s = rect(12, 5);
        let r = rc(4, "", &rest(r#""roll""#));
        let so = build(&s, &r).unwrap();
        let mut worst: f64 = 0.0;
        for z in 0..so.h {
            let v = (z as f64 + 0.5) / 4.0;
            let want = (2.5f64 * 2.5 - (v - 2.5).powi(2)).max(0.0).sqrt() * 4.0;
            for x in 0..so.w {
                let got = depth(&so, x, z) as f64 / 2.0;
                worst = worst.max((got - want).abs());
                assert!((got - want).abs() <= 1.0, "column {x},{z}: depth/2 {got} want {want}");
            }
        }
        println!("roll worst error {worst}");
        let mid = depth(&so, 20, 10);
        assert!((mid as i32 - 20).abs() <= 1, "middle depth {mid}");
        checks(&so, &s, &r);
    }

    #[test]
    fn blade_diamond() {
        let s = rect(12, 4);
        let r = rc(4, "", &rest(r#""blade","spine":1.0,"edge":0.2"#));
        let so = build(&s, &r).unwrap();
        for x in 0..so.w {
            for z in [7, 8] {
                let dp = depth(&so, x, z) as i32;
                assert!((dp - 4).abs() <= 1, "centre depth {dp}");
            }
            for z in [0, so.h - 1] {
                assert!(depth(&so, x, z) <= 2, "edge depth {}", depth(&so, x, z));
            }
        }
        checks(&so, &s, &r);
    }

    #[test]
    fn dome_profile() {
        let s = rect(9, 9);
        let r = rc(2, "", &rest(r#""dome","centre":3,"rim":0.5"#));
        let so = build(&s, &r).unwrap();
        let dp = depth(&so, 8, 8) as i32;
        assert!((dp - 6).abs() <= 1, "centre depth {dp}");
        for i in 0..so.w {
            for (x, z) in [(i, 0), (i, so.h - 1), (0, i), (so.w - 1, i)] {
                assert!(depth(&so, x, z) <= 2, "border depth at {x},{z}");
            }
        }
        let mid = so.h / 2;
        let mut prev = 0;
        for x in 0..=so.w / 2 {
            let dp = depth(&so, x, mid);
            assert!(dp >= prev, "middle row decreases toward the centre at x {x}");
            prev = dp;
        }
        checks(&so, &s, &r);
    }

    #[test]
    fn ball_and_rim() {
        let mut rows = Vec::new();
        for y in 0..7 {
            let row: String = (0..7)
                .map(|x| {
                    let (dx, dy) = (x as f64 - 3.0, y as f64 - 3.0);
                    if (dx * dx + dy * dy).sqrt() <= 3.5 { 'r' } else { '.' }
                })
                .collect();
            rows.push(row);
        }
        let refs: Vec<&str> = rows.iter().map(|s| s.as_str()).collect();
        let s = sp(&refs);
        let r = rc(2, "", &rest(r#""ball""#));
        let so = build(&s, &r).unwrap();
        assert!(depth(&so, 6, 6) >= 10 && depth(&so, 7, 7) >= 10, "ball centre {}", depth(&so, 6, 6));
        checks(&so, &s, &r);

        let s = rect(8, 8);
        let r = rc(2, "", &rest(r#""rim","width":1,"rim":2.0,"inner":1.0"#));
        let so = build(&s, &r).unwrap();
        for z in 0..so.h {
            for x in 0..so.w {
                let ring = x < 2 || z < 2 || x >= so.w - 2 || z >= so.h - 2;
                assert_eq!(depth(&so, x, z), if ring { 4 } else { 2 }, "at {x},{z}");
            }
        }
        checks(&so, &s, &r);
    }

    #[test]
    fn thin_part_keeps_voxels() {
        let s = rect(8, 1);
        for shape in [r#""roll""#, r#""dome","centre":2,"rim":0.4"#] {
            // Plan 2: every column of the 1-px bar is filled
            let r = rc(4, r#","smooth":false"#, &rest(shape));
            let so = build(&s, &r).unwrap();
            for z in 0..so.h {
                for x in 0..so.w {
                    assert!(depth(&so, x, z) >= 2, "{shape} at {x},{z}");
                }
            }
            checks(&so, &s, &r);
            // smooth: the bar ends round off, but every filled column keeps 2 voxels
            let r = rc(4, "", &rest(shape));
            let so = build(&s, &r).unwrap();
            for z in 0..so.h {
                for x in 0..so.w {
                    let dp = depth(&so, x, z);
                    assert!(dp == 0 || dp >= 2, "smooth {shape} at {x},{z}");
                }
            }
            checks(&so, &s, &r);
        }
    }

    #[test]
    fn front_equals_sprite() {
        let s = sp(&["rrr...", "rrrggg", ".rrggg"]);
        let parts = r#"{"name":"l","colours":["ff0000"],"recipe":"blade","spine":1.0,"edge":0.3},
                       {"name":"r","colours":["00ff00"],"recipe":"box","depth":1.5}"#;
        let r = rc(3, "", parts);
        let so = build(&s, &r).unwrap();
        assert_eq!(so.parts.len(), 2);
        assert_eq!(components(&so), 1);
        checks(&so, &s, &r);
        // every shape on a plain sprite is also a single front-exact solid
        let s = rect(6, 5);
        for shape in [
            r#""slab","thickness":1"#,
            r#""box","depth":2"#,
            r#""roll","axis":"z""#,
            r#""blade","spine":1,"edge":0.5,"axis":"x""#,
            r#""dome","centre":2,"rim":1,"falloff":3"#,
            r#""ball","radius":2"#,
            r#""rim","width":1,"rim":1,"inner":2"#,
        ] {
            let r = rc(2, "", &rest(shape));
            let so = build(&s, &r).unwrap();
            assert_eq!(components(&so), 1, "{shape}");
            checks(&so, &s, &r);
        }
    }

    #[test]
    fn join_through_outline() {
        let s = sp(&["rrr.ggg", "rrr.ggg", "kkkkkkk"]);
        let r = rc(2, "", &rest(r#""slab","thickness":1"#));
        let so = build(&s, &r).unwrap();
        assert_eq!(components(&so), 1);
        assert_eq!(so.parts.len(), 2);
        assert_eq!(so.parts[1].name, "bridge");
        assert_eq!(so.parts[1].colour, [0, 0, 0]);
        let bridged: Vec<(usize, usize)> =
            (0..21).filter(|&i| so.px_part[i] == 2).map(|i| (i % 7, i / 7)).collect();
        assert_eq!(bridged, vec![(2, 2), (3, 2), (4, 2)]);
        checks(&so, &s, &r);

        let s = sp(&["rrr.ggg", "rrr.ggg", "......."]);
        let e = build(&s, &r).err().expect("not connected");
        assert!(e.contains("not connected"), "{e}");
    }

    #[test]
    fn separate_bodies() {
        let s = sp(&["kkk.kkk.kkk", "krk.krk.krk", "kkk.kkk.kkk"]);
        let r = rc(2, r#","pieces":"separate""#, &rest(r#""slab","thickness":1"#));
        let so = build(&s, &r).unwrap();
        assert_eq!(so.bodies, 3);
        assert_eq!(so.parts.len(), 1);
        assert_eq!(*so.body.iter().max().unwrap(), 3);
    }

    #[test]
    fn part_colour_rule() {
        let s = sp(&["aaacccrrr"]);
        let parts = r#"{"name":"x","colours":["640000","c80000"],"recipe":"slab","thickness":1},
                       {"name":"y","rest":true,"recipe":"slab","thickness":1}"#;
        let so = build(&s, &rc(1, "", parts)).unwrap();
        assert_eq!(so.parts[0].colour, [100, 0, 0]);
        assert_eq!(so.parts[1].colour, [255, 0, 0]);

        let s = sp(&["kkkk", "krrk", "kkkk"]);
        let parts = r#"{"name":"k","colours":["000000"],"recipe":"slab","thickness":1},
                       {"name":"y","rest":true,"recipe":"slab","thickness":1}"#;
        let so = build(&s, &rc(1, r#","outline":"keep""#, parts)).unwrap();
        assert_eq!(so.parts[0].colour, [0, 0, 0]);
        assert_eq!(so.parts[1].colour, [255, 0, 0]);
    }

    #[test]
    fn dark_outline_is_dropped_and_ignored() {
        let s = sp(&["dddddd", "drrrrd", "drccrd", "drrrrd", "dddddd"]);
        let part = rest(r#""slab","thickness":1"#);
        // default: only pure black is outline, so the dark ring is part of the body
        let so = build(&s, &rc(1, r#","smooth":false"#, &part)).unwrap();
        assert_eq!(so.px_part.iter().filter(|&&p| p != 0).count(), 30);
        assert_eq!(so.ignore, so.dropped);
        // outline_dark 30: the ring is outline, dropped, ignored by the gate, not in the part colour
        for extra in [r#","smooth":false,"outline_dark":30"#, r#","outline_dark":30"#] {
            let r = rc(1, extra, &part);
            let so = build(&s, &r).unwrap();
            checks(&so, &s, &r);
            assert_eq!(so.px_part.iter().filter(|&&p| p != 0).count(), 12);
            assert_eq!(so.ignore.iter().filter(|&&i| i).count(), 18);
            assert!(so.dropped.iter().all(|&d| !d));
            assert_eq!(so.parts[0].colour, [255, 0, 0]);
        }
        // kept: the ring is body but still ignored by the gate and left out of the part colour
        let r = rc(1, r#","smooth":false,"outline":"keep","outline_dark":30"#, &part);
        let so = build(&s, &r).unwrap();
        assert_eq!(so.px_part.iter().filter(|&&p| p != 0).count(), 30);
        assert_eq!(so.ignore.iter().filter(|&&i| i).count(), 18);
        assert_eq!(so.parts[0].colour, [255, 0, 0]);
    }

    #[test]
    fn part_colour_is_the_middle_tone() {
        // shading: the darkest tone is the most common, but the part reads as its middle tone
        let s = sp(&["aaaammmcc"]);
        let so = build(&s, &rc(1, "", &rest(r#""slab","thickness":1"#))).unwrap();
        assert_eq!(so.parts[0].colour, [150, 0, 0]);
        // pure black pixels of a part are not a tone
        let s = sp(&["kkkkkacc"]);
        let so = build(&s, &rc(1, r#","outline":"keep""#, &rest(r#""slab","thickness":1"#))).unwrap();
        assert_eq!(so.parts[0].colour, [200, 0, 0]);
    }

    #[test]
    fn gradient_part() {
        let s = sp(&["aaacccrrr"]);
        let so = build(&s, &rc(1, r#","colour":"gradient""#, &rest(r#""slab","thickness":1"#))).unwrap();
        let g = so.parts[0].gradient.as_ref().expect("gradient");
        assert_eq!(g.lo, [100, 0, 0]);
        assert_eq!(g.hi, [255, 0, 0]);
        // t grows with u
        assert!(g.plane[1] > 0.0 && g.plane[2].abs() < 1e-9, "{:?}", g.plane);
    }

    #[test]
    fn stage0_deterministic() {
        let s = sp(&["rrr...", "rrrggg", ".rrggg"]);
        let parts = r#"{"name":"l","colours":["ff0000"],"recipe":"dome","centre":2,"rim":0.5},
                       {"name":"r","colours":["00ff00"],"recipe":"roll"}"#;
        let r = rc(3, "", parts);
        let a = vox::to_bytes(&to_vox(&build(&s, &r).unwrap(), &s).unwrap()).unwrap();
        let b = vox::to_bytes(&to_vox(&build(&s, &r).unwrap(), &s).unwrap()).unwrap();
        assert_eq!(a, b);
    }

    /// FNV-1a over the solid's size, `part` and `body`.
    fn solid_hash(so: &Solid) -> u64 {
        let mut h: u64 = 0xcbf29ce484222325;
        let mut eat = |b: u8| {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        };
        for n in [so.w, so.d, so.h] {
            for b in (n as u64).to_le_bytes() {
                eat(b);
            }
        }
        for v in so.part.iter().chain(&so.body) {
            for b in v.to_le_bytes() {
                eat(b);
            }
        }
        h
    }

    fn disc7() -> Sprite {
        let rows: Vec<String> = (0..7)
            .map(|y| {
                (0..7)
                    .map(|x| {
                        let (dx, dy) = (x as f64 - 3.0, y as f64 - 3.0);
                        if (dx * dx + dy * dy).sqrt() <= 3.5 { 'r' } else { '.' }
                    })
                    .collect()
            })
            .collect();
        let refs: Vec<&str> = rows.iter().map(|s| s.as_str()).collect();
        sp(&refs)
    }

    /// The Plan 2 test sprites: plank, roll, dome, ball, a 4-part sword. `extra` goes into the recipe.
    fn plan2_cases(extra: &str) -> Vec<(&'static str, Sprite, Recipe)> {
        let sword = sp(&["......cc", ".....cc.", "....cc..", ".bbbbb..", "...a....", "...a....", "..ggg..."]);
        let sword_parts = r#"{"name":"blade","colours":["c80000"],"recipe":"blade","spine":1.0,"edge":0.3},
                             {"name":"guard","colours":["0000ff"],"recipe":"box","depth":2},
                             {"name":"grip","colours":["640000"],"recipe":"roll"},
                             {"name":"pommel","colours":["00ff00"],"recipe":"ball"}"#;
        vec![
            ("plank", rect(4, 2), rc(2, extra, &rest(r#""slab","thickness":2"#))),
            ("roll", rect(12, 5), rc(4, extra, &rest(r#""roll""#))),
            ("dome", rect(9, 9), rc(2, extra, &rest(r#""dome","centre":3,"rim":0.5"#))),
            ("ball", disc7(), rc(2, extra, &rest(r#""ball""#))),
            ("sword", sword, rc(3, extra, sword_parts)),
        ]
    }

    #[test]
    fn smooth_false_is_plan2() {
        // FNV-1a of (size, part, body), captured on f0cd819 before smooth outlines (stage 0 there
        // is Plan 2's, unchanged since 03cdef3).
        let want = [
            ("plank", 0x5b7e1f2c33160e0fu64),
            ("roll", 0x232b100b7a9206f7),
            ("dome", 0x638fd9bf59fe6d0d),
            ("ball", 0xebd9d921726c4717),
            ("sword", 0xbe4868ebfa56b3e4),
        ];
        let cases = plan2_cases(r#","smooth":false"#);
        assert_eq!(cases.len(), want.len());
        for ((name, s, r), (wn, wh)) in cases.into_iter().zip(want) {
            assert_eq!(name, wn);
            let so = build(&s, &r).unwrap();
            assert_eq!(solid_hash(&so), wh, "{name} differs from Plan 2");
            checks(&so, &s, &r);
        }
    }

    /// The 8-row 1-px 45-degree band of the outline2d tests, with a 1-px margin, on a 32-row
    /// sprite (the sprite gate's cells are then the pixels).
    fn stair_sprite() -> Sprite {
        let rows: Vec<String> = (0..32)
            .map(|y| (0..11).map(|x| if (1..9).contains(&y) && (x == y || x == y + 1) { 'r' } else { '.' }).collect())
            .collect();
        let refs: Vec<&str> = rows.iter().map(|s| s.as_str()).collect();
        sp(&refs)
    }

    /// First filled column x in voxel row z (any depth), if any.
    fn first_x(so: &Solid, z: usize) -> Option<usize> {
        (0..so.w).find(|&x| depth(so, x, z) > 0)
    }

    #[test]
    fn diagonal_slab_is_straight() {
        let s = stair_sprite();
        let r = rc(4, "", &rest(r#""slab","thickness":2"#));
        let so = build(&s, &r).unwrap();
        // rows away from the end caps (sprite rows 2..=7, voxel rows 96..120)
        let xs: Vec<usize> = (96..120).map(|z| first_x(&so, z).expect("row filled")).collect();
        for k in 1..xs.len() {
            let d = xs[k - 1] as i64 - xs[k] as i64;
            assert_eq!(d, 1, "first x jumps by {d} between voxel rows {} and {}: {xs:?}", k + 95, k + 96);
        }
        checks(&so, &s, &r);
    }

    #[test]
    fn roll_round_end_on() {
        let s = rect(12, 3);
        let r = rc(4, "", &rest(r#""roll""#));
        let so = build(&s, &r).unwrap();
        let sc = 4.0;
        let mut worst: f64 = 0.0;
        for x in 0..so.w {
            for z in 0..so.h {
                let d = (z as f64 + 0.5) / sc - 1.5;
                let want = (1.5f64 * 1.5 - d * d).max(0.0).sqrt();
                let got = depth(&so, x, z) as f64 / 2.0 / sc;
                worst = worst.max((got - want).abs());
                assert!((got - want).abs() <= 0.5 / sc + 1e-9, "column {x},{z}: half {got} want {want}");
            }
        }
        println!("roll end-on worst error {worst}");
        checks(&so, &s, &r);
    }

    #[test]
    fn shared_border_no_gap() {
        let s = sp(&["rrrrgggg"; 4]);
        let parts = r#"{"name":"a","colours":["ff0000"],"recipe":"dome","centre":2,"rim":1},
                       {"name":"b","colours":["00ff00"],"recipe":"roll"}"#;
        let r = rc(4, "", parts);
        let so = build(&s, &r).unwrap();
        for z in 0..so.h {
            let mut owners = Vec::new();
            for x in 0..so.w {
                let ks: BTreeSet<u16> = (0..so.d).map(|y| so.part[x + so.w * (y + so.d * z)]).filter(|&k| k != 0).collect();
                assert_eq!(ks.len(), 1, "column {x},{z} has owners {ks:?}");
                owners.push(*ks.iter().next().unwrap());
            }
            let changes = owners.windows(2).filter(|w| w[0] != w[1]).count();
            assert_eq!(changes, 1, "row {z}: {owners:?}");
        }
        checks(&so, &s, &r);
    }

    #[test]
    fn blobs_per_ball() {
        let s = sp(&[".........", ".rrr..rrr", ".rrr..rrr", ".rrr..rrr", "........."]);
        let r = rc(4, r#","pieces":"separate""#, &rest(r#""ball""#));
        let so = build(&s, &r).unwrap();
        assert_eq!(so.bodies, 2);
        // deepest column per body, as front units
        for (b, want_u) in [(1u16, 2.5), (2u16, 7.5)] {
            let mut best = (0usize, 0usize, 0usize);
            for z in 0..so.h {
                for x in 0..so.w {
                    let dp = (0..so.d).filter(|&y| so.body[x + so.w * (y + so.d * z)] == b).count();
                    if dp > best.0 {
                        best = (dp, x, z);
                    }
                }
            }
            // the deepest columns form a plateau: use the mean of all columns at the top depth
            let top: Vec<(usize, usize)> = (0..so.h)
                .flat_map(|z| (0..so.w).map(move |x| (x, z)))
                .filter(|&(x, z)| (0..so.d).filter(|&y| so.body[x + so.w * (y + so.d * z)] == b).count() == best.0)
                .collect();
            let n = top.len() as f64;
            let u = top.iter().map(|p| (p.0 as f64 + 0.5) / 4.0).sum::<f64>() / n;
            let v = top.iter().map(|p| (p.1 as f64 + 0.5) / 4.0).sum::<f64>() / n;
            assert!((u - want_u).abs() <= 0.25 && (v - 2.5).abs() <= 0.25, "ball {b} centre ({u}, {v})");
        }
        checks(&so, &s, &r);
    }

    #[test]
    fn front_majority() {
        let stair = stair_sprite();
        let parts = r#"{"name":"a","colours":["ff0000"],"recipe":"dome","centre":2,"rim":1},
                       {"name":"b","colours":["00ff00"],"recipe":"roll"}"#;
        let blobs = sp(&[".........", ".rrr..rrr", ".rrr..rrr", ".rrr..rrr", "........."]);
        let cases = vec![
            (stair, rc(4, "", &rest(r#""slab","thickness":2"#))),
            (rect(12, 3), rc(4, "", &rest(r#""roll""#))),
            (sp(&["rrrrgggg"; 4]), rc(4, "", parts)),
            (blobs, rc(4, r#","pieces":"separate""#, &rest(r#""ball""#))),
        ];
        for (s, r) in &cases {
            let so = build(s, r).unwrap();
            assert!(so.smooth);
            front_ok(&so, s, &region_map(s, r.outline).unwrap()).unwrap();
        }
        for (_, s, r) in plan2_cases("") {
            let so = build(&s, &r).unwrap();
            front_ok(&so, &s, &region_map(&s, r.outline).unwrap()).unwrap();
        }
        // clear the columns of body pixel (4, 4) of the stair
        let (s, r) = &cases[0];
        let mut so = build(s, r).unwrap();
        let (sc, h) = (so.scale, s.h);
        for dz in 0..sc {
            for dx in 0..sc {
                let (x, z) = (4 * sc + dx, (h - 1 - 4) * sc + dz);
                for y in 0..so.d {
                    so.part[x + so.w * (y + so.d * z)] = 0;
                }
            }
        }
        let e = front_ok(&so, s, &region_map(s, r.outline).unwrap()).unwrap_err();
        assert_eq!(e, "pixel (4, 4) coverage 0.00 < 0.5");
    }

    #[test]
    fn smooth_keeps_sprite_gate() {
        // 16 px: the gate scores 2x2 cells per pixel, where a plain midpoint stair halves the
        // corner cells; a disc and a 45-degree band must still pass at 0.95.
        let rows: Vec<String> = (0..16)
            .map(|y| {
                (0..16)
                    .map(|x| {
                        let (dx, dy) = (x as f64 - 5.0, y as f64 - 10.0);
                        let disc = dx * dx + dy * dy <= 16.0;
                        let band = (2..14).contains(&y) && (x + y == 16 || x + y == 17);
                        if disc || band { 'r' } else { '.' }
                    })
                    .collect()
            })
            .collect();
        let refs: Vec<&str> = rows.iter().map(|s| s.as_str()).collect();
        let s = sp(&refs);
        let r = rc(4, "", &rest(r#""slab","thickness":2"#));
        let so = build(&s, &r).unwrap();
        checks(&so, &s, &r);
        let c = crate::convert::convert(&so, &r, 4096);
        let sc = crate::spritegate::sprite_match(&crate::convert::uwr_mesh(&c, &so), &s);
        assert!(sc.silhouette >= crate::spritegate::SIL_MIN, "silhouette {}", sc.silhouette);
    }

    /// The sprite with every pixel made a k x k block.
    fn upscale(s: &Sprite, k: usize) -> Sprite {
        let (w, h) = (s.w * k, s.h * k);
        Sprite { w, h, px: (0..w * h).map(|i| s.px[(i % w) / k + ((i / w) / k) * s.w]).collect() }
    }

    /// The sprite padded with transparent pixels on the right and bottom to at least 8 x 8.
    fn pad8(s: &Sprite) -> Sprite {
        let (w, h) = (s.w.max(8), s.h.max(8));
        let px = (0..w * h).map(|i| if i % w < s.w && i / w < s.h { s.px[i % w + (i / w) * s.w] } else { [0, 0, 0, 0] }).collect();
        Sprite { w, h, px }
    }

    /// Front footprint: which columns hold a part, and which part.
    fn footprint(so: &Solid) -> Vec<u16> {
        (0..so.h).flat_map(|z| (0..so.w).map(move |x| (x, z))).map(|(x, z)| col(so, x, z).1).collect()
    }

    #[test]
    fn upscaled_sprite_smooths_like_1x() {
        // 2x pictures (in-game 32 px from 16 px art) give the 1x front at half the scale
        let parts = r#"{"name":"a","colours":["ff0000"],"recipe":"slab","thickness":2},
                       {"name":"b","colours":["00ff00"],"recipe":"slab","thickness":2}"#;
        for (name, s1, r1, r2) in [
            ("stair", stair_sprite(), rc(4, "", &rest(r#""slab","thickness":2"#)), rc(2, "", &rest(r#""slab","thickness":4"#))),
            ("disc", pad8(&disc7()), rc(4, "", &rest(r#""slab","thickness":2"#)), rc(2, "", &rest(r#""slab","thickness":4"#))),
            ("border", pad8(&stair_border()), rc(4, "", parts), rc(2, "", &parts.replace(":2", ":4"))),
        ] {
            let s2 = upscale(&s1, 2);
            let (a, b) = (build(&s1, &r1).unwrap(), build(&s2, &r2).unwrap());
            assert_eq!((a.w, a.h), (b.w, b.h));
            assert!(footprint(&a) == footprint(&b), "{name}: the 2x front differs from the 1x front");
            checks(&b, &s2, &r2);
        }
    }

    #[test]
    fn inner_border_is_smooth() {
        // a 28 x 28 square split along its 45-degree diagonal into parts r (upper right) and g,
        // on a 32-row sprite (the gate cells are the pixels)
        let rows: Vec<String> = (0..32)
            .map(|y| (0..32).map(|x| if !(2..30).contains(&x) || !(2..30).contains(&y) { '.' } else if x > y { 'r' } else { 'g' }).collect())
            .collect();
        let refs: Vec<&str> = rows.iter().map(|s| s.as_str()).collect();
        let s = sp(&refs);
        let parts = r#"{"name":"r","colours":["ff0000"],"recipe":"slab","thickness":2},
                       {"name":"g","colours":["00ff00"],"recipe":"dome","centre":2,"rim":1}"#;
        let r = rc(4, "", parts);
        let so = build(&s, &r).unwrap();
        checks(&so, &s, &r);
        assert_eq!(components(&so), 1);
        // every column of the square holds exactly one part (no gap, no overlap)
        for z in 2 * 4..30 * 4 {
            for x in 2 * 4..30 * 4 {
                let ks: BTreeSet<u16> = (0..so.d).map(|y| so.part[x + so.w * (y + so.d * z)]).filter(|&k| k != 0).collect();
                assert_eq!(ks.len(), 1, "column {x},{z}: parts {ks:?}");
            }
        }
        // the border is a straight line: the first r column steps by exactly 1 per voxel row
        // (pixel squares would step by 4 every 4 rows); rows away from the square's corners
        let first_r = |z: usize| (0..so.w).find(|&x| col(&so, x, z).1 == 1).expect("row has r");
        let xs: Vec<usize> = (24..104).map(first_r).collect();
        for i in 1..xs.len() {
            let d = xs[i - 1] as i64 - xs[i] as i64;
            assert_eq!(d.abs(), 1, "border jumps by {d} at voxel row {}: {xs:?}", i + 24);
        }
    }

    /// The reviewer's stair border between two parts (r over g, 1-px steps).
    fn stair_border() -> Sprite {
        sp(&[".rrrr.", ".rrrr.", ".rrrr.", ".rrrg.", ".rrgg.", ".rggg.", ".gggg.", ".gggg."])
    }

    /// Depth (voxels) of column (x, z) and its part (0 = empty).
    fn col(so: &Solid, x: usize, z: usize) -> (usize, u16) {
        let ks: Vec<u16> = (0..so.d).map(|y| so.part[x + so.w * (y + so.d * z)]).filter(|&k| k != 0).collect();
        (ks.len(), ks.first().copied().unwrap_or(0))
    }

    #[test]
    fn border_no_pit() {
        let s = stair_border();
        for shape in [r#""roll""#, r#""dome","centre":3,"rim":0.5"#] {
            let parts = format!(r#"{{"name":"r","colours":["ff0000"],"recipe":{shape}}},
                                   {{"name":"g","colours":["00ff00"],"recipe":"box","depth":3}}"#);
            let r = rc(4, "", &parts);
            let so = build(&s, &r).unwrap();
            checks(&so, &s, &r);
            // Along every row and column, each run of r columns may not dip: a column below
            // something on both sides is a pit. The dome may not dip at all (an inverted edge);
            // the roll by at most 1 voxel per side.
            let allow = if shape.contains("dome") { 0 } else { 2 };
            let mut lines: Vec<Vec<(usize, u16)>> = Vec::new();
            for z in 0..so.h {
                lines.push((0..so.w).map(|x| col(&so, x, z)).collect());
            }
            for x in 0..so.w {
                lines.push((0..so.h).map(|z| col(&so, x, z)).collect());
            }
            for (li, line) in lines.iter().enumerate() {
                let mut i = 0;
                while i < line.len() {
                    if line[i].1 != 1 {
                        i += 1;
                        continue;
                    }
                    let j = (i..line.len()).find(|&j| line[j].1 != 1).unwrap_or(line.len());
                    let run: Vec<usize> = line[i..j].iter().map(|c| c.0).collect();
                    for k in 0..run.len() {
                        let left = run[..k].iter().max().copied().unwrap_or(0);
                        let right = run[k + 1..].iter().max().copied().unwrap_or(0);
                        assert!(left.min(right) <= run[k] + allow, "{shape}: pit in line {li} at {}: {run:?}", i + k);
                    }
                    i = j;
                }
            }
        }
    }

    /// Smooth mode: a dropped region is background. The body union never reaches into it, none of
    /// its columns has a voxel, and it belongs to no part.
    #[test]
    fn smooth_never_covers_dropped() {
        let s = sp(&[
            "........", ".rrrrrr.", ".rrrrrr.", ".rrrggg.", ".rrggg..", ".rrgg...", ".rrrrrr.", "........",
        ]);
        let m = region_map(&s, crate::sprite::Outline::Drop).unwrap();
        let g = m.id[4 + 3 * 8];
        assert_ne!(g, 0);
        for shape in [r#""slab","thickness":2"#, r#""dome","centre":3,"rim":0.5"#, r#""roll""#] {
            let r = rc(4, &format!(r#","drop":[{g}]"#), &rest(shape));
            let so = build(&s, &r).unwrap();
            assert!(so.smooth);
            checks(&so, &s, &r);
            for (i, &dr) in so.dropped.iter().enumerate() {
                assert_eq!(dr, m.id[i] == g);
                if !dr {
                    continue;
                }
                assert_eq!(so.px_part[i], 0);
                let (px, py) = (i % s.w, i / s.w);
                for dz in 0..4 {
                    for dx in 0..4 {
                        let (x, z) = (px * 4 + dx, (s.h - 1 - py) * 4 + dz);
                        assert_eq!(depth(&so, x, z), 0, "{shape}: dropped pixel ({px},{py}) column ({x},{z})");
                        assert_eq!(so.col_px[x + so.w * z], u32::MAX);
                    }
                }
            }
        }
    }

    #[test]
    fn real_items_build() {
        let Some(p) = data_sprites() else { return };
        let s = Sprite::read(&p.join("060-wooden-shield.png")).unwrap();
        let r = rc(4, "", &rest(r#""dome","centre":3,"rim":0.75"#));
        let so = build(&s, &r).unwrap();
        let m = region_map(&s, r.outline).unwrap();
        front_ok(&so, &s, &m).unwrap();
        assert_eq!(components(&so), 1);
    }
}
