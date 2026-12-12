mod common;

use common::{data, nested_main, tmp, two_model_vox, vox_bytes};
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;

fn run(args: &[&str]) -> (i32, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_voximesh"))
        .args(args)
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
