mod check;
mod convert;
mod dc;
mod decimate;
mod flat;
mod grid;
mod inflate;
mod job;
mod json;
mod mesh;
mod out_glb;
mod out_obj;
mod outline2d;
mod png;
mod quads;
mod recipe;
mod sprite;
mod spritegate;
mod stage0;
mod texture;
mod vox;

#[cfg(test)]
#[path = "../tests/common/mod.rs"]
mod testutil;

use job::Budget;
use out_obj::Target;
use std::path::{Path, PathBuf};

const USAGE: &str = "usage: voximesh <sprite.png|in.vox> -o <outdir> [--recipe <file.json>] [--recipes <dir>] [--target uwr|blender] [--budget low|high|N] [--gate-pics <dir>] [--voxels] [--texture] [--texture-square N]\n       voximesh --batch <folder|list.txt> -o <outdir> [--recipes <dir>] [--target ...] [--budget ...] [--jobs N] [--gate-pics <dir>] [--voxels] [--texture] [--texture-square N]\n       voximesh --regions <sprite.png|in.vox> [--outline drop|keep] [--outline-dark N] [--merge N]";

fn bad(msg: &str) -> ! {
    eprintln!("voximesh: {msg}\n{USAGE}");
    std::process::exit(1);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}");
        return;
    }
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("voximesh {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let mut input: Option<String> = None;
    let mut batch: Option<String> = None;
    let mut out: Option<String> = None;
    let mut target = Target::Uwr;
    let mut budget: Option<Budget> = None;
    let mut jobs: Option<usize> = None;
    let mut cfg = job::Cfg::default();
    let mut regions: Option<String> = None;
    let mut outline: Option<sprite::Outline> = None;
    let mut outline_dark: Option<u8> = None;
    let mut merge: Option<u32> = None;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let mut val = |name: &str| -> String {
            i += 1;
            args.get(i).cloned().unwrap_or_else(|| bad(&format!("{name} needs a value")))
        };
        match a {
            "-o" => out = Some(val("-o")),
            "--batch" => batch = Some(val("--batch")),
            "--recipe" => cfg.recipe = Some(PathBuf::from(val("--recipe"))),
            "--recipes" => {
                let v = PathBuf::from(val("--recipes"));
                if !v.is_dir() {
                    bad(&format!("recipes folder {} does not exist", v.display()));
                }
                cfg.recipes_dir = Some(v);
            }
            "--gate-pics" => {
                let v = val("--gate-pics");
                if v.is_empty() {
                    bad("--gate-pics needs a folder");
                }
                cfg.gate_pics = Some(PathBuf::from(v));
            }
            "--voxels" => cfg.voxels = true,
            "--texture" => cfg.texture = true,
            "--texture-square" => {
                cfg.texture_square = Some(match val("--texture-square").parse::<usize>() {
                    Ok(n) if n.is_power_of_two() && (16..=4096).contains(&n) => n,
                    _ => bad("--texture-square needs a power of two from 16 to 4096"),
                })
            }
            "--regions" => regions = Some(val("--regions")),
            "--outline" => {
                outline = Some(match val("--outline").as_str() {
                    "drop" => sprite::Outline::Drop,
                    "keep" => sprite::Outline::Keep,
                    o => bad(&format!("unknown outline {o}")),
                })
            }
            "--outline-dark" => {
                outline_dark = Some(match val("--outline-dark").parse::<u8>() {
                    Ok(n) => n,
                    _ => bad("--outline-dark needs a number 0 to 255"),
                })
            }
            "--merge" => {
                merge = Some(match val("--merge").parse::<u32>() {
                    Ok(n) if n <= 765 => n,
                    _ => bad("--merge needs a number 0 to 765"),
                })
            }
            "--target" => {
                target = match val("--target").as_str() {
                    "uwr" => Target::Uwr,
                    "blender" => Target::Blender,
                    t => bad(&format!("unknown target {t}")),
                }
            }
            "--budget" => {
                budget = Some(match val("--budget").as_str() {
                    "low" => Budget::Low,
                    "high" => Budget::High,
                    n => match n.parse::<usize>() {
                        Ok(n) if n > 0 => Budget::Faces(n),
                        _ => bad(&format!("bad budget {n}")),
                    },
                })
            }
            "--jobs" => {
                jobs = Some(match val("--jobs").parse::<usize>() {
                    Ok(n) if n > 0 => n,
                    _ => bad("--jobs needs a positive number"),
                })
            }
            s if s.starts_with('-') => bad(&format!("unknown option {s}")),
            s => {
                if input.is_some() {
                    bad("more than one input");
                }
                input = Some(s.to_string());
            }
        }
        i += 1;
    }
    if let Some(p) = regions {
        if input.is_some() || batch.is_some() || out.is_some() {
            bad("--regions takes only its input, --outline, --outline-dark and --merge");
        }
        let o = outline.unwrap_or(sprite::Outline::Drop);
        match sprite::Sprite::read(Path::new(&p)) {
            Ok(s) => match sprite::region_map_with(&s, o, outline_dark.unwrap_or(0), merge.unwrap_or(0)) {
                Ok(m) => {
                    // a closed pipe (`| head`) is not an error: stop quietly
                    use std::io::Write;
                    let mut out = std::io::stdout().lock();
                    let _ = out.write_all(m.to_text_compact().as_bytes()).and_then(|_| out.flush());
                    return;
                }
                Err(e) => {
                    eprintln!("voximesh: {e}");
                    std::process::exit(1);
                }
            },
            Err(e) => {
                eprintln!("voximesh: {e}");
                std::process::exit(1);
            }
        }
    }
    if outline.is_some() || outline_dark.is_some() || merge.is_some() {
        bad("--outline, --outline-dark and --merge go with --regions");
    }
    let mut gate_src = "gate-pics";
    if cfg.gate_pics.is_none() {
        cfg.gate_pics = std::env::var_os("VOXIMESH_GATE_PICS").filter(|v| !v.is_empty()).map(PathBuf::from);
        gate_src = "VOXIMESH_GATE_PICS";
    }
    if let Some(d) = &cfg.gate_pics {
        if !d.is_dir() {
            bad(&format!("{gate_src} folder {} does not exist", d.display()));
        }
    }
    let out = PathBuf::from(out.unwrap_or_else(|| bad("-o <outdir> is required")));
    let budget = budget.unwrap_or(match target {
        Target::Uwr => Budget::Low,
        Target::Blender => Budget::High,
    });
    let (inputs, njobs) = match (&input, &batch) {
        (Some(_), Some(_)) => bad("give either an input or --batch, not both"),
        (None, None) => bad("no input"),
        (Some(p), None) => {
            if jobs.is_some() {
                bad("--jobs only goes with --batch");
            }
            (vec![PathBuf::from(p)], 1)
        }
        (None, Some(b)) => {
            if cfg.recipe.is_some() {
                bad("--recipe goes with one input; use --recipes <dir> for a batch");
            }
            let v = job::collect_inputs(Path::new(b)).unwrap_or_else(|e| bad(&e));
            if v.is_empty() {
                bad("no .vox or .png files in the batch");
            }
            let avail = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
            (v, job::resolve_jobs(jobs, avail))
        }
    };
    // a panic inside a model becomes an `error` row; keep the console quiet
    let old_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let results = job::run_batch(&inputs, &out, target, &budget, njobs, &cfg);
    std::panic::set_hook(old_hook);
    if let Err(e) = job::write_reports(&out, &results, njobs) {
        eprintln!("voximesh: {e}");
        std::process::exit(1);
    }
    let bad_rows = results.iter().filter(|r| r.status != "ok").count();
    println!("{} models, {} not ok; report in {}", results.len(), bad_rows, out.display());
    std::process::exit(if bad_rows == 0 { 0 } else { 2 });
}
