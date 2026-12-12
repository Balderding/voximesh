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
mod png;
mod recipe;
mod sprite;
mod spritegate;
mod stage0;
mod vox;

#[cfg(test)]
#[path = "../tests/common/mod.rs"]
mod testutil;

use job::Budget;
use out_obj::Target;
use std::path::{Path, PathBuf};

const USAGE: &str = "usage: voximesh <in.vox> -o <outdir> [--target uwr|blender] [--budget low|high|N]\n       voximesh --batch <folder|list.txt> -o <outdir> [--target ...] [--budget ...] [--jobs N]";

fn bad(msg: &str) -> ! {
    eprintln!("voximesh: {msg}\n{USAGE}");
    std::process::exit(1);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version") {
        println!("voximesh {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    let mut input: Option<String> = None;
    let mut batch: Option<String> = None;
    let mut out: Option<String> = None;
    let mut target = Target::Uwr;
    let mut budget: Option<Budget> = None;
    let mut jobs: Option<usize> = None;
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
            let v = job::collect_inputs(Path::new(b)).unwrap_or_else(|e| bad(&e));
            if v.is_empty() {
                bad("no .vox files in the batch");
            }
            let avail = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1);
            (v, job::resolve_jobs(jobs, avail))
        }
    };
    // a panic inside a model becomes an `error` row; keep the console quiet
    let old_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let results = job::run_batch(&inputs, &out, target, &budget, njobs);
    std::panic::set_hook(old_hook);
    if let Err(e) = job::write_reports(&out, &results, njobs) {
        eprintln!("voximesh: {e}");
        std::process::exit(1);
    }
    let bad_rows = results.iter().filter(|r| r.status != "ok").count();
    println!("{} models, {} not ok; report in {}", results.len(), bad_rows, out.display());
    std::process::exit(if bad_rows == 0 { 0 } else { 2 });
}
