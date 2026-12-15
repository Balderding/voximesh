//! End-to-end regression test: tiny sprites drawn here go through the whole pipeline (regions, recipe parts,
//! stage 0, dual contouring, decimation, colours / texture, gates, OBJ) and the results are pinned, so a
//! refactor that changes any output is caught.
//!
//! When a change to the outputs is intended (a real fix or a quality gain), run
//! `test.cmd golden_flat --nocapture`, check the printed table against the old one, and paste it over
//! `GOLDEN` below. The hash is FNV-1a 64 of the flat `NNN.obj` bytes.

mod common;

use common::{rgba_png, tmp};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;

type Px = [u8; 4];
const CLEAR: Px = [0, 0, 0, 0];
const BLACK: Px = [0, 0, 0, 255];

/// (file stem, status, stage, triangles, pieces, bodies, tries, silhouette, colour, FNV-1a 64 of the flat OBJ)
type Row = (&'static str, &'static str, &'static str, usize, usize, usize, usize, &'static str, &'static str, u64);

const GOLDEN: [Row; 5] = [
    ("010-dagger", "ok", "converted", 1216, 1, 1, 7, "1.000", "59.458", 0xeda1a5d924578bfd),
    ("020-shield", "ok", "converted", 86, 1, 1, 1, "0.966", "14.400", 0xd9c91108fd82a9f9),
    ("030-coins", "ok", "converted", 30, 3, 3, 1, "1.000", "9.167", 0xd536edfcc7fd8b5a),
    ("040-crate", "ok", "converted", 426, 1, 1, 1, "1.000", "1.750", 0xb99de2c2e07f86ea),
    ("050-plate", "ok", "slab (unconverted)", 84, 1, 0, 1, "null", "null", 0x4c6c149404fb7e1a),
];

fn canvas(w: usize, h: usize, f: impl Fn(i32, i32) -> Px) -> Vec<u8> {
    let mut px = Vec::with_capacity(w * h);
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            px.push(f(x, y));
        }
    }
    rgba_png(w, h, &px)
}

/// 16 x 16: a grey blade and a brown grip along the diagonal, no outline.
fn dagger() -> Vec<u8> {
    canvas(16, 16, |x, y| {
        let (d, t) = ((x - y).abs(), x + y);
        if d > 1 || !(4..=27).contains(&t) {
            CLEAR
        } else if t >= 20 {
            if d == 0 { [150, 90, 40, 255] } else { [110, 60, 25, 255] }
        } else if d == 0 {
            [210, 210, 220, 255]
        } else {
            [150, 150, 165, 255]
        }
    })
}

/// 16 x 16: a round shield with a black outline, a grey rim and striped wood.
fn shield() -> Vec<u8> {
    canvas(16, 16, |x, y| {
        let r2 = (2 * x - 15) * (2 * x - 15) + (2 * y - 15) * (2 * y - 15); // (2r)^2 from the centre
        if r2 > 15 * 15 {
            CLEAR
        } else if r2 > 13 * 13 {
            BLACK
        } else if r2 > 10 * 10 {
            [120, 120, 140, 255]
        } else if x % 3 == 0 {
            [90, 55, 20, 255]
        } else {
            [130, 80, 30, 255]
        }
    })
}

/// 16 x 16: three separate yellow coins near the bottom.
fn coins() -> Vec<u8> {
    canvas(16, 16, |x, y| {
        for (cx, cy) in [(3, 12), (8, 10), (12, 13)] {
            let (dx, dy) = ((x - cx).abs(), (y - cy).abs());
            if dx <= 1 && dy <= 1 {
                return if dx + dy == 0 { [250, 220, 90, 255] } else { [220, 180, 50, 255] };
            }
        }
        CLEAR
    })
}

/// 32 x 32 made of 2 x 2 blocks (a 2x upscale): a dark-outlined crate with a lighter lid.
fn crate_box() -> Vec<u8> {
    canvas(32, 32, |x, y| {
        let (x, y) = (x / 2, y / 2);
        if !(2..=13).contains(&x) || !(4..=13).contains(&y) {
            CLEAR
        } else if x == 2 || x == 13 || y == 4 || y == 13 {
            [30, 20, 12, 255]
        } else if y <= 6 {
            [200, 140, 70, 255]
        } else {
            [160, 100, 45, 255]
        }
    })
}

/// 6 x 4 with no recipe: stays a slab.
fn plate() -> Vec<u8> {
    canvas(6, 4, |x, _| if x < 3 { [200, 120, 40, 255] } else { [40, 120, 200, 255] })
}

const DAGGER: &str = r#"{"voximesh_recipe": 1, "item": "dagger", "parts": [
  {"name": "blade", "colours": ["d2d2dc", "9696a5"], "recipe": "blade", "spine": 1.5, "edge": 0.5},
  {"name": "grip", "rest": true, "recipe": "roll"}]}"#;
const SHIELD: &str = r#"{"voximesh_recipe": 1, "item": "shield", "colour": "gradient", "parts": [
  {"name": "rim", "colours": ["78788c"], "recipe": "rim", "width": 1.5, "rim": 2.5, "inner": 2},
  {"name": "wood", "rest": true, "recipe": "dome", "centre": 3.5, "rim": 1.5}]}"#;
const COINS: &str = r#"{"voximesh_recipe": 1, "item": "coins", "pieces": "separate", "parts": [
  {"name": "coin", "rest": true, "recipe": "ball"}]}"#;
const CRATE: &str = r#"{"voximesh_recipe": 1, "item": "crate", "scale": 2, "outline_dark": 40, "merge": 30, "parts": [
  {"name": "lid", "colours": ["c88c46"], "recipe": "box", "depth": 16, "shift": 1},
  {"name": "body", "rest": true, "recipe": "box", "depth": 16}]}"#;

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn fnv(b: &[u8]) -> u64 {
    b.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &x| (h ^ x as u64).wrapping_mul(0x0000_0100_0000_01b3))
}

fn field(row: &str, key: &str) -> String {
    let k = format!("\"{key}\": ");
    let i = row.find(&k).unwrap_or_else(|| panic!("no {key} in {row}")) + k.len();
    let rest = &row[i..];
    let end = if let Some(r) = rest.strip_prefix('"') { r.find('"').unwrap() + 2 } else { rest.find([',', '}']).unwrap() };
    rest[..end].trim_matches('"').to_string()
}

fn rows(dir: &Path) -> Vec<String> {
    let t = std::fs::read_to_string(dir.join("report.json")).unwrap();
    t.lines().filter(|l| l.trim_start().starts_with('{')).map(|s| s.to_string()).collect()
}

/// The five pictures and four recipes in a fresh folder.
fn inputs(name: &str) -> PathBuf {
    let d = tmp(name).join("in");
    std::fs::create_dir_all(&d).unwrap();
    for (stem, png, recipe) in [
        ("010-dagger", dagger(), Some(DAGGER)),
        ("020-shield", shield(), Some(SHIELD)),
        ("030-coins", coins(), Some(COINS)),
        ("040-crate", crate_box(), Some(CRATE)),
        ("050-plate", plate(), None),
    ] {
        std::fs::write(d.join(format!("{stem}.png")), png).unwrap();
        if let Some(r) = recipe {
            std::fs::write(d.join(format!("{stem}.recipe.json")), r).unwrap();
        }
    }
    d
}

fn batch(inp: &Path, out: &Path, extra: &[&str]) -> i32 {
    // --jobs 2 unless the caller sets its own (an option may be given only once)
    let mut args = vec!["--batch".to_string(), s(inp), "-o".into(), s(out)];
    if !extra.contains(&"--jobs") {
        args.extend(["--jobs".to_string(), "2".to_string()]);
    }
    args.extend(extra.iter().map(|a| a.to_string()));
    let o = Command::new(env!("CARGO_BIN_EXE_voximesh"))
        .args(&args)
        .env_remove("VOXIMESH_GATE_PICS")
        .creation_flags(0x08000000)
        .output()
        .unwrap();
    o.status.code().unwrap()
}

/// Every file of a folder, sorted by name, with its bytes.
fn files(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut v: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .map(|p| (p.file_name().unwrap().to_string_lossy().into_owned(), std::fs::read(&p).unwrap()))
        .collect();
    v.sort();
    v
}

fn assert_same_folder(a: &Path, b: &Path) {
    let (fa, fb) = (files(a), files(b));
    let names = |f: &[(String, Vec<u8>)]| f.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
    assert_eq!(names(&fa), names(&fb));
    for ((n, x), (_, y)) in fa.iter().zip(&fb) {
        assert!(x == y, "{n} differs between two runs");
    }
}

/// OBJ lines without comments, `vt` lines and the `/vt` part of face corners.
fn strip_uv(obj: &str) -> Vec<String> {
    obj.lines()
        .filter(|l| !l.starts_with("vt ") && !l.starts_with('#'))
        .map(|l| l.split(' ').map(|p| p.split('/').next().unwrap()).collect::<Vec<_>>().join(" "))
        .collect()
}

#[test]
fn golden_flat() {
    let inp = inputs("golden_flat");
    let out = inp.with_file_name("out");
    assert_eq!(batch(&inp, &out, &[]), 0, "every row must be ok");
    let r = rows(&out);
    assert_eq!(r.len(), GOLDEN.len());
    let mut table = String::new();
    let mut got = vec![];
    for (row, g) in r.iter().zip(GOLDEN) {
        assert!(field(row, "input").ends_with(&format!("{}.png", g.0)), "{row}");
        let id = &g.0[..3];
        let obj = std::fs::read(out.join(format!("{id}.obj"))).unwrap();
        let n = |k: &str| field(row, k).parse::<usize>().unwrap();
        let line = (
            field(row, "status"), field(row, "stage"), n("triangles"), n("pieces"), n("bodies"), n("tries"),
            field(row, "silhouette"), field(row, "colour"), fnv(&obj),
        );
        table += &format!(
            "    ({:?}, {:?}, {:?}, {}, {}, {}, {}, {:?}, {:?}, 0x{:016x}),\n",
            g.0, line.0, line.1, line.2, line.3, line.4, line.5, line.6, line.7, line.8
        );
        // the header's triangle count and the face lines agree with the report
        let text = String::from_utf8(obj).unwrap();
        assert_eq!(text.lines().filter(|l| l.starts_with("f ")).count(), line.2, "{}", g.0);
        assert!(text.contains(&format!("triangles {}\n", line.2)), "{}", g.0);
        got.push(line);
    }
    println!("actual table:\n{table}");
    for (line, g) in got.iter().zip(GOLDEN) {
        let want = (g.1.to_string(), g.2.to_string(), g.3, g.4, g.5, g.6, g.7.to_string(), g.8.to_string(), g.9);
        assert!(*line == want, "{} changed.\n got  {line:?}\n want {want:?}\nactual table:\n{table}", g.0);
    }
}

#[test]
fn golden_textured() {
    let inp = inputs("golden_tex");
    let (flat, tex) = (inp.with_file_name("flat"), inp.with_file_name("tex"));
    assert_eq!(batch(&inp, &flat, &[]), 0);
    assert_eq!(batch(&inp, &tex, &["--texture"]), 0);
    let (rf, rt) = (rows(&flat), rows(&tex));
    for ((a, b), g) in rf.iter().zip(&rt).zip(GOLDEN) {
        let id = &g.0[..3];
        // --texture changes neither the mesh nor a score
        for k in ["status", "stage", "triangles", "pieces", "bodies", "tries", "silhouette", "colour"] {
            assert_eq!(field(a, k), field(b, k), "{} {k}", g.0);
        }
        let fobj = std::fs::read_to_string(flat.join(format!("{id}.obj"))).unwrap();
        let tobj = std::fs::read_to_string(tex.join(format!("{id}.obj"))).unwrap();
        let png = tex.join(format!("{id}.png"));
        if g.2 != "converted" {
            // slab rows are not textured: same bytes, no picture
            assert_eq!(fobj, tobj, "{}", g.0);
            assert!(!png.exists());
            continue;
        }
        assert_eq!(strip_uv(&tobj), strip_uv(&fobj), "{}: faces differ from the flat OBJ", g.0);
        assert!(tobj.lines().filter(|l| l.starts_with("f ")).all(|l| l[2..].split(' ').all(|p| p.contains('/'))));
        for l in tobj.lines().filter(|l| l.starts_with("vt ")) {
            let uv: Vec<f64> = l[3..].split(' ').map(|v| v.parse().unwrap()).collect();
            assert!(uv.len() == 2 && uv.iter().all(|v| (0.0..=1.0).contains(v)), "{}: {l}", g.0);
        }
        // the texture is a PNG, a 2-wide atlas of the sprite
        let p = std::fs::read(&png).unwrap();
        let be = |o: usize| u32::from_be_bytes(p[o..o + 4].try_into().unwrap());
        let side = if id == "040" { 32 } else { 16 };
        assert_eq!((&p[..8], be(16), be(20)), (&[137u8, 80, 78, 71, 13, 10, 26, 10][..], 2 * side, side), "{}", g.0);
        let mtl = std::fs::read_to_string(tex.join(format!("{id}.mtl"))).unwrap();
        assert!(mtl.starts_with("# voximesh: texture nearest\n"), "{}", g.0);
        assert_eq!(mtl.matches("newmtl ").count(), mtl.matches(&format!("map_Kd {id}.png\n")).count(), "{}", g.0);
        assert!(field(b, "outputs").is_empty() || b.contains(&format!("\"{id}.png\"")), "{b}");
    }
}

#[test]
fn golden_deterministic() {
    let inp = inputs("golden_det");
    for (tag, extra) in [("flat", &[][..]), ("tex", &["--texture", "--voxels"][..]), ("bl", &["--target", "blender", "--texture"][..])] {
        let (a, b) = (inp.with_file_name(format!("{tag}-a")), inp.with_file_name(format!("{tag}-b")));
        let (ca, cb) = (batch(&inp, &a, extra), batch(&inp, &b, extra));
        assert_eq!((ca, cb), (0, 0), "{tag}");
        assert_same_folder(&a, &b);
    }
    // the job count does not change a byte either (report.txt names the job count, so it is left out)
    let (a, c) = (inp.with_file_name("flat-a"), inp.with_file_name("flat-c"));
    assert_eq!(batch(&inp, &c, &["--jobs", "1"]), 0);
    for ((n, x), (m, y)) in files(&a).iter().zip(&files(&c)) {
        assert_eq!(n, m);
        assert!(n == "report.txt" || x == y, "{n} differs between --jobs 2 and --jobs 1");
    }
}
