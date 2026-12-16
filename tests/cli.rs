mod common;

use common::{data, nested_main, rgba_png, tmp, two_model_vox, vox_bytes};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;

fn run(args: &[&str]) -> (i32, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_voximesh"))
        .args(args)
        .env_remove("VOXIMESH_GATE_PICS")
        .creation_flags(0x08000000)
        .output()
        .unwrap();
    (o.status.code().unwrap(), String::from_utf8_lossy(&o.stderr).into_owned())
}

fn plate() -> Vec<u8> {
    vox_bytes([2, 1, 1], &[[0, 0, 0, 1], [1, 0, 0, 2]])
}

fn rows(dir: &Path) -> Vec<String> {
    let t = std::fs::read_to_string(dir.join("report.json")).unwrap();
    t.lines().filter(|l| l.trim_start().starts_with('{')).map(|s| s.to_string()).collect()
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

#[test]
fn batch_continues_after_bad_file() {
    let d = tmp("bad");
    let inp = d.join("in");
    std::fs::create_dir_all(&inp).unwrap();
    std::fs::write(inp.join("003-dagger.vox"), plate()).unwrap();
    std::fs::write(inp.join("004-shortsword.vox"), plate()).unwrap();
    std::fs::write(inp.join("005-junk.vox"), [7u8; 10]).unwrap();
    let out = d.join("out");
    let (code, _) = run(&["--batch", &s(&inp), "-o", &s(&out)]);
    assert_eq!(code, 2);
    let r = rows(&out);
    assert_eq!(r.len(), 3);
    assert!(r[0].contains("\"status\": \"ok\""), "{}", r[0]);
    assert!(r[1].contains("\"status\": \"ok\""), "{}", r[1]);
    assert!(r[2].contains("\"status\": \"error\"") && !r[2].contains("\"reason\": \"\""), "{}", r[2]);
    assert!(out.join("003.obj").exists() && out.join("004.obj").exists());
    assert!(!out.join("005.obj").exists());
}

#[test]
fn not_flat_is_reported() {
    let d = tmp("thick");
    let f = d.join("001-thick.vox");
    std::fs::write(&f, vox_bytes([1, 3, 1], &[[0, 0, 0, 1], [0, 1, 0, 1], [0, 2, 0, 1]])).unwrap();
    let (code, _) = run(&[&s(&f), "-o", &s(&d.join("out"))]);
    assert_eq!(code, 2);
    assert!(rows(&d.join("out"))[0].contains("\"status\": \"needs-approach-a\""));
}

#[test]
fn empty_model() {
    let d = tmp("empty");
    let f = d.join("001-empty.vox");
    std::fs::write(&f, vox_bytes([4, 4, 4], &[])).unwrap();
    for t in ["uwr", "blender"] {
        let out = d.join(t);
        let (code, _) = run(&[&s(&f), "-o", &s(&out), "--target", t]);
        assert_eq!(code, 2);
        assert!(rows(&out)[0].contains("\"status\": \"empty\""));
        assert!(!out.join("001.obj").exists());
    }
}

#[test]
fn budget_number() {
    let d = tmp("budget");
    let f = d.join("001-plate.vox");
    std::fs::write(&f, vox_bytes([1, 1, 1], &[[0, 0, 0, 1]])).unwrap();
    let out = d.join("out");
    let (code, _) = run(&[&s(&f), "-o", &s(&out), "--budget", "10"]);
    assert_eq!(code, 2);
    let r = &rows(&out)[0];
    assert!(r.contains("\"status\": \"over-budget\""), "{r}");
    assert!(r.contains("\"reason\": \"12 triangles > 10\""), "{r}");
    assert!(r.contains("slab (unconverted)"));
    let out2 = d.join("out2");
    let (code, _) = run(&[&s(&f), "-o", &s(&out2), "--budget", "12"]);
    assert_eq!(code, 0);
    let (code, _) = run(&[&s(&f), "-o", &s(&d.join("out3")), "--target", "blender", "--budget", "6"]);
    assert_eq!(code, 0);
    let (code, _) = run(&[&s(&f), "-o", &s(&d.join("out4")), "--target", "blender", "--budget", "5"]);
    assert_eq!(code, 2);
}

#[test]
fn jobs_capped() {
    let d = tmp("jobs");
    let inp = d.join("in");
    std::fs::create_dir_all(&inp).unwrap();
    std::fs::write(inp.join("003-dagger.vox"), plate()).unwrap();
    let out = d.join("out");
    let (code, _) = run(&["--batch", &s(&inp), "-o", &s(&out), "--jobs", "40"]);
    assert_eq!(code, 0);
    let t = std::fs::read_to_string(out.join("report.txt")).unwrap();
    assert_eq!(t.lines().last().unwrap(), "jobs 18");
}

#[test]
fn deterministic_batch() {
    let Some(items) = data("uwr-items") else { return };
    let d = tmp("det");
    let inp = d.join("in");
    std::fs::create_dir_all(&inp).unwrap();
    let mut n = 0;
    for e in std::fs::read_dir(&items).unwrap().take(12) {
        let p = e.unwrap().path();
        std::fs::copy(&p, inp.join(p.file_name().unwrap())).unwrap();
        n += 1;
    }
    for t in ["uwr", "blender"] {
        let (a, b) = (d.join(format!("a-{t}")), d.join(format!("b-{t}")));
        run(&["--batch", &s(&inp), "-o", &s(&a), "--target", t, "--jobs", "7"]);
        run(&["--batch", &s(&inp), "-o", &s(&b), "--target", t, "--jobs", "3"]);
        let ja = std::fs::read(a.join("report.json")).unwrap();
        assert_eq!(rows(&a).len(), n);
        assert_eq!(ja, std::fs::read(b.join("report.json")).unwrap());
        let mut files = 0;
        for e in std::fs::read_dir(&a).unwrap() {
            let name = e.unwrap().file_name();
            if name == "report.txt" {
                continue; // holds the job count
            }
            assert_eq!(std::fs::read(a.join(&name)).unwrap(), std::fs::read(b.join(&name)).unwrap());
            files += 1;
        }
        assert!(files > n);
    }
}

#[test]
fn duplicate_item_number() {
    let d = tmp("dup");
    let inp = d.join("in");
    std::fs::create_dir_all(&inp).unwrap();
    std::fs::write(inp.join("003-a.vox"), plate()).unwrap();
    std::fs::write(inp.join("003-b.vox"), plate()).unwrap();
    let out = d.join("out");
    let (code, _) = run(&["--batch", &s(&inp), "-o", &s(&out)]);
    assert_eq!(code, 2);
    let r = rows(&out);
    assert!(r[0].contains("\"status\": \"ok\""));
    assert!(r[1].contains("duplicate item number 003"), "{}", r[1]);
}

#[test]
fn bad_arguments() {
    assert_eq!(run(&[]).0, 1);
    assert_eq!(run(&["x.vox"]).0, 1);
    let d = tmp("badargs");
    assert_eq!(run(&["x.vox", "-o", &s(&d.join("none")), "--budget", "zero"]).0, 1);
}

#[test]
fn warns_on_several_models() {
    let d = tmp("warn");
    let f = d.join("001-two.vox");
    std::fs::write(&f, two_model_vox()).unwrap();
    let out = d.join("out");
    let (code, _) = run(&[&s(&f), "-o", &s(&out)]);
    assert_eq!(code, 0);
    let r = &rows(&out)[0];
    assert!(r.contains("\"status\": \"ok\""), "{r}");
    assert!(r.contains("\"warnings\": [\"2 models in file, using the first\"]"), "{r}");
    let txt = std::fs::read_to_string(out.join("report.txt")).unwrap();
    assert!(txt.contains("  warning: 2 models in file, using the first"), "{txt}");
}

#[test]
fn duplicate_name_case_insensitive() {
    let d = tmp("case");
    let a = d.join("A.vox");
    let b = d.join("sub-a").join("a.vox");
    std::fs::create_dir_all(b.parent().unwrap()).unwrap();
    std::fs::write(&a, vox_bytes([1, 1, 1], &[[0, 0, 0, 1]])).unwrap();
    std::fs::write(&b, vox_bytes([1, 1, 1], &[[0, 0, 0, 1]])).unwrap();
    let list = d.join("list.txt");
    std::fs::write(&list, format!("{}\n{}\n", s(&a), s(&b))).unwrap();
    for n in 0..2 {
        let out = d.join(format!("out{n}"));
        let (code, _) = run(&["--batch", &s(&list), "-o", &s(&out), "--target", "blender", "--jobs", "4"]);
        assert_eq!(code, 2);
        let r = rows(&out);
        assert!(r[0].contains("\"status\": \"ok\""), "{}", r[0]);
        assert!(r[1].contains("\"status\": \"error\"") && r[1].contains("duplicate output name"), "{}", r[1]);
    }
}

#[test]
fn batch_survives_nested_main() {
    let d = tmp("nested");
    let inp = d.join("in");
    std::fs::create_dir_all(&inp).unwrap();
    std::fs::write(inp.join("001-bomb.vox"), nested_main(200_000)).unwrap();
    std::fs::write(inp.join("002-good.vox"), plate()).unwrap();
    let out = d.join("out");
    let (code, _) = run(&["--batch", &s(&inp), "-o", &s(&out)]);
    assert_eq!(code, 2);
    let r = rows(&out);
    assert_eq!(r.len(), 2);
    assert!(r[0].contains("\"status\": \"error\"") && r[0].contains("nested MAIN"), "{}", r[0]);
    assert!(r[1].contains("\"status\": \"ok\""), "{}", r[1]);
    assert!(out.join("002.obj").exists());
}

#[test]
fn gate_fail_row() {
    let d = tmp("gatefail");
    let f = d.join("001-diag.vox");
    std::fs::write(&f, vox_bytes([2, 1, 2], &[[0, 0, 0, 1], [1, 0, 1, 1]])).unwrap();
    let out = d.join("out");
    let (code, _) = run(&[&s(&f), "-o", &s(&out)]);
    assert_eq!(code, 2);
    let r = &rows(&out)[0];
    assert!(r.contains("\"status\": \"gate-fail\""), "{r}");
    assert!(r.contains("2 pieces"), "{r}");
    assert!(out.join("001.obj").exists() && out.join("001.mtl").exists());
    let txt = std::fs::read_to_string(out.join("report.txt")).unwrap();
    assert!(txt.contains("[slab (unconverted)]"), "{txt}");
    assert!(txt.contains("gate-fail"), "{txt}");
}

#[test]
fn blender_stem_is_sanitised() {
    let d = tmp("sanitise");
    let f = d.join("my item.vox");
    std::fs::write(&f, plate()).unwrap();
    let out = d.join("out");
    let (code, _) = run(&[&s(&f), "-o", &s(&out), "--target", "blender"]);
    assert_eq!(code, 0);
    for n in ["my_item.obj", "my_item.mtl", "my_item.glb"] {
        assert!(out.join(n).exists(), "{n}");
    }
    let obj = std::fs::read_to_string(out.join("my_item.obj")).unwrap();
    assert!(obj.contains("mtllib my_item.mtl\no item_my_item\n"), "{obj}");
    assert!(rows(&out)[0].contains("my_item.obj"));
}

#[test]
fn stale_outputs_are_removed() {
    let d = tmp("stale");
    let f = d.join("001-x.vox");
    for t in ["uwr", "blender"] {
        let out = d.join(t);
        std::fs::write(&f, plate()).unwrap();
        assert_eq!(run(&[&s(&f), "-o", &s(&out), "--target", t]).0, 0);
        assert!(out.join("001.obj").exists() || out.join("001-x.obj").exists());
        // the same model becomes empty: its old files must not stay beside the empty row
        std::fs::write(&f, vox_bytes([4, 4, 4], &[])).unwrap();
        std::fs::write(out.join("unrelated.txt"), "keep").unwrap();
        assert_eq!(run(&[&s(&f), "-o", &s(&out), "--target", t]).0, 2);
        assert!(rows(&out)[0].contains("\"status\": \"empty\""));
        for n in ["001.obj", "001.mtl", "001-x.obj", "001-x.mtl", "001-x.glb"] {
            assert!(!out.join(n).exists(), "{t}: stale {n}");
        }
        assert!(out.join("unrelated.txt").exists());
    }
}

#[test]
fn list_paths_are_relative_to_the_list_file() {
    let d = tmp("listrel");
    std::fs::create_dir_all(d.join("models")).unwrap();
    std::fs::write(d.join("models").join("007-a.vox"), plate()).unwrap();
    std::fs::write(d.join("list.txt"), "# comment\nmodels/007-a.vox\n").unwrap();
    let out = d.join("out");
    // the test process runs in another working directory than the list file's folder
    let (code, _) = run(&["--batch", &s(&d.join("list.txt")), "-o", &s(&out)]);
    assert_eq!(code, 0);
    assert!(out.join("007.obj").exists());
}

#[test]
fn reads_real_item() {
    let Some(items) = data("uwr-items") else { return };
    let d = tmp("real");
    let (code, _) = run(&[&s(&items.join("003-dagger.vox")), "-o", &s(&d)]);
    assert_eq!(code, 0);
    assert!(Path::new(&d).join("003.obj").exists());
}

const RECIPE: &str = r#"{"voximesh_recipe":1,"parts":[{"name":"p","rest":true,"recipe":"slab","thickness":2}]}"#;

fn plank_png() -> Vec<u8> {
    let (a, b) = ([200u8, 120, 40, 255], [160u8, 90, 30, 255]);
    let mut px = vec![];
    for y in 0..3 {
        for _ in 0..8 {
            px.push(if y == 0 { a } else { b });
        }
    }
    rgba_png(8, 3, &px)
}

fn plate_png() -> Vec<u8> {
    let (a, b) = ([200u8, 120, 40, 255], [40u8, 120, 200, 255]);
    rgba_png(3, 2, &[a, a, b, a, b, b])
}

fn json_field(row: &str, key: &str) -> String {
    let k = format!("\"{key}\": ");
    let i = row.find(&k).unwrap_or_else(|| panic!("no {key} in {row}")) + k.len();
    let rest = &row[i..];
    let end = if rest.starts_with('"') {
        rest[1..].find('"').unwrap() + 2
    } else {
        rest.find(|c| c == ',' || c == '}').unwrap()
    };
    rest[..end].trim_matches('"').to_string()
}

fn plank_dir(name: &str) -> std::path::PathBuf {
    let d = tmp(name);
    std::fs::write(d.join("002-plank.png"), plank_png()).unwrap();
    std::fs::write(d.join("002-plank.recipe.json"), RECIPE).unwrap();
    d
}

#[test]
fn png_without_recipe_is_slab() {
    let d = tmp("png_slab");
    let f = d.join("001-plate.png");
    std::fs::write(&f, plate_png()).unwrap();
    let out = d.join("out");
    let (code, _) = run(&[&s(&f), "-o", &s(&out)]);
    assert_eq!(code, 0);
    let r = &rows(&out)[0];
    assert_eq!(json_field(r, "status"), "ok", "{r}");
    assert_eq!(json_field(r, "stage"), "slab (unconverted)", "{r}");
    assert_eq!(json_field(r, "silhouette"), "null", "{r}");
    assert!(out.join("001.obj").exists());
}

#[test]
fn recipe_converts() {
    let d = plank_dir("recipe_conv");
    let out = d.join("out");
    let (code, e) = run(&[&s(&d.join("002-plank.png")), "-o", &s(&out)]);
    let r = &rows(&out)[0];
    assert_eq!(code, 0, "{e} {r}");
    assert_eq!(json_field(r, "status"), "ok", "{r}");
    assert_eq!(json_field(r, "stage"), "converted", "{r}");
    assert_eq!(json_field(r, "bodies"), "1", "{r}");
    assert!(json_field(r, "silhouette").parse::<f64>().unwrap() >= 0.95, "{r}");
    assert_eq!(json_field(r, "recipe"), "002-plank.recipe.json", "{r}");
    let obj = std::fs::read_to_string(out.join("002.obj")).unwrap();
    assert!(obj.contains("converted: recipe 002-plank.recipe.json"), "{obj}");
    let txt = std::fs::read_to_string(out.join("report.txt")).unwrap();
    assert!(txt.contains("  sil "), "{txt}");
}

#[test]
fn batch_mixes_paths() {
    let d = plank_dir("batch_mix");
    std::fs::write(d.join("003-other.png"), plate_png()).unwrap();
    let out = d.join("out");
    let (code, _) = run(&["--batch", &s(&d), "-o", &s(&out)]);
    assert_eq!(code, 0);
    let r = rows(&out);
    assert_eq!(r.len(), 2);
    assert_eq!(json_field(&r[0], "stage"), "converted", "{}", r[0]);
    assert_eq!(json_field(&r[1], "stage"), "slab (unconverted)", "{}", r[1]);
}

#[test]
fn recipes_dir_flag() {
    let d = plank_dir("recipes_dir");
    let rd = d.join("recipes");
    std::fs::create_dir_all(&rd).unwrap();
    std::fs::rename(d.join("002-plank.recipe.json"), rd.join("002-plank.recipe.json")).unwrap();
    let out = d.join("out");
    let (code, _) = run(&[&s(&d.join("002-plank.png")), "-o", &s(&out), "--recipes", &s(&rd)]);
    assert_eq!(code, 0);
    assert_eq!(json_field(&rows(&out)[0], "stage"), "converted");
    // without the flag the recipe is not found any more
    let out2 = d.join("out2");
    run(&[&s(&d.join("002-plank.png")), "-o", &s(&out2)]);
    assert_eq!(json_field(&rows(&out2)[0], "stage"), "slab (unconverted)");
}

#[test]
fn recipe_flag_single_input() {
    let d = plank_dir("recipe_flag");
    let rf = d.join("elsewhere.json");
    std::fs::rename(d.join("002-plank.recipe.json"), &rf).unwrap();
    let out = d.join("out");
    let (code, _) = run(&[&s(&d.join("002-plank.png")), "-o", &s(&out), "--recipe", &s(&rf)]);
    assert_eq!(code, 0);
    assert_eq!(json_field(&rows(&out)[0], "recipe"), "elsewhere.json");
}

#[test]
fn bad_recipe_row() {
    let d = tmp("bad_recipe");
    std::fs::write(d.join("002-plank.png"), plank_png()).unwrap();
    std::fs::write(
        d.join("002-plank.recipe.json"),
        r#"{"voximesh_recipe":1,"parts":[{"name":"p","rest":true,"recipe":"slab","thiknes":2}]}"#,
    )
    .unwrap();
    std::fs::write(d.join("003-other.png"), plate_png()).unwrap();
    let out = d.join("out");
    let (code, _) = run(&["--batch", &s(&d), "-o", &s(&out)]);
    assert_eq!(code, 2);
    let r = rows(&out);
    assert_eq!(json_field(&r[0], "status"), "error", "{}", r[0]);
    // the message names the file, the part, the key and what the part takes
    assert!(
        json_field(&r[0], "reason").starts_with("recipe 002-plank.recipe.json: part p: unknown key thiknes (did you mean thickness?); a slab part takes "),
        "{}",
        r[0]
    );
    assert_eq!(json_field(&r[1], "status"), "ok", "{}", r[1]);
}

#[test]
fn recipe_errors_from_the_sprite_name_the_file() {
    let d = tmp("bad_recipe_region");
    std::fs::write(d.join("002-plank.png"), plank_png()).unwrap();
    std::fs::write(
        d.join("002-plank.recipe.json"),
        r#"{"voximesh_recipe":1,"parts":[{"name":"p","regions":[9],"recipe":"slab","thickness":2}]}"#,
    )
    .unwrap();
    let out = d.join("out");
    let (code, _) = run(&[&s(&d.join("002-plank.png")), "-o", &s(&out)]);
    assert_eq!(code, 2);
    let r = &rows(&out)[0];
    assert_eq!(json_field(r, "reason"), "recipe 002-plank.recipe.json: part p names region 9 but the sprite has 2 regions", "{r}");
    std::fs::write(d.join("002-plank.recipe.json"), "{\n  \"voximesh_recipe\": 1,\n  \"parts\": [}\n").unwrap();
    run(&[&s(&d.join("002-plank.png")), "-o", &s(&out)]);
    let r = &rows(&out)[0];
    assert!(json_field(r, "reason").starts_with("recipe 002-plank.recipe.json: line 3 col 13: "), "{r}");
}

#[test]
fn recipe_on_thick_vox() {
    let d = tmp("thick_recipe");
    let mut v = vec![];
    // 3 deep (y): a 2-deep block would still count as flat
    for x in 0..2 {
        for y in 0..3 {
            for z in 0..2 {
                v.push([x, y, z, 1]);
            }
        }
    }
    std::fs::write(d.join("001-block.vox"), vox_bytes([2, 3, 2], &v)).unwrap();
    std::fs::write(d.join("001-block.recipe.json"), RECIPE).unwrap();
    let out = d.join("out");
    let (code, _) = run(&[&s(&d.join("001-block.vox")), "-o", &s(&out)]);
    assert_eq!(code, 2);
    let r = &rows(&out)[0];
    assert_eq!(json_field(r, "status"), "error", "{r}");
    assert!(r.contains("recipe needs a flat model"), "{r}");
}

#[test]
fn recipe_flag_with_batch() {
    let d = plank_dir("recipe_batch");
    let (code, _) = run(&["--batch", &s(&d), "-o", &s(&d.join("out")), "--recipe", &s(&d.join("002-plank.recipe.json"))]);
    assert_eq!(code, 1);
}

#[test]
fn regions_prints_map() {
    let d = tmp("regions");
    let f = d.join("001-plate.png");
    std::fs::write(&f, plate_png()).unwrap();
    let o = Command::new(env!("CARGO_BIN_EXE_voximesh"))
        .args(["--regions", &s(&f)])
        .creation_flags(0x08000000)
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&o.stdout).starts_with("regions 2"));
    assert_eq!(run(&["--regions", &s(&d.join("missing.png"))]).0, 1);
    assert_eq!(run(&["--regions", &s(&f), "--outline", "keep"]).0, 0);
    assert_eq!(run(&["--regions", &s(&f), "--merge", "766"]).0, 1);
    assert_eq!(run(&[&s(&f), "-o", &s(&d.join("out")), "--merge", "40"]).0, 1);
}

/// A 128 px picture of 2-colour stripes 1 px wide, 20 apart in colour: thousands of regions, or 1 merged.
fn stripes_png() -> Vec<u8> {
    let px: Vec<[u8; 4]> = (0..128 * 128).map(|i| if (i % 128) % 2 == 0 { [200, 120, 40, 255] } else { [210, 130, 40, 255] }).collect();
    rgba_png(128, 128, &px)
}

#[test]
fn regions_merge_and_compact_map() {
    let d = tmp("regions_merge");
    let f = d.join("001-stripes.png");
    std::fs::write(&f, stripes_png()).unwrap();
    let out = |extra: &[&str]| {
        let mut a = vec!["--regions", f.to_str().unwrap()];
        a.extend_from_slice(extra);
        let o = Command::new(env!("CARGO_BIN_EXE_voximesh")).args(&a).creation_flags(0x08000000).output().unwrap();
        assert_eq!(o.status.code(), Some(0));
        String::from_utf8_lossy(&o.stdout).into_owned()
    };
    let t = out(&[]);
    assert!(t.starts_with("regions 128 (map 32x32, one cell = 4x4 px, most common region)\n"), "{}", &t[..80]);
    assert_eq!(t.lines().count(), 1 + 32 + 128);
    let t = out(&["--merge", "20"]);
    assert!(t.starts_with("regions 1 (map 32x32"), "{}", &t[..80]);
    assert!(t.ends_with("1 c87828 pixels 16384 first 0,0\n"), "{t}");
}

#[test]
fn regions_closed_pipe_is_quiet() {
    use std::process::Stdio;
    let d = tmp("regions_pipe");
    let f = d.join("001-checks.png");
    // a checkerboard: 16384 one-pixel regions, a long region list
    let px: Vec<[u8; 4]> = (0..128 * 128).map(|i| if (i % 128 + i / 128) % 2 == 0 { [200, 120, 40, 255] } else { [40, 120, 200, 255] }).collect();
    std::fs::write(&f, rgba_png(128, 128, &px)).unwrap();
    let mut c = Command::new(env!("CARGO_BIN_EXE_voximesh"))
        .args(["--regions", &s(&f)])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(0x08000000)
        .spawn()
        .unwrap();
    drop(c.stdout.take()); // the reader goes away (like `| head`)
    let o = c.wait_with_output().unwrap();
    let e = String::from_utf8_lossy(&o.stderr);
    assert!(!e.contains("panicked") && !e.contains("failed printing"), "{e}");
    assert_eq!(o.status.code(), Some(0), "{e}");
}

#[test]
fn separate_pieces_row() {
    let d = tmp("separate");
    let a = [200u8, 120, 40, 255];
    let t = [0u8; 4];
    let mut px = vec![];
    for _ in 0..4 {
        for x in 0..11 {
            px.push(if x == 3 || x == 7 { t } else { a });
        }
    }
    std::fs::write(d.join("004-bits.png"), rgba_png(11, 4, &px)).unwrap();
    std::fs::write(
        d.join("004-bits.recipe.json"),
        r#"{"voximesh_recipe":1,"pieces":"separate","parts":[{"name":"p","rest":true,"recipe":"slab","thickness":2}]}"#,
    )
    .unwrap();
    let out = d.join("out");
    let (code, _) = run(&[&s(&d.join("004-bits.png")), "-o", &s(&out)]);
    let r = &rows(&out)[0];
    assert_eq!(code, 0, "{r}");
    assert_eq!(json_field(r, "status"), "ok", "{r}");
    assert_eq!(json_field(r, "bodies"), "3", "{r}");
    assert_eq!(json_field(r, "pieces"), "3", "{r}");
}

#[test]
fn converted_deterministic() {
    let d = plank_dir("conv_det");
    let (a, b) = (d.join("a"), d.join("b"));
    run(&[&s(&d.join("002-plank.png")), "-o", &s(&a)]);
    run(&[&s(&d.join("002-plank.png")), "-o", &s(&b)]);
    for n in ["002.obj", "002.mtl", "report.json"] {
        assert_eq!(std::fs::read(a.join(n)).unwrap(), std::fs::read(b.join(n)).unwrap(), "{n}");
    }
}

#[test]
fn voxels_flag() {
    let d = plank_dir("voxels");
    let out = d.join("out");
    let (code, _) = run(&[&s(&d.join("002-plank.png")), "-o", &s(&out), "--voxels"]);
    assert_eq!(code, 0);
    let v = std::fs::read(out.join("002.stage0.vox")).unwrap();
    assert_eq!(&v[..4], b"VOX ");
    let i = v.windows(4).position(|w| w == b"SIZE").unwrap();
    let n = |o: usize| u32::from_le_bytes(v[i + 12 + o..i + 16 + o].try_into().unwrap());
    assert_eq!((n(0), n(8)), (32, 12));
    assert!(rows(&out)[0].contains("002.stage0.vox"));
    // a later run without the flag removes the stale file
    run(&[&s(&d.join("002-plank.png")), "-o", &s(&out)]);
    assert!(!out.join("002.stage0.vox").exists());
}

/// (min u, max u, min v, max v) of the `vt` lines, and (v count, vt count).
fn uv_bounds(obj: &str) -> ([f64; 4], (usize, usize)) {
    let mut b = [f64::MAX, f64::MIN, f64::MAX, f64::MIN];
    for l in obj.lines().filter(|l| l.starts_with("vt ")) {
        let t: Vec<f64> = l[3..].split(' ').map(|s| s.parse().unwrap()).collect();
        b = [b[0].min(t[0]), b[1].max(t[0]), b[2].min(t[1]), b[3].max(t[1])];
    }
    let n = |p: &str| obj.lines().filter(|l| l.starts_with(p)).count();
    (b, (n("v "), n("vt ")))
}

#[test]
fn texture_flag() {
    let d = plank_dir("texture");
    let out = d.join("out");
    let (code, e) = run(&[&s(&d.join("002-plank.png")), "-o", &s(&out), "--texture"]);
    assert_eq!(code, 0, "{e}");
    let row = &rows(&out)[0];
    assert!(row.contains(r#""outputs": ["002.obj", "002.mtl", "002.png"]"#), "{row}");
    // the textured model is scored too: the plank's texture is the sprite itself, so the only distance left is
    // where a 3-row picture's row edge falls inside a picture pixel of the 32-row grid (0.625); the flat colour is
    // one tone for both rows (27.5). UVs pulled half a texel inside squeezed the picture: 7.5
    assert_eq!(json_field(row, "colour_textured"), "0.625", "{row}");
    assert_eq!(json_field(row, "colour"), "27.500", "{row}");
    assert!(std::fs::read_to_string(out.join("report.txt")).unwrap().contains(" tex col 1"));
    // the texture is the sprite (no outline, nothing transparent)
    assert_eq!(std::fs::read(out.join("002.png")).unwrap()[..8], [137, 80, 78, 71, 13, 10, 26, 10]);
    let obj = std::fs::read_to_string(out.join("002.obj")).unwrap();
    let mtl = std::fs::read_to_string(out.join("002.mtl")).unwrap();
    assert!(mtl.starts_with("# voximesh: texture nearest\nnewmtl c_"), "{mtl}");
    // every material keeps its Kd and gets the texture
    assert_eq!(mtl.matches("newmtl ").count(), mtl.matches("map_Kd 002.png\n").count());
    assert_eq!(mtl.matches("newmtl ").count(), mtl.matches("\nKd ").count());
    assert!(obj.contains("# texture: 002.png = sprite pixels, planar from the front, nearest\n"));
    let (b, (nv, nvt)) = uv_bounds(&obj);
    assert!(nvt >= nv);
    // the plank fills the picture: front UVs span the left half, side UVs the right half of the 16 x 3
    // atlas, exactly (the right edge a hair short, so nearest sampling stays in its half)
    for (k, want) in b.iter().zip([0.0, 1.0, 0.0, 1.0]) {
        assert!((k - want).abs() < 1e-4, "{b:?}");
    }
    assert!(obj.lines().filter(|l| l.starts_with("f ")).all(|l| l[2..].split(' ').all(|p| p.contains('/'))));
    // the faces are the same as without the flag
    let flat = d.join("flat");
    run(&[&s(&d.join("002-plank.png")), "-o", &s(&flat)]);
    let fobj = std::fs::read_to_string(flat.join("002.obj")).unwrap();
    assert!(!fobj.contains("vt ") && !flat.join("002.png").exists());
    assert!(!rows(&flat)[0].contains("colour_textured"));
    // without vt lines, /vt parts and comments it is the flat OBJ (uwr reads usemtl c_RRGGBB only)
    let strip = |o: &str| -> Vec<String> {
        o.lines()
            .filter(|l| !l.starts_with("vt ") && !l.starts_with('#'))
            .map(|l| l.split(' ').map(|p| p.split('/').next().unwrap()).collect::<Vec<_>>().join(" "))
            .collect()
    };
    assert_eq!(strip(&obj), strip(&fobj));
    let png = std::fs::read(out.join("002.png")).unwrap();
    assert_eq!(u32::from_be_bytes(png[16..20].try_into().unwrap()), 16); // 2-wide atlas of the 8 px plank
    // two runs give the same bytes
    let again = d.join("again");
    run(&[&s(&d.join("002-plank.png")), "-o", &s(&again), "--texture"]);
    for f in ["002.obj", "002.mtl", "002.png"] {
        assert_eq!(std::fs::read(out.join(f)).unwrap(), std::fs::read(again.join(f)).unwrap(), "{f}");
    }
    // a later --texture run that fails removes the stale texture
    std::fs::write(d.join("002-plank.recipe.json"), "{").unwrap();
    run(&[&s(&d.join("002-plank.png")), "-o", &s(&out), "--texture"]);
    assert!(!out.join("002.png").exists());
}

#[test]
fn texture_recipe_key_and_blender() {
    let d = tmp("texture_key");
    std::fs::write(d.join("002-plank.png"), plank_png()).unwrap();
    std::fs::write(d.join("002-plank.recipe.json"), RECIPE.replace(r#""voximesh_recipe":1"#, r#""voximesh_recipe":1,"texture":true"#)).unwrap();
    let out = d.join("out");
    let (code, e) = run(&[&s(&d.join("002-plank.png")), "-o", &s(&out)]);
    assert_eq!(code, 0, "{e}");
    assert!(out.join("002.png").exists());
    // Blender: UVs line up with the picture too (the glb stays untextured)
    let bl = d.join("bl");
    let (code, e) = run(&[&s(&d.join("002-plank.png")), "-o", &s(&bl), "--target", "blender"]);
    assert_eq!(code, 0, "{e}");
    let row = &rows(&bl)[0];
    assert!(row.contains(r#""outputs": ["002-plank.obj", "002-plank.mtl", "002-plank.glb", "002-plank.png"]"#), "{row}");
    let (b, (nv, nvt)) = uv_bounds(&std::fs::read_to_string(bl.join("002-plank.obj")).unwrap());
    assert!(nvt >= nv);
    // the glb embeds the texture
    let glb = std::fs::read(bl.join("002-plank.glb")).unwrap();
    let gj = String::from_utf8_lossy(&glb);
    assert!(gj.contains("\"baseColorTexture\"") && gj.contains("\"TEXCOORD_0\"") && gj.contains("image/png"));
    for (k, want) in b.iter().zip([0.0, 1.0, 0.0, 1.0]) {
        assert!((k - want).abs() < 1e-4, "{b:?}");
    }
    // the texture would replace the input: an error row, the input stays
    let before = std::fs::read(d.join("002-plank.png")).unwrap();
    let (code, _) = run(&[&s(&d.join("002-plank.png")), "-o", &s(&d), "--target", "blender"]);
    assert_eq!(code, 2);
    let row = &rows(&d)[0];
    assert!(row.contains("texture 002-plank.png would overwrite the input"), "{row}");
    assert_eq!(std::fs::read(d.join("002-plank.png")).unwrap(), before);
}

#[test]
fn texture_square_flag() {
    let d = plank_dir("texture_square");
    let out = d.join("out");
    let (code, e) = run(&[&s(&d.join("002-plank.png")), "-o", &s(&out), "--texture-square", "64"]);
    assert_eq!(code, 0, "{e}");
    assert!(rows(&out)[0].contains(r#""outputs": ["002.obj", "002.mtl", "002.png"]"#));
    // 64 x 64, 8-bit RGBA
    let png = std::fs::read(out.join("002.png")).unwrap();
    let be = |o: usize| u32::from_be_bytes(png[o..o + 4].try_into().unwrap());
    assert_eq!((be(16), be(20), png[24], png[25]), (64, 64, 8, 6));
    let obj = std::fs::read_to_string(out.join("002.obj")).unwrap();
    // the 16 x 3 atlas x4 = 64 x 12 at the top: u spans the picture, v its top 12 rows (the right edge and the
    // foot a hair inside)
    assert!(obj.contains("# texture: 002.png 64x64 RGBA = sprite pixels x4, planar from the front, nearest; atlas 64x12 in the top left (left half front and back, right half sides)\n"), "{obj}");
    let (b, _) = uv_bounds(&obj);
    for (k, want) in b.iter().zip([0.0, 1.0, 1.0 - 12.0 / 64.0, 1.0]) {
        assert!((k - want).abs() < 1e-4, "{b:?}");
    }
    assert!(obj.lines().filter(|l| l.starts_with("f ")).all(|l| l[2..].split(' ').all(|p| p.contains('/'))));
    // geometry and material groups are those of the plain --texture run
    let plain = d.join("plain");
    run(&[&s(&d.join("002-plank.png")), "-o", &s(&plain), "--texture"]);
    let geo = |o: &str| -> Vec<String> {
        o.lines()
            .filter(|l| !l.starts_with("vt ") && !l.starts_with('#'))
            .map(|l| l.split(' ').map(|p| p.split('/').next().unwrap()).collect::<Vec<_>>().join(" "))
            .collect()
    };
    assert_eq!(geo(&obj), geo(&std::fs::read_to_string(plain.join("002.obj")).unwrap()));
    assert_eq!(std::fs::read(out.join("002.mtl")).unwrap(), std::fs::read(plain.join("002.mtl")).unwrap());
    // an atlas that does not fit is an error row; a size that is no power of two a usage error
    let (code, _) = run(&[&s(&d.join("002-plank.png")), "-o", &s(&out), "--texture-square", "16"]);
    assert_eq!(code, 0);
    std::fs::write(d.join("040-wide.png"), rgba_png(40, 3, &vec![[200u8, 120, 40, 255]; 120])).unwrap();
    std::fs::write(d.join("040-wide.recipe.json"), RECIPE).unwrap();
    let (code, _) = run(&[&s(&d.join("040-wide.png")), "-o", &s(&out), "--texture-square", "64"]);
    assert_eq!(code, 2);
    let row = &rows(&out)[0];
    assert!(row.contains("texture: the 80x3 atlas of a 40x3 sprite does not fit 64x64"), "{row}");
    assert!(!out.join("040.png").exists() && !out.join("040.obj").exists());
    let (code, e) = run(&[&s(&d.join("002-plank.png")), "-o", &s(&out), "--texture-square", "100"]);
    assert_eq!(code, 1);
    assert!(e.contains("--texture-square needs a power of two from 16 to 4096"), "{e}");
}

/// The 48 px crate drawing the unit tests gate on (the first case of
/// crates_at_other_sizes_and_angles_pass_the_gate), redrawn here as a PNG: the hexagon
/// silhouette split into the three visible faces' sectors, each face flat green/blue/red.
fn crate_png(size: usize, dims: [f64; 3], yaw: f64, pitch: f64, near: (f64, f64)) -> Vec<u8> {
    let (th, ph) = (yaw.to_radians(), pitch.to_radians());
    let e = [
        [dims[0] * th.cos(), dims[0] * th.sin() * ph.sin(), dims[0] * th.sin() * ph.cos()],
        [-dims[1] * th.sin(), dims[1] * th.cos() * ph.sin(), dims[1] * th.cos() * ph.cos()],
        [0.0, -dims[2] * ph.cos(), dims[2] * ph.sin()],
    ];
    let d = [(e[0][0], e[0][1]), (e[1][0], e[1][1]), (e[2][0], e[2][1])];
    let cols = [[0u8, 255, 0, 255], [0, 0, 255, 255], [255, 0, 0, 255]];
    let mut px = vec![[0u8, 0, 0, 0]; size * size];
    for py in 0..size {
        for x in 0..size {
            let (xx, yy) = (x as f64 + 0.5 - near.0, (size - py) as f64 - 0.5 - near.1);
            let mut best = (3usize, 0.0, 0.0, f64::NEG_INFINITY);
            for a in 0..3 {
                let (j, k) = [(1, 2), (0, 2), (0, 1)][a];
                let det = d[j].0 * d[k].1 - d[j].1 * d[k].0;
                if det.abs() < 1e-12 {
                    continue;
                }
                let sj = (xx * d[k].1 - yy * d[k].0) / det;
                let sk = (d[j].0 * yy - d[j].1 * xx) / det;
                if sj.min(sk) > best.3 {
                    best = (a, sj, sk, sj.min(sk));
                }
            }
            if best.0 < 3 && best.1 <= 1.0 && best.2 <= 1.0 {
                px[x + py * size] = cols[best.0];
            }
        }
    }
    rgba_png(size, size, &px)
}

#[test]
fn crate_texture_flag() {
    let d = tmp("crate_tex");
    let recipe = r#"{"voximesh_recipe":1,"scale":1,"parts":[{"name":"p","rest":true,"recipe":"crate"}]}"#;
    std::fs::write(
        d.join("003-crate.png"),
        crate_png(48, [18.0, 12.0, 10.0], 25.0, 30.0, (22.0, 26.0)),
    )
    .unwrap();
    std::fs::write(d.join("003-crate.recipe.json"), recipe).unwrap();
    let out = d.join("out");
    let (code, e) = run(&[&s(&d.join("003-crate.png")), "-o", &s(&out), "--crate-texture"]);
    assert_eq!(code, 0, "{e}");
    let row = &rows(&out)[0];
    // the crate passes the gate as before, and the textured model is scored too
    assert_eq!(json_field(row, "status"), "ok", "{row}");
    assert!(row.contains(r#""outputs": ["003.obj", "003.mtl", "003.png"]"#), "{row}");
    assert!(row.contains("colour_textured"), "{row}");
    let obj = std::fs::read_to_string(out.join("003.obj")).unwrap();
    let mtl = std::fs::read_to_string(out.join("003.mtl")).unwrap();
    assert_eq!(mtl.matches("newmtl ").count(), mtl.matches("map_Kd 003.png\n").count());
    // every face carries UVs, and a crate face samples the atlas's front (left) half: the
    // planar projection would put side faces in the right half
    let (b, (nv, nvt)) = uv_bounds(&obj);
    assert!(nvt >= nv && nvt >= 12);
    assert!(b[1] <= 0.5 + 1e-9, "{b:?}");
    // the geometry is the flat crate's: same vertices and faces, only UVs added
    let flat = d.join("flat");
    run(&[&s(&d.join("003-crate.png")), "-o", &s(&flat)]);
    let fobj = std::fs::read_to_string(flat.join("003.obj")).unwrap();
    assert!(!fobj.contains("vt ") && !flat.join("003.png").exists());
    assert!(!rows(&flat)[0].contains("colour_textured"));
    let strip = |o: &str| -> Vec<String> {
        o.lines()
            .filter(|l| !l.starts_with("vt ") && !l.starts_with('#'))
            .map(|l| l.split(' ').map(|p| p.split('/').next().unwrap()).collect::<Vec<_>>().join(" "))
            .collect()
    };
    assert_eq!(strip(&obj), strip(&fobj));
    // the gate scores the flat colours: the same numbers with and without the flag
    let frow = &rows(&flat)[0];
    for k in ["silhouette", "colour"] {
        assert_eq!(json_field(row, k), json_field(frow, k), "{k}");
    }
    // two runs give the same bytes
    let again = d.join("again");
    run(&[&s(&d.join("003-crate.png")), "-o", &s(&again), "--crate-texture"]);
    for f in ["003.obj", "003.mtl", "003.png"] {
        assert_eq!(std::fs::read(out.join(f)).unwrap(), std::fs::read(again.join(f)).unwrap(), "{f}");
    }
    // the recipe key does the same as the flag
    let d2 = tmp("crate_tex_key");
    std::fs::write(
        d2.join("004-crate.png"),
        crate_png(48, [18.0, 12.0, 10.0], 25.0, 30.0, (22.0, 26.0)),
    )
    .unwrap();
    std::fs::write(
        d2.join("004-crate.recipe.json"),
        r#"{"voximesh_recipe":1,"scale":1,"crate_texture":true,"parts":[{"name":"p","rest":true,"recipe":"crate"}]}"#,
    )
    .unwrap();
    let out2 = d2.join("out");
    let (code, e) = run(&[&s(&d2.join("004-crate.png")), "-o", &s(&out2)]);
    assert_eq!(code, 0, "{e}");
    assert!(rows(&out2)[0].contains("colour_textured"), "{}", &rows(&out2)[0]);
    let vt = |o: &str| -> Vec<String> {
        o.lines().filter(|l| l.starts_with("vt ")).map(|l| l.to_string()).collect()
    };
    assert_eq!(vt(&obj), vt(&std::fs::read_to_string(out2.join("004.obj")).unwrap()));
    assert_eq!(std::fs::read(out.join("003.png")).unwrap(), std::fs::read(out2.join("004.png")).unwrap());
}

#[test]
fn converted_gate_fail_row() {
    let d = tmp("conv_gatefail");
    let a = [200u8, 120, 40, 255];
    let t = [0u8; 4];
    // two bodies that meet only at a corner
    std::fs::write(d.join("005-corner.png"), rgba_png(2, 2, &[a, t, t, a])).unwrap();
    std::fs::write(
        d.join("005-corner.recipe.json"),
        r#"{"voximesh_recipe":1,"pieces":"separate","parts":[{"name":"p","rest":true,"recipe":"slab","thickness":2}]}"#,
    )
    .unwrap();
    let out = d.join("out");
    let (code, _) = run(&[&s(&d.join("005-corner.png")), "-o", &s(&out)]);
    assert_eq!(code, 2);
    let r = &rows(&out)[0];
    assert_eq!(json_field(r, "status"), "gate-fail", "{r}");
    assert!(!json_field(r, "reason").is_empty(), "{r}");
    assert_eq!(json_field(r, "stage"), "converted", "{r}");
    assert!(out.join("005.obj").exists() && out.join("005.mtl").exists());
}

#[test]
fn converted_over_budget_row() {
    let d = plank_dir("conv_budget");
    let out = d.join("out");
    let (code, _) = run(&[&s(&d.join("002-plank.png")), "-o", &s(&out), "--budget", "4"]);
    assert_eq!(code, 2);
    let r = &rows(&out)[0];
    assert_eq!(json_field(r, "status"), "over-budget", "{r}");
    assert!(json_field(r, "reason").ends_with("triangles > 4"), "{r}");
    assert!(out.join("002.obj").exists());
}

#[test]
fn blender_budget_counts_the_faces_written() {
    let d = plank_dir("conv_blender_budget");
    let out = d.join("out");
    // the plank comes out as 6 quads (10 triangles before the quad merge)
    let (code, _) = run(&[&s(&d.join("002-plank.png")), "-o", &s(&out), "--target", "blender", "--budget", "6"]);
    let r = &rows(&out)[0];
    assert_eq!((json_field(r, "faces").as_str(), json_field(r, "status").as_str()), ("6", "ok"), "{r}");
    assert_eq!(code, 0);
    let (code, _) = run(&[&s(&d.join("002-plank.png")), "-o", &s(&out), "--target", "blender", "--budget", "5"]);
    let r = &rows(&out)[0];
    assert_eq!(code, 2);
    assert_eq!(json_field(r, "status"), "over-budget", "{r}");
    assert_eq!(json_field(r, "reason"), "6 faces > 5", "{r}");
}

#[test]
fn blender_converted_row() {
    let d = plank_dir("conv_blender");
    let out = d.join("out");
    let (code, _) = run(&[&s(&d.join("002-plank.png")), "-o", &s(&out), "--target", "blender"]);
    let r = &rows(&out)[0];
    assert_eq!(code, 0, "{r}");
    assert_eq!(json_field(r, "status"), "ok", "{r}");
    assert_eq!(json_field(r, "stage"), "converted", "{r}");
    for n in ["002-plank.obj", "002-plank.mtl", "002-plank.glb"] {
        assert!(out.join(n).exists(), "{n}");
    }
    let (faces, tris) = (json_field(r, "faces").parse::<usize>().unwrap(), json_field(r, "triangles").parse::<usize>().unwrap());
    assert!(faces < tris, "faces {faces} triangles {tris}: {r}");
}

/// A thin diagonal plank (2 px wide) on a 16x16 sprite with the plank recipe of the uwr set: the first
/// low budget is too coarse for the silhouette gate.
fn bar_dir(name: &str) -> std::path::PathBuf {
    let d = tmp(name);
    let (a, t) = ([200u8, 120, 40, 255], [0u8; 4]);
    let mut px = vec![t; 256];
    for i in 0..12 {
        for k in 0..2 {
            px[(11 - i + k) * 16 + 2 + i] = a;
        }
    }
    std::fs::write(d.join("204-bar.png"), rgba_png(16, 16, &px)).unwrap();
    std::fs::write(
        d.join("204-bar.recipe.json"),
        r#"{"voximesh_recipe":1,"parts":[{"name":"bar","rest":true,"recipe":"box","depth":1.25}]}"#,
    )
    .unwrap();
    d
}

#[test]
fn ladder_climbs() {
    let d = bar_dir("ladder_climbs");
    let out = d.join("out");
    let (code, e) = run(&[&s(&d.join("204-bar.png")), "-o", &s(&out)]);
    let r = &rows(&out)[0];
    assert_eq!(code, 0, "{e} {r}");
    assert_eq!(json_field(r, "status"), "ok", "{r}");
    assert!(json_field(r, "tries").parse::<usize>().unwrap() >= 2, "{r}");
    assert!(json_field(r, "triangles").parse::<usize>().unwrap() <= 4096, "{r}");
    assert!(json_field(r, "silhouette").parse::<f64>().unwrap() >= 0.95, "{r}");
    let txt = std::fs::read_to_string(out.join("report.txt")).unwrap();
    assert!(txt.contains(" tries "), "{txt}");
}

#[test]
fn ladder_stops() {
    let d = tmp("ladder_stops");
    let a = [200u8, 120, 40, 255];
    let t = [0u8; 4];
    // two bodies that meet only at a corner can never pass, whatever the budget
    std::fs::write(d.join("206-ell.png"), rgba_png(2, 2, &[a, t, t, a])).unwrap();
    std::fs::write(
        d.join("206-ell.recipe.json"),
        r#"{"voximesh_recipe":1,"pieces":"separate","parts":[{"name":"b","rest":true,"recipe":"slab","thickness":2}]}"#,
    )
    .unwrap();
    let out = d.join("out");
    let (code, _) = run(&[&s(&d.join("206-ell.png")), "-o", &s(&out)]);
    let r = &rows(&out)[0];
    assert_eq!(code, 2, "{r}");
    assert_eq!(json_field(r, "status"), "gate-fail", "{r}");
    // the surface is small, so L is the floor of 12; the ladder doubles toward 4096 but stops at
    // the first budget that holds the mesh the decimator's free phase leaves (no bigger budget
    // changes it)
    let tris: usize = json_field(r, "triangles").parse().unwrap();
    let (mut n, mut b) = (1, 12usize);
    while b < tris {
        b = (b * 2).min(4096);
        n += 1;
    }
    assert!(b < 4096, "{r}");
    assert_eq!(json_field(r, "tries"), n.to_string(), "{r}");
    assert!(out.join("206.obj").exists());
}

#[test]
fn numeric_budget_single_try() {
    let d = bar_dir("ladder_numeric");
    let out = d.join("out");
    run(&[&s(&d.join("204-bar.png")), "-o", &s(&out), "--budget", "200"]);
    let r = &rows(&out)[0];
    assert_eq!(json_field(r, "tries"), "1", "{r}");
    let txt = std::fs::read_to_string(out.join("report.txt")).unwrap();
    assert!(!txt.contains(" tries "), "{txt}");
}

#[test]
fn ladder_deterministic() {
    let d = bar_dir("ladder_det");
    let (a, b) = (d.join("a"), d.join("b"));
    run(&[&s(&d.join("204-bar.png")), "-o", &s(&a)]);
    run(&[&s(&d.join("204-bar.png")), "-o", &s(&b)]);
    for n in ["204.obj", "204.mtl", "report.json", "report.txt"] {
        assert_eq!(std::fs::read(a.join(n)).unwrap(), std::fs::read(b.join(n)).unwrap(), "{n}");
    }
}

// ---- sprite gate against uwr's in-game pictures ----

const RED: [u8; 4] = [200, 30, 30, 255];

/// A 32x32 reference picture from a pixel function.
fn pic32(f: impl Fn(usize, usize) -> [u8; 4]) -> Vec<u8> {
    let mut px = vec![[0u8; 4]; 1024];
    for y in 0..32 {
        for x in 0..32 {
            px[x + y * 32] = f(x, y);
        }
    }
    rgba_png(32, 32, &px)
}

/// 016x016 solid red square sprite `007-sq` with a slab recipe next to it.
fn square_dir(name: &str) -> std::path::PathBuf {
    let d = tmp(name);
    std::fs::write(d.join("007-sq.png"), rgba_png(16, 16, &vec![RED; 256])).unwrap();
    std::fs::write(
        d.join("007-sq.recipe.json"),
        r#"{"voximesh_recipe":1,"parts":[{"name":"p","rest":true,"recipe":"slab","thickness":2}]}"#,
    )
    .unwrap();
    d
}

fn run_row(d: &Path, extra: &[&str], env: Option<&Path>) -> (i32, String, String) {
    let out = d.join("out");
    let src = s(&d.join("007-sq.png"));
    let o = s(&out);
    let mut args = vec![src.as_str(), "-o", o.as_str()];
    args.extend_from_slice(extra);
    let mut c = Command::new(env!("CARGO_BIN_EXE_voximesh"));
    c.args(&args).env_remove("VOXIMESH_GATE_PICS").creation_flags(0x08000000);
    if let Some(e) = env {
        c.env("VOXIMESH_GATE_PICS", e);
    }
    let r = c.output().unwrap();
    let txt = std::fs::read_to_string(out.join("report.txt")).unwrap();
    (r.status.code().unwrap(), rows(&out).remove(0), txt)
}

#[test]
fn gate_pics_same_look_stays_ok() {
    let d = square_dir("gp_ok");
    let pics = d.join("pics");
    std::fs::create_dir_all(&pics).unwrap();
    std::fs::write(pics.join("007.png"), pic32(|_, _| RED)).unwrap();
    let (code, r, txt) = run_row(&d, &["--gate-pics", &s(&pics)], None);
    assert_eq!(code, 0, "{r}");
    assert_eq!(json_field(&r, "status"), "ok", "{r}");
    assert_eq!(json_field(&r, "gate_ref"), "in-game", "{r}");
    assert!(json_field(&r, "silhouette_original").parse::<f64>().unwrap() >= 0.95, "{r}");
    assert!(txt.contains(" ref in-game"), "{txt}");
}

#[test]
fn gate_pics_silhouette_turns_ok_into_gate_fail() {
    let d = square_dir("gp_sil");
    let pics = d.join("pics");
    std::fs::create_dir_all(&pics).unwrap();
    // the in-game picture is a small square in the corner: the 2x original no longer matches
    std::fs::write(pics.join("007.png"), pic32(|x, y| if x < 10 && y < 10 { RED } else { [0; 4] })).unwrap();
    let (_, plain, _) = run_row(&d, &[], None);
    assert_eq!(json_field(&plain, "status"), "ok", "{plain}");
    assert_eq!(json_field(&plain, "gate_ref"), "original", "{plain}");
    assert!(!plain.contains("silhouette_original"), "{plain}");
    let (code, r, txt) = run_row(&d, &["--gate-pics", &s(&pics)], None);
    assert_eq!(code, 2, "{r}");
    assert_eq!(json_field(&r, "status"), "gate-fail", "{r}");
    assert!(json_field(&r, "reason").contains("silhouette"), "{r}");
    assert_eq!(json_field(&r, "gate_ref"), "in-game", "{r}");
    assert!(json_field(&r, "silhouette").parse::<f64>().unwrap() < 0.95, "{r}");
    assert!(json_field(&r, "silhouette_original").parse::<f64>().unwrap() >= 0.95, "{r}");
    assert!(txt.contains(" ref in-game"), "{txt}");
}

#[test]
fn gate_pics_colour_gate() {
    let d = square_dir("gp_col");
    let pics = d.join("pics");
    std::fs::create_dir_all(&pics).unwrap();
    std::fs::write(pics.join("007.png"), pic32(|_, _| [30, 30, 200, 255])).unwrap();
    let (_, r, _) = run_row(&d, &["--gate-pics", &s(&pics)], None);
    assert_eq!(json_field(&r, "status"), "gate-fail", "{r}");
    assert!(json_field(&r, "reason").contains("colour"), "{r}");
    assert!(json_field(&r, "colour_original").parse::<f64>().unwrap() < 5.0, "{r}");
}

#[test]
fn gate_pics_black_pixels_are_ignored() {
    let d = square_dir("gp_black");
    let pics = d.join("pics");
    std::fs::create_dir_all(&pics).unwrap();
    // an opaque black frame around the red body counts neither way
    std::fs::write(pics.join("007.png"), pic32(|x, y| if x < 2 || y < 2 || x > 29 || y > 29 { [0, 0, 0, 255] } else { RED })).unwrap();
    let (_, r, _) = run_row(&d, &["--gate-pics", &s(&pics)], None);
    assert_eq!(json_field(&r, "status"), "ok", "{r}");
    assert_eq!(json_field(&r, "gate_ref"), "in-game", "{r}");
}

#[test]
fn gate_pics_missing_or_wrong_size_falls_back() {
    let d = square_dir("gp_fallback");
    let pics = d.join("pics");
    std::fs::create_dir_all(&pics).unwrap();
    let (_, r, _) = run_row(&d, &["--gate-pics", &s(&pics)], None);
    assert_eq!(json_field(&r, "gate_ref"), "original", "{r}");
    assert_eq!(json_field(&r, "status"), "ok", "{r}");
    std::fs::write(pics.join("007.png"), rgba_png(16, 16, &vec![[0u8; 4]; 256])).unwrap();
    let (_, r, txt) = run_row(&d, &["--gate-pics", &s(&pics)], None);
    assert_eq!(json_field(&r, "gate_ref"), "original", "{r}");
    assert_eq!(json_field(&r, "status"), "ok", "{r}");
    assert!(!txt.contains("ref in-game"), "{txt}");
}

#[test]
fn gate_pics_flag_beats_env() {
    let d = square_dir("gp_env");
    let (good, bad) = (d.join("good"), d.join("bad"));
    std::fs::create_dir_all(&good).unwrap();
    std::fs::create_dir_all(&bad).unwrap();
    std::fs::write(good.join("007.png"), pic32(|_, _| RED)).unwrap();
    std::fs::write(bad.join("007.png"), pic32(|x, y| if x < 10 && y < 10 { RED } else { [0; 4] })).unwrap();
    let (_, r, _) = run_row(&d, &[], Some(&bad));
    assert_eq!(json_field(&r, "status"), "gate-fail", "env alone: {r}");
    let (_, r, _) = run_row(&d, &["--gate-pics", &s(&good)], Some(&bad));
    assert_eq!(json_field(&r, "status"), "ok", "flag wins: {r}");
    assert_eq!(json_field(&r, "gate_ref"), "in-game", "{r}");
}

#[test]
fn gate_pics_deterministic() {
    let d = square_dir("gp_det");
    let pics = d.join("pics");
    std::fs::create_dir_all(&pics).unwrap();
    std::fs::write(pics.join("007.png"), pic32(|x, y| if x < 20 && y < 20 { RED } else { [0; 4] })).unwrap();
    let (_, a, _) = run_row(&d, &["--gate-pics", &s(&pics)], None);
    let first = std::fs::read(d.join("out").join("007.obj")).unwrap();
    let (_, b, _) = run_row(&d, &["--gate-pics", &s(&pics)], None);
    assert_eq!(a, b);
    assert_eq!(first, std::fs::read(d.join("out").join("007.obj")).unwrap());
}

/// The 2x bar of `bar_dir`: only its eroded core is drawn, the rest of the bar and a fringe of `r` px
/// around it are opaque black (black counts neither way), so a coarse mesh is judged on the core.
fn fringe_pic(r: i32) -> Vec<u8> {
    let bar = |x: i32, y: i32| -> bool {
        x >= 0 && y >= 0 && x < 32 && y < 32 && (0..12).any(|i| (0..2).any(|k| (x / 2, y / 2) == (2 + i, 11 - i + k)))
    };
    pic32(|x, y| {
        let (xi, yi) = (x as i32, y as i32);
        if bar(xi, yi) && (-1..=1).all(|dx| bar(xi + dx, yi)) {
            [200, 120, 40, 255]
        } else if (-r..=r).any(|dy| (-r..=r).any(|dx| bar(xi + dx, yi + dy))) {
            [0, 0, 0, 255]
        } else {
            [0; 4]
        }
    })
}

#[test]
fn gate_pics_turns_gate_fail_into_ok() {
    // the thin bar on a coarse fixed budget misses the silhouette against the original sprite
    let d = bar_dir("gp_rev");
    let src = s(&d.join("204-bar.png"));
    let (a, b) = (d.join("a"), d.join("b"));
    run(&[&src, "-o", &s(&a), "--budget", "20"]);
    let plain = rows(&a).remove(0);
    assert_eq!(json_field(&plain, "status"), "gate-fail", "{plain}");
    let pics = d.join("pics");
    std::fs::create_dir_all(&pics).unwrap();
    std::fs::write(pics.join("204.png"), fringe_pic(6)).unwrap();
    let (code, e) = run(&[&src, "-o", &s(&b), "--budget", "20", "--gate-pics", &s(&pics)]);
    let r = rows(&b).remove(0);
    assert_eq!(code, 0, "{e} {r}");
    assert_eq!(json_field(&r, "status"), "ok", "{r}");
    assert_eq!(json_field(&r, "gate_ref"), "in-game", "{r}");
    assert!(json_field(&r, "silhouette_original").parse::<f64>().unwrap() < 0.95, "{r}");
}

#[test]
fn gate_pics_ladder_uses_the_picture() {
    // the same picture on the default ladder needs fewer tries than the original sprite does
    let d = bar_dir("gp_ladder");
    let src = s(&d.join("204-bar.png"));
    let pics = d.join("pics");
    std::fs::create_dir_all(&pics).unwrap();
    std::fs::write(pics.join("204.png"), fringe_pic(6)).unwrap();
    let (a, b) = (d.join("a"), d.join("b"));
    run(&[&src, "-o", &s(&a)]);
    run(&[&src, "-o", &s(&b), "--gate-pics", &s(&pics)]);
    let (ra, rb) = (rows(&a).remove(0), rows(&b).remove(0));
    let (ta, tb) = (json_field(&ra, "tries").parse::<usize>().unwrap(), json_field(&rb, "tries").parse::<usize>().unwrap());
    assert!(tb < ta, "in-game {tb} tries, original {ta}: {rb} / {ra}");
}

#[test]
fn gate_pics_missing_folder_is_usage_error() {
    let d = square_dir("gp_nodir");
    let nope = d.join("no-such-folder");
    let (code, e) = run(&[&s(&d.join("007-sq.png")), "-o", &s(&d.join("out")), "--gate-pics", &s(&nope)]);
    assert_eq!(code, 1, "{e}");
    assert!(e.contains("no-such-folder"), "{e}");
    let (code, e, _) = run_row_code(&d, &nope);
    assert_eq!(code, 1, "{e}");
    assert!(e.contains("no-such-folder"), "{e}");
}

fn run_row_code(d: &Path, env: &Path) -> (i32, String, ()) {
    let o = Command::new(env!("CARGO_BIN_EXE_voximesh"))
        .args([&s(&d.join("007-sq.png")), "-o", &s(&d.join("out"))])
        .env("VOXIMESH_GATE_PICS", env)
        .creation_flags(0x08000000)
        .output()
        .unwrap();
    (o.status.code().unwrap(), String::from_utf8_lossy(&o.stderr).into_owned(), ())
}

#[test]
fn gate_pics_empty_value_is_usage_error() {
    let d = square_dir("gp_empty");
    let (code, e) = run(&[&s(&d.join("007-sq.png")), "-o", &s(&d.join("out")), "--gate-pics", ""]);
    assert_eq!(code, 1, "{e}");
    assert!(e.contains("--gate-pics"), "{e}");
}

#[test]
fn gate_pics_bad_picture_warns_and_falls_back() {
    let d = square_dir("gp_warn");
    let pics = d.join("pics");
    std::fs::create_dir_all(&pics).unwrap();
    std::fs::write(pics.join("007.png"), b"not a png").unwrap();
    let (_, r, txt) = run_row(&d, &["--gate-pics", &s(&pics)], None);
    assert_eq!(json_field(&r, "gate_ref"), "original", "{r}");
    assert_eq!(json_field(&r, "status"), "ok", "{r}");
    assert!(r.contains("\"warnings\": [\"gate-pics: 007.png unreadable\"]"), "{r}");
    assert!(txt.contains("warning: gate-pics: 007.png unreadable"), "{txt}");
    std::fs::write(pics.join("007.png"), rgba_png(16, 16, &vec![RED; 256])).unwrap();
    let (_, r, _) = run_row(&d, &["--gate-pics", &s(&pics)], None);
    assert!(r.contains("\"warnings\": [\"gate-pics: 007.png not 32x32\"]"), "{r}");
    assert_eq!(json_field(&r, "gate_ref"), "original", "{r}");
}

fn run_stdout(arg: &str) -> (i32, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_voximesh"))
        .arg(arg)
        .creation_flags(0x08000000)
        .output()
        .unwrap();
    (
        o.status.code().unwrap(),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

#[test]
fn help_prints_usage_to_stdout_and_exits_0() {
    for flag in ["--help", "-h"] {
        let (code, out, err) = run_stdout(flag);
        assert_eq!(code, 0, "{flag}: {err}");
        assert!(out.starts_with("usage: voximesh"), "{flag}: {out}");
        assert!(err.is_empty(), "{flag}: {err}");
    }
}

#[test]
fn version_prints_name_and_version_and_exits_0() {
    for flag in ["--version", "-V"] {
        let (code, out, err) = run_stdout(flag);
        assert_eq!(code, 0, "{flag}: {err}");
        assert_eq!(out.trim_end(), concat!("voximesh ", env!("CARGO_PKG_VERSION")), "{flag}");
        assert!(err.is_empty(), "{flag}: {err}");
    }
}

const SEPARATE_SLAB: &str =
    r#"{"voximesh_recipe":1,"pieces":"separate","parts":[{"name":"p","rest":true,"recipe":"slab","thickness":2}]}"#;

#[test]
fn stray_piece_gate_fails_then_drop() {
    let d = tmp("stray");
    let (a, t) = ([200u8, 120, 40, 255], [0u8; 4]);
    // a 1-px spark one empty row above a 5x3 block: two bodies, the spark is region 1
    let mut px = vec![t; 25];
    px[2] = a;
    for p in px.iter_mut().skip(10) {
        *p = a;
    }
    std::fs::write(d.join("006-spark.png"), rgba_png(5, 5, &px)).unwrap();
    std::fs::write(d.join("006-spark.recipe.json"), SEPARATE_SLAB).unwrap();
    let out = d.join("out");
    let (code, _) = run(&[&s(&d.join("006-spark.png")), "-o", &s(&out), "--budget", "4096"]);
    assert_eq!(code, 2);
    let r = &rows(&out)[0];
    assert_eq!(json_field(r, "status"), "gate-fail", "{r}");
    assert_eq!(json_field(r, "bodies"), "2", "{r}");
    assert!(r.contains(r#""reason": "body 1 is a stray 1-px piece: drop its region with \"drop\": [1]""#), "{r}");
    // the same sprite with the spark dropped: one body, ok
    std::fs::write(d.join("006-spark.recipe.json"), SEPARATE_SLAB.replace(r#""pieces""#, r#""drop":[1],"pieces""#)).unwrap();
    let out = d.join("out2");
    let (code, _) = run(&[&s(&d.join("006-spark.png")), "-o", &s(&out), "--budget", "4096"]);
    let r = &rows(&out)[0];
    assert_eq!(code, 0, "{r}");
    assert_eq!(json_field(r, "status"), "ok", "{r}");
    assert_eq!(json_field(r, "bodies"), "1", "{r}");
    assert_eq!(json_field(r, "silhouette"), "1.000", "{r}");
}

#[test]
fn too_many_regions_is_an_error() {
    let d = tmp("many_regions");
    // a 256x257 checkerboard of two colours: every pixel is its own region, 65792 > 65535
    let (w, h) = (256, 257);
    let px: Vec<[u8; 4]> =
        (0..w * h).map(|i| if (i % w + i / w) % 2 == 0 { [200, 120, 40, 255] } else { [40, 120, 200, 255] }).collect();
    let f = d.join("007-checks.png");
    std::fs::write(&f, rgba_png(w, h, &px)).unwrap();
    std::fs::write(d.join("007-checks.recipe.json"), RECIPE).unwrap();
    let t0 = std::time::Instant::now();
    let (code, e) = run(&["--regions", &s(&f)]);
    assert_eq!(code, 1, "{e}");
    assert!(e.contains("sprite: too many regions (65792 > 65535)"), "{e}");
    let out = d.join("out");
    let (code, _) = run(&[&s(&f), "-o", &s(&out)]);
    assert_eq!(code, 2);
    let r = &rows(&out)[0];
    assert_eq!(json_field(r, "status"), "error", "{r}");
    assert_eq!(json_field(r, "reason"), "sprite: too many regions (65792 > 65535)", "{r}");
    assert!(t0.elapsed().as_secs() < 20, "{:?}", t0.elapsed());
}

#[test]
fn recipe_with_bom_converts() {
    let d = plank_dir("recipe_bom");
    let mut b = vec![0xef, 0xbb, 0xbf];
    b.extend_from_slice(RECIPE.as_bytes());
    std::fs::write(d.join("002-plank.recipe.json"), b).unwrap();
    let out = d.join("out");
    let (code, _) = run(&[&s(&d.join("002-plank.png")), "-o", &s(&out)]);
    let r = &rows(&out)[0];
    assert_eq!(code, 0, "{r}");
    assert_eq!(json_field(r, "stage"), "converted", "{r}");
}

#[test]
fn ladder_stops_when_only_pieces_fail() {
    // the stray spark fails the resting gate at every budget while the sprite gate passes: one try, not the ladder
    let d = tmp("ladder_stray");
    let (a, t) = ([200u8, 120, 40, 255], [0u8; 4]);
    let mut px = vec![t; 25];
    px[2] = a;
    for p in px.iter_mut().skip(10) {
        *p = a;
    }
    std::fs::write(d.join("006-spark.png"), rgba_png(5, 5, &px)).unwrap();
    std::fs::write(d.join("006-spark.recipe.json"), SEPARATE_SLAB).unwrap();
    let out = d.join("out");
    let (code, _) = run(&[&s(&d.join("006-spark.png")), "-o", &s(&out)]);
    assert_eq!(code, 2);
    let r = &rows(&out)[0];
    assert_eq!(json_field(r, "status"), "gate-fail", "{r}");
    assert_eq!(json_field(r, "tries"), "1", "{r}");
    assert!(json_field(r, "reason").starts_with("body 1 is a stray 1-px piece"), "{r}");
    assert!(!r.contains("silhouette 0"), "{r}");
}

/// `w` x `w` sprite: a yellow `n` x `n` block in the top left corner (region 1) and red rows from `w / 2` down,
/// with a recipe that drops region 1; plus the 32 px in-game picture of the whole sprite, yellow included.
fn drop_dir(name: &str, w: usize, n: usize) -> (std::path::PathBuf, std::path::PathBuf) {
    let d = tmp(name);
    let (yel, t) = ([230u8, 210, 40, 255], [0u8; 4]);
    let at = |x: usize, y: usize| if x < n && y < n { yel } else if y >= w / 2 { RED } else { t };
    let px: Vec<[u8; 4]> = (0..w * w).map(|i| at(i % w, i / w)).collect();
    std::fs::write(d.join("009-drop.png"), rgba_png(w, w, &px)).unwrap();
    std::fs::write(d.join("009-drop.recipe.json"), RECIPE.replace(r#""parts""#, r#""drop":[1],"parts""#)).unwrap();
    let pics = d.join("pics");
    std::fs::create_dir_all(&pics).unwrap();
    std::fs::write(pics.join("009.png"), pic32(|x, y| at(x * w / 32, y * w / 32))).unwrap();
    (d, pics)
}

#[test]
fn dropped_region_is_ignored_in_the_ingame_picture() {
    let (d, pics) = drop_dir("drop_ingame", 16, 5);
    let out = d.join("out");
    let (code, _) = run(&[&s(&d.join("009-drop.png")), "-o", &s(&out), "--budget", "4096", "--gate-pics", &s(&pics)]);
    let r = &rows(&out)[0];
    assert_eq!(code, 0, "{r}");
    assert_eq!(json_field(r, "status"), "ok", "{r}");
    assert_eq!(json_field(r, "gate_ref"), "in-game", "{r}");
    assert_eq!(json_field(r, "silhouette"), "1.000", "{r}");
    assert_eq!(json_field(r, "silhouette_original"), "1.000", "{r}");
    assert!(r.contains("\"warnings\": []"), "{r}");
}

#[test]
fn drop_on_a_sprite_that_does_not_scale_warns() {
    // 12 px does not scale to 32 by a whole factor: the in-game score keeps the yellow block and fails
    let (d, pics) = drop_dir("drop_ingame_12", 12, 4);
    let out = d.join("out");
    let (code, _) = run(&[&s(&d.join("009-drop.png")), "-o", &s(&out), "--budget", "4096", "--gate-pics", &s(&pics)]);
    assert_eq!(code, 2);
    let r = &rows(&out)[0];
    assert!(
        r.contains("gate-pics: drop not applied to the in-game score (12x12 sprite does not scale to 32x32)"),
        "{r}"
    );
    assert_eq!(json_field(r, "status"), "gate-fail", "{r}");
    assert_eq!(json_field(r, "silhouette_original"), "1.000", "{r}");
    assert!(json_field(r, "silhouette").parse::<f64>().unwrap() < 0.95, "{r}");
}

#[test]
fn recipes_missing_folder_is_usage_error() {
    let d = square_dir("rc_nodir");
    let nope = d.join("no-such-recipes");
    let (code, e) = run(&[&s(&d.join("007-sq.png")), "-o", &s(&d.join("out")), "--recipes", &s(&nope)]);
    assert_eq!(code, 1, "{e}");
    assert!(e.contains("no-such-recipes"), "{e}");
}

// ---- command line ----

fn usage_error(args: &[&str], want: &str) {
    let (code, err) = run(args);
    assert_eq!(code, 1, "{args:?}: {err}");
    assert!(err.starts_with(&format!("voximesh: {want}")), "{args:?}: {err}");
    assert!(err.contains("\nusage: voximesh"), "{args:?}: {err}");
}

#[test]
fn an_option_is_never_taken_as_a_value() {
    let d = plank_dir("opt_as_value");
    let f = s(&d.join("002-plank.png"));
    usage_error(&[&f, "-o", "--texture"], "-o needs a value, but --texture follows");
    usage_error(&[&f, "-o", &s(&d.join("out")), "--recipe", "--voxels"], "--recipe needs a value, but --voxels follows");
    usage_error(&[&f, "-o", ""], "-o needs a folder name");
    assert!(!Path::new("--texture").exists());
}

#[test]
fn an_option_given_twice_is_refused() {
    let d = plank_dir("opt_twice");
    let f = s(&d.join("002-plank.png"));
    let (a, b) = (s(&d.join("a")), s(&d.join("b")));
    usage_error(&[&f, "-o", &a, "-o", &b], "-o is given twice");
    usage_error(&[&f, "-o", &a, "--target", "uwr", "--target", "blender"], "--target is given twice");
    assert!(!d.join("a").exists() && !d.join("b").exists());
}

#[test]
fn unknown_option_gets_a_guess() {
    let d = plank_dir("opt_guess");
    let f = s(&d.join("002-plank.png"));
    usage_error(&[&f, "-o", &s(&d.join("out")), "--textures"], "unknown option --textures (did you mean --texture?)");
    usage_error(&[&f, "-o", &s(&d.join("out")), "--frobnicate"], "unknown option --frobnicate\n");
    usage_error(&[&f, "-o", &s(&d.join("out")), "--target", "unity"], "unknown target unity (uwr or blender)");
    usage_error(&[&f, "-o", &s(&d.join("out")), "--budget", "0"], "bad budget 0 (low, high or a number from 1)");
}

#[test]
fn regions_refuses_options_it_would_ignore() {
    let d = plank_dir("regions_extra");
    let f = s(&d.join("002-plank.png"));
    usage_error(&["--regions", &f, "--texture"], "--regions takes only its input, --outline, --outline-dark and --merge");
    usage_error(&["--regions", &f, "--budget", "low"], "--regions takes only");
}

#[test]
fn single_input_problems_are_usage_errors() {
    let d = plank_dir("single_input");
    let out = d.join("out");
    usage_error(&[&s(&d), "-o", &s(&out)], &format!("{} is a folder: use --batch", s(&d)));
    usage_error(
        &[&s(&d.join("002-plank.png")), "-o", &s(&out), "--recipe", &s(&d.join("nosuch.json"))],
        &format!("recipe file {} does not exist", s(&d.join("nosuch.json"))),
    );
    assert!(!out.exists());
}

#[test]
fn rows_that_are_not_ok_are_named_on_stderr() {
    let d = tmp("stderr_rows");
    let inp = d.join("in");
    std::fs::create_dir_all(&inp).unwrap();
    std::fs::write(inp.join("003-dagger.vox"), plate()).unwrap();
    std::fs::write(inp.join("005-junk.vox"), [7u8; 10]).unwrap();
    let (code, err) = run(&["--batch", &s(&inp), "-o", &s(&d.join("out"))]);
    assert_eq!(code, 2);
    let lines: Vec<&str> = err.lines().collect();
    assert_eq!(lines.len(), 1, "{err}");
    assert!(lines[0].starts_with("voximesh: 005-junk.vox: error: "), "{err}");
    // a clean run prints nothing there
    std::fs::remove_file(inp.join("005-junk.vox")).unwrap();
    let (code, err) = run(&["--batch", &s(&inp), "-o", &s(&d.join("out"))]);
    assert_eq!((code, err.as_str()), (0, ""));
}

#[test]
fn help_names_every_option_and_the_exit_codes() {
    let (code, out, _) = run_stdout("--help");
    assert_eq!(code, 0);
    for o in [
        "-o", "--batch", "--recipe", "--recipes", "--target", "--budget", "--jobs", "--gate-pics", "--voxels", "--texture", "--regions",
        "--outline", "--outline-dark", "--merge", "--help", "--version", "VOXIMESH_GATE_PICS",
    ] {
        assert!(out.lines().skip(3).any(|l| l.contains(o)), "help does not explain {o}:\n{out}");
    }
    assert!(out.contains("exit code: 0 ") && out.contains("; 1 ") && out.contains("; 2 "), "{out}");
    // every line fits a console
    assert!(out.lines().skip(3).all(|l| l.len() <= 110), "{out}");
}

// ---- batch robustness ----

#[test]
fn list_file_from_windows_tools() {
    let d = plank_dir("list_bom");
    let out = d.join("out");
    // UTF-8 with a byte order mark, a quoted path (Explorer's "Copy as path") and CRLF
    let list = d.join("list.txt");
    std::fs::write(&list, format!("\u{feff}\"{}\"\r\n", s(&d.join("002-plank.png")))).unwrap();
    let (code, e) = run(&["--batch", &s(&list), "-o", &s(&out)]);
    assert_eq!(code, 0, "{e}");
    assert_eq!(json_field(&rows(&out)[0], "status"), "ok");
    // UTF-16 (PowerShell 5's `>`): said plainly, as a usage error
    let mut b = vec![0xff, 0xfe];
    for u in "002-plank.png\r\n".encode_utf16() {
        b.extend(u.to_le_bytes());
    }
    std::fs::write(&list, b).unwrap();
    let (code, e) = run(&["--batch", &s(&list), "-o", &s(&out)]);
    assert_eq!(code, 1);
    assert!(e.contains("list.txt is UTF-16: save the list as UTF-8"), "{e}");
    // a picture given as the list
    let (code, e) = run(&["--batch", &s(&d.join("002-plank.png")), "-o", &s(&out)]);
    assert_eq!(code, 1);
    assert!(e.contains("002-plank.png is not a text list (one path per line): for one input leave out --batch"), "{e}");
}

#[test]
fn failed_write_leaves_no_partial_files() {
    let d = tmp("partial");
    std::fs::write(d.join("002-plank.png"), plank_png()).unwrap();
    std::fs::write(
        d.join("002-plank.recipe.json"),
        r#"{"voximesh_recipe":1,"texture":true,"parts":[{"name":"p","rest":true,"recipe":"slab","thickness":2}]}"#,
    )
    .unwrap();
    let out = d.join("out");
    // the texture cannot be written: a folder has its name
    std::fs::create_dir_all(out.join("002.png")).unwrap();
    let (code, _) = run(&[&s(&d.join("002-plank.png")), "-o", &s(&out)]);
    assert_eq!(code, 2);
    let r = &rows(&out)[0];
    assert_eq!(json_field(r, "status"), "error", "{r}");
    assert!(r.contains("write failed") && r.contains("\"outputs\": []"), "{r}");
    assert!(!out.join("002.obj").exists() && !out.join("002.mtl").exists(), "an error row left its OBJ behind");
    assert!(out.join("002.png").is_dir());
}

#[test]
fn recipe_under_another_name_is_a_warning() {
    let d = tmp("near_recipe");
    let (inp, rec) = (d.join("in"), d.join("recipes"));
    std::fs::create_dir_all(&inp).unwrap();
    std::fs::create_dir_all(&rec).unwrap();
    std::fs::write(inp.join("002-plank.png"), plank_png()).unwrap();
    std::fs::write(inp.join("003-plate.png"), plate_png()).unwrap();
    std::fs::write(rec.join("002-planks.recipe.json"), RECIPE).unwrap();
    let out = d.join("out");
    let (code, _) = run(&["--batch", &s(&inp), "--recipes", &s(&rec), "-o", &s(&out)]);
    assert_eq!(code, 0);
    let r = rows(&out);
    assert_eq!(json_field(&r[0], "stage"), "slab (unconverted)", "{}", r[0]);
    assert!(
        r[0].contains("\"warnings\": [\"no recipe used: 002-planks.recipe.json has item number 002 but is not named 002-plank.recipe.json\"]"),
        "{}",
        r[0]
    );
    assert!(r[1].contains("\"warnings\": []"), "{}", r[1]);
    let txt = std::fs::read_to_string(out.join("report.txt")).unwrap();
    assert!(txt.contains("  warning: no recipe used: 002-planks.recipe.json"), "{txt}");
}
