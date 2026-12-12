//! Convert: a stage 0 solid becomes one coloured mesh. Each body is smoothed on its own (dual
//! contouring), all bodies are decimated together, faces get their part colour (or a 16-step
//! gradient of the part's own tones), and separate bodies rest on the floor.

use crate::dc::{dual_contour, BandField, Occ, OutwardField, SmoothParams};
use crate::decimate::decimate;
use crate::mesh::{LabeledMesh, Mesh};
use crate::out_obj::to_uwr_space;
use crate::recipe::{ColourMode, Pieces, Recipe};
use crate::stage0::{PartInfo, Solid};
use std::collections::BTreeMap;

pub struct Converted {
    /// Voxel units.
    pub mesh: Mesh,
    pub bodies: usize,
    pub triangles_before: usize,
    pub reached: usize,
    pub rest_ok: Result<(), String>,
}

/// The decimated bodies before colours and resting. Triangle labels index `pairs`.
struct Smoothed {
    lm: LabeledMesh,
    /// (body id, part id) per triangle label, both from 1, ascending.
    pairs: Vec<(u16, u16)>,
    triangles_before: usize,
    reached: usize,
}

/// Per body (ascending id): DC of that body's voxels, cropped to its bounds plus one empty voxel.
/// Triangle labels become (body, part) pairs so the body of every triangle survives decimation;
/// bodies share no edges, so this adds no label-border planes and decimates exactly as part labels.
fn smooth(so: &Solid, r: &Recipe, tri_budget: usize) -> Smoothed {
    let p = SmoothParams::for_scale(r.scale, r.band);
    let (w, d) = (so.w, so.d);
    // bounds per body: lo, hi (inclusive) voxel coordinates
    let mut bounds: BTreeMap<u16, ([usize; 3], [usize; 3])> = BTreeMap::new();
    let mut pair_set: BTreeMap<(u16, u16), u16> = BTreeMap::new();
    for (i, (&b, &pt)) in so.body.iter().zip(&so.part).enumerate() {
        if b == 0 || pt == 0 {
            continue;
        }
        let c = [i % w, (i / w) % d, i / (w * d)];
        let e = bounds.entry(b).or_insert((c, c));
        for k in 0..3 {
            e.0[k] = e.0[k].min(c[k]);
            e.1[k] = e.1[k].max(c[k]);
        }
        pair_set.insert((b, pt), 0);
    }
    assert!(pair_set.len() <= u16::MAX as usize + 1, "{} (body, part) pairs exceed the label range", pair_set.len());
    let pairs: Vec<(u16, u16)> = pair_set.keys().copied().collect();
    for (k, v) in pair_set.values_mut().enumerate() {
        *v = k as u16;
    }

    let mut lm = LabeledMesh::default();
    for (&b, &(lo, hi)) in &bounds {
        // origin = lo - 1, size = extent + 2 (one empty voxel on every side)
        let dims = [hi[0] - lo[0] + 3, hi[1] - lo[1] + 3, hi[2] - lo[2] + 3];
        let mut label = vec![0u16; dims[0] * dims[1] * dims[2]];
        for z in lo[2]..=hi[2] {
            for y in lo[1]..=hi[1] {
                for x in lo[0]..=hi[0] {
                    let i = x + w * (y + d * z);
                    if so.body[i] == b && so.part[i] != 0 {
                        label[(x + 1 - lo[0]) + dims[0] * ((y + 1 - lo[1]) + dims[1] * (z + 1 - lo[2]))] = pair_set[&(b, so.part[i])] + 1;
                    }
                }
            }
        }
        let o = Occ { w: dims[0], d: dims[1], h: dims[2], label };
        let m = dual_contour(&o, &p);
        let base = lm.verts.len() as u32;
        let off = [lo[0] as f64 - 1.0, lo[1] as f64 - 1.0, lo[2] as f64 - 1.0];
        lm.verts.extend(m.verts.iter().map(|v| [v[0] + off[0], v[1] + off[1], v[2] + off[2]]));
        lm.tris.extend(m.tris.iter().map(|t| [t[0] + base, t[1] + base, t[2] + base]));
        lm.label.extend(m.label.iter().map(|&l| l - 1));
    }
    let triangles_before = lm.tris.len();

    // one band and outward field over the whole solid (bodies are apart by empty voxels)
    let all = Occ { w: so.w, d: so.d, h: so.h, label: so.part.clone() };
    let reached = {
        let band = BandField::new(&all, p.band);
        let out = OutwardField::new(&all, r.scale);
        drop(all);
        decimate(&mut lm, tri_budget, &|v| band.get(v), &|v| out.get(v))
    };
    Smoothed { lm, pairs, triangles_before, reached }
}

/// Body id per vertex of `lm` (from its triangles' labels).
fn vertex_bodies(lm: &LabeledMesh, pairs: &[(u16, u16)]) -> Vec<u16> {
    let mut vb = vec![0u16; lm.verts.len()];
    for (t, &l) in lm.tris.iter().zip(&lm.label) {
        for &v in t {
            vb[v as usize] = pairs[l as usize].0;
        }
    }
    vb
}

/// Floor height of p seen at `alpha` (radians): (z - z0)*cos - (y - y_mid)*sin.
fn floor_w(p: [f64; 3], z0: f64, y_mid: f64, alpha: f64) -> f64 {
    (p[2] - z0) * alpha.cos() - (p[1] - y_mid) * alpha.sin()
}

/// Min floor height per body id (index = body id; bodies without vertices stay +inf).
fn body_min_w(verts: &[[f64; 3]], vb: &[u16], bodies: usize, z0: f64, y_mid: f64, alpha: f64) -> Vec<f64> {
    let mut mw = vec![f64::INFINITY; bodies + 1];
    for (p, &b) in verts.iter().zip(vb) {
        mw[b as usize] = mw[b as usize].min(floor_w(*p, z0, y_mid, alpha));
    }
    mw
}

/// Shifts every body along y so its lowest floor height is 0; checks the result.
fn rest(m: &mut Mesh, vb: &[u16], bodies: usize, y_mid: f64, floor_deg: f64) -> Result<(), String> {
    if m.verts.is_empty() {
        return Ok(());
    }
    let alpha = floor_deg.to_radians();
    let z0 = m.verts.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
    let mw = body_min_w(&m.verts, vb, bodies, z0, y_mid, alpha);
    for (p, &b) in m.verts.iter_mut().zip(vb) {
        p[1] += mw[b as usize] / alpha.sin();
    }
    let after = body_min_w(&m.verts, vb, bodies, z0, y_mid, alpha);
    for (k, &v) in after.iter().enumerate().skip(1) {
        if v.is_finite() && v.abs() > 1e-6 {
            return Err(format!("body {k} floats: min w = {v}"));
        }
    }
    Ok(())
}

pub fn convert(so: &Solid, r: &Recipe, tri_budget: usize) -> Converted {
    let s = smooth(so, r, tri_budget);
    let mut mesh = s.lm.to_mesh(|l, c| face_colour(&so.parts[s.pairs[l as usize].1 as usize - 1], r.colour, c, so.scale));
    let rest_ok = if r.pieces == Pieces::Separate {
        let vb = vertex_bodies(&s.lm, &s.pairs);
        rest(&mut mesh, &vb, so.bodies, so.y_mid, r.floor_deg)
    } else {
        Ok(())
    };
    Converted { mesh, bodies: so.bodies, triangles_before: s.triangles_before, reached: s.reached, rest_ok }
}

/// Part colour, or the part's gradient at the face centroid (voxel units) in 16 steps.
pub fn face_colour(info: &PartInfo, mode: ColourMode, centroid: [f64; 3], scale: usize) -> [u8; 3] {
    let g = match (mode, &info.gradient) {
        (ColourMode::Gradient, Some(g)) => g,
        _ => return info.colour,
    };
    let (u, v) = (centroid[0] / scale as f64, centroid[2] / scale as f64);
    let t = (g.plane[0] + g.plane[1] * u + g.plane[2] * v).clamp(0.0, 1.0);
    let t = (t * 15.0).round() / 15.0;
    [0, 1, 2].map(|k| (g.lo[k] as f64 + (g.hi[k] as f64 - g.lo[k] as f64) * t).round() as u8)
}

/// The converted mesh in uwr space (scale 32 / so.h, as Plan 1).
pub fn uwr_mesh(c: &Converted, so: &Solid) -> Mesh {
    to_uwr_space(&c.mesh, so.w, so.h, so.y_mid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::meshcheck;
    use crate::dc::in_band;
    use crate::recipe::parse_recipe;
    use crate::sprite::Sprite;
    use crate::stage0::build;
    use std::collections::BTreeSet;

    /// Rows of chars: `.` transparent, `k` black, `r` red, `a` dark red, `c` light red,
    /// `g` green, `h` dark green.
    fn sp(rows: &[&str]) -> Sprite {
        let (h, w) = (rows.len(), rows[0].len());
        let mut px = Vec::new();
        for r in rows {
            assert_eq!(r.len(), w);
            for ch in r.chars() {
                px.push(match ch {
                    '.' => [0, 0, 0, 0],
                    'k' => [0, 0, 0, 255],
                    'r' => [255, 0, 0, 255],
                    'a' => [100, 0, 0, 255],
                    'c' => [200, 0, 0, 255],
                    'g' => [0, 255, 0, 255],
                    'h' => [0, 160, 0, 255],
                    o => panic!("bad char {o}"),
                });
            }
        }
        Sprite { w, h, px }
    }

    fn rc(scale: usize, extra: &str, parts: &str) -> Recipe {
        parse_recipe(&format!(r#"{{"voximesh_recipe":1,"scale":{scale}{extra},"parts":[{parts}]}}"#)).unwrap()
    }

    const SLAB2: &str = r#"{"name":"p","rest":true,"recipe":"slab","thickness":2}"#;

    fn plank() -> (Solid, Recipe) {
        let s = sp(&["rrrrrrrr", "rrrrrrrr", "rrrrrrrr"]);
        let r = rc(4, "", SLAB2);
        (build(&s, &r).unwrap(), r)
    }

    /// Closed, edge-manifold, no triangle area < 1e-9, no distinct vertices within 1/512 on
    /// every axis.
    fn assert_clean(m: &Mesh) {
        let c = meshcheck(m);
        assert_eq!((c.open_edges, c.nonmanifold_edges), (0, 0), "{c:?}");
        for f in &m.faces {
            assert_eq!(f.v.len(), 3);
            let p = |i: usize| m.verts[f.v[i] as usize];
            let (a, b) = ([0, 1, 2].map(|k| p(1)[k] - p(0)[k]), [0, 1, 2].map(|k| p(2)[k] - p(0)[k]));
            let n = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
            let area = 0.5 * (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
            assert!(area >= 1e-9, "triangle {:?} area {area:e}", f.v);
        }
        let mut order: Vec<usize> = (0..m.verts.len()).collect();
        order.sort_by(|&i, &j| m.verts[i][0].total_cmp(&m.verts[j][0]));
        for (n, &i) in order.iter().enumerate() {
            for &j in &order[n + 1..] {
                if m.verts[j][0] - m.verts[i][0] >= 1.0 / 512.0 {
                    break;
                }
                let close = (0..3).all(|k| (m.verts[i][k] - m.verts[j][k]).abs() < 1.0 / 512.0);
                assert!(!close, "vertices {i} {:?} and {j} {:?} coincide", m.verts[i], m.verts[j]);
            }
        }
    }

    fn colours(m: &Mesh) -> BTreeSet<[u8; 3]> {
        m.faces.iter().map(|f| f.colour).collect()
    }

    #[test]
    fn plank_converts() {
        let (so, r) = plank();
        let c = convert(&so, &r, 200);
        assert_clean(&c.mesh);
        assert_eq!(meshcheck(&c.mesh).pieces, 1);
        assert_eq!(c.bodies, 1);
        assert!(c.reached <= 200, "reached {}", c.reached);
        assert_eq!(c.reached, c.mesh.faces.len());
        assert!(c.triangles_before > c.reached);
        assert!(c.rest_ok.is_ok());
        let o = Occ { w: so.w, d: so.d, h: so.h, label: so.part.clone() };
        let band = SmoothParams::for_scale(r.scale, r.band).band;
        assert_eq!(band, 2.0);
        for v in &c.mesh.verts {
            assert!(in_band(&o, *v, band), "{v:?} out of band");
        }
        assert_eq!(colours(&c.mesh), BTreeSet::from([[255, 0, 0]]));
        println!("PLANK {} -> {} triangles", c.triangles_before, c.reached);
        let u = uwr_mesh(&c, &so);
        assert_eq!(u.verts.len(), c.mesh.verts.len());
        assert!(u.verts.iter().all(|p| p[2] >= -1e-9 && p[2] <= 32.0 + 1e-9));
    }

    #[test]
    fn part_colours_only() {
        let s = sp(&["aca...", "acaggh", ".cahgg"]);
        let parts = r#"{"name":"l","colours":["640000","c80000"],"recipe":"blade","spine":1.0,"edge":0.3},
                       {"name":"r","colours":["00ff00","00a000"],"recipe":"box","depth":1.5}"#;
        let r = rc(3, "", parts);
        let so = build(&s, &r).unwrap();
        assert_eq!(so.parts.len(), 2);
        let c = convert(&so, &r, 4096);
        assert_clean(&c.mesh);
        assert_eq!(colours(&c.mesh), BTreeSet::from([so.parts[0].colour, so.parts[1].colour]));
        assert_eq!(BTreeSet::from([so.parts[0].colour, so.parts[1].colour]), BTreeSet::from([[100, 0, 0], [0, 255, 0]]));
    }

    #[test]
    fn gradient_stays_on_ramp() {
        let s = sp(&["aaaacccc", "aaaacccc", "aaaacccc"]);
        let r = rc(4, r#","colour":"gradient""#, SLAB2);
        let so = build(&s, &r).unwrap();
        let g = so.parts[0].gradient.clone().expect("gradient");
        let c = convert(&so, &r, 200);
        assert_clean(&c.mesh);
        let got = colours(&c.mesh);
        assert!(got.len() >= 2, "{got:?}");
        let ramp: BTreeSet<[u8; 3]> = (0..=15)
            .map(|k| [0, 1, 2].map(|i| (g.lo[i] as f64 + (g.hi[i] as f64 - g.lo[i] as f64) * k as f64 / 15.0).round() as u8))
            .collect();
        for col in &got {
            assert!(ramp.contains(col), "{col:?} is not on the ramp {ramp:?}");
        }
        // part mode on the same solid: the part colour only
        assert_eq!(face_colour(&so.parts[0], ColourMode::Part, [0.0; 3], 4), so.parts[0].colour);
    }

    #[test]
    fn bodies_rest_on_floor() {
        let s = sp(&["kkk.kkk.kkk", "krk.krk.krk", "kkk.kkk.kkk"]);
        let r = rc(2, r#","pieces":"separate""#, r#"{"name":"p","rest":true,"recipe":"slab","thickness":1}"#);
        let so = build(&s, &r).unwrap();
        let c = convert(&so, &r, 4096);
        assert_eq!(c.bodies, 3);
        assert_clean(&c.mesh);
        assert_eq!(meshcheck(&c.mesh).pieces, 3);
        assert!(c.rest_ok.is_ok(), "{:?}", c.rest_ok);
        // the same mesh before the shift
        let sm = smooth(&so, &r, 4096);
        assert_eq!(sm.lm.verts.len(), c.mesh.verts.len());
        let vb = vertex_bodies(&sm.lm, &sm.pairs);
        assert_eq!(vb.iter().copied().collect::<BTreeSet<u16>>(), BTreeSet::from([1, 2, 3]));
        let alpha = r.floor_deg.to_radians();
        let z0 = c.mesh.verts.iter().map(|p| p[2]).fold(f64::INFINITY, f64::min);
        let mw = body_min_w(&c.mesh.verts, &vb, 3, z0, so.y_mid, alpha);
        for b in 1..=3 {
            assert!(mw[b].abs() <= 1e-6, "body {b} min w {}", mw[b]);
            // x/z bounds of the body unchanged
            let bnd = |vs: &[[f64; 3]]| {
                let mut lo = [f64::INFINITY; 2];
                let mut hi = [f64::NEG_INFINITY; 2];
                for (p, &vbb) in vs.iter().zip(&vb) {
                    if vbb as usize == b {
                        for (k, a) in [0, 2].into_iter().enumerate() {
                            lo[k] = lo[k].min(p[a]);
                            hi[k] = hi[k].max(p[a]);
                        }
                    }
                }
                (lo, hi)
            };
            assert_eq!(bnd(&c.mesh.verts), bnd(&sm.lm.verts), "body {b}");
        }
        for (a, b) in c.mesh.verts.iter().zip(&sm.lm.verts) {
            assert_eq!((a[0], a[2]), (b[0], b[2]));
        }
    }

    #[test]
    fn convert_deterministic() {
        let (so, r) = plank();
        let a = convert(&so, &r, 200);
        let b = convert(&so, &r, 200);
        assert_eq!(a.mesh.verts, b.mesh.verts);
        let fa: Vec<(Vec<u32>, [u8; 3])> = a.mesh.faces.iter().map(|f| (f.v.clone(), f.colour)).collect();
        let fb: Vec<(Vec<u32>, [u8; 3])> = b.mesh.faces.iter().map(|f| (f.v.clone(), f.colour)).collect();
        assert_eq!(fa, fb);
    }
}
