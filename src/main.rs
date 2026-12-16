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
mod perf;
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

const USAGE: &str = "usage: voximesh <sprite.png|in.vox> -o <outdir> [--recipe <file.json>] [--recipes <dir>] [--target uwr|blender] [--budget low|high|N] [--gate-pics <dir>] [--voxels] [--texture] [--texture-square N] [--crate-texture]\n       voximesh --batch <folder|list.txt> -o <outdir> [--recipes <dir>] [--target ...] [--budget ...] [--jobs N] [--gate-pics <dir>] [--voxels] [--texture] [--texture-square N] [--crate-texture]\n       voximesh --regions <sprite.png|in.vox> [--outline drop|keep] [--outline-dark N] [--merge N]";

/// `--help`: the usage lines, then what each option means.
const HELP: &str = "
A sprite (.png) or MagicaVoxel model (.vox) becomes a low-poly mesh. With a recipe the sprite is modelled
part by part; without one a flat input becomes a slab. The meshes, report.json and report.txt go to <outdir>.

  -o <outdir>           folder for the results and the two reports (made when missing)
  --batch <src>         a folder (every .png and .vox in it, by name) or a list file: one path per line,
                        # starts a comment, relative paths count from the list file's folder
  --recipe <file>       the recipe of the one input
  --recipes <dir>       folder of <input name without extension>.recipe.json files; without --recipe and
                        --recipes a recipe of that name is looked for beside the input
  --target uwr|blender  uwr (default): NNN.obj and NNN.mtl, NNN = the leading digits of the input's name;
                        blender: <name>.obj, .mtl and .glb
  --budget low|high|N   most triangles (uwr) or faces (blender). Default: low for uwr, high for blender.
                        low on uwr doubles the budget, up to 4096, until the gates pass
  --jobs N              worker threads of a batch, 1 to 18 (default: one per CPU, at most 16)
  --gate-pics <dir>     uwr's in-game pictures <NNN>.png: the sprite gate scores against them. Without it
                        the folder in the variable VOXIMESH_GATE_PICS, else the original sprite
  --voxels              recipe rows also write <name>.stage0.vox (the voxel solid before meshing)
  --texture             recipe rows also write <name>.png (the sprite's pixels) and an OBJ with UVs
  --texture-square N    the texture is a square N x N picture (power of two, 16 to 4096): the atlas
                        enlarged by the largest whole factor that fits; implies --texture
  --crate-texture       turns --texture on and textures each face of a crate part from the sprite
                        region drawn for it (its sector of the drawn hexagon); the hidden faces reuse
                        their visible face's sector, mirrored
  --regions <input>     print the region map of a sprite (the ids a recipe names) and stop
  --outline drop|keep   with --regions: black outline pixels are left out (drop, default) or are regions
  --outline-dark N      with --regions: outline pixels may be as bright as N, 0 to 255 (default 0)
  --merge N             with --regions: neighbours within colour distance N join, 0 to 765 (default 0)
  -h, --help            this text
  -V, --version         the version

exit code: 0 every row is ok; 1 bad arguments, or the reports could not be written; 2 some row is not ok
row status: ok, over-budget, gate-fail, needs-approach-a, empty, error (report.txt gives the reason;
gate-fail and over-budget rows still write their files)";

/// Every option the parser knows (a value that is one of these is a forgotten value).
const OPTIONS: [&str; 20] = [
    "-o", "--batch", "--recipe", "--recipes", "--target", "--budget", "--jobs", "--gate-pics", "--voxels", "--texture",
    "--texture-square", "--crate-texture", "--regions",
    "--outline", "--outline-dark", "--merge", "--help", "-h", "--version", "-V",
];

fn bad(msg: &str) -> ! {
    eprintln!("voximesh: {msg}\n{USAGE}");
    std::process::exit(1);
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("{USAGE}\n{HELP}");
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
    let mut seen: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if OPTIONS.contains(&a) {
            if seen.contains(&a) {
                bad(&format!("{a} is given twice"));
            }
            seen.push(a);
        }
        let mut val = |name: &str| -> String {
            i += 1;
            match args.get(i) {
                None => bad(&format!("{name} needs a value")),
                Some(v) if OPTIONS.contains(&v.as_str()) => bad(&format!("{name} needs a value, but {v} follows")),
                Some(v) => v.clone(),
            }
        };
        match a {
            "-o" => {
                let v = val("-o");
                if v.trim().is_empty() {
                    bad("-o needs a folder name");
                }
                out = Some(v);
            }
            "--batch" => batch = Some(val("--batch")),
            "--recipe" => {
                let v = PathBuf::from(val("--recipe"));
                if !v.is_file() {
                    bad(&format!("recipe file {} does not exist", v.display()));
                }
                cfg.recipe = Some(v);
            }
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
            "--crate-texture" => cfg.crate_texture = true,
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
                    o => bad(&format!("unknown outline {o} (drop or keep)")),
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
                    t => bad(&format!("unknown target {t} (uwr or blender)")),
                }
            }
            "--budget" => {
                budget = Some(match val("--budget").as_str() {
                    "low" => Budget::Low,
                    "high" => Budget::High,
                    n => match n.parse::<usize>() {
                        Ok(n) if n > 0 => Budget::Faces(n),
                        _ => bad(&format!("bad budget {n} (low, high or a number from 1)")),
                    },
                })
            }
            "--jobs" => {
                jobs = Some(match val("--jobs").parse::<usize>() {
                    Ok(n) if n > 0 => n,
                    _ => bad("--jobs needs a number from 1 (at most 18 are used)"),
                })
            }
            s if s.starts_with('-') && s.len() > 1 => bad(&format!("unknown option {s}{}", recipe::guess(s, &OPTIONS))),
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
        if input.is_some() || seen.iter().any(|o| !["--regions", "--outline", "--outline-dark", "--merge"].contains(o)) {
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
            if Path::new(p).is_dir() {
                bad(&format!("{p} is a folder: use --batch {p}"));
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
    // a panic inside a model becomes an `error` row that says where; keep the console quiet
    let old_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|info| job::note_panic(info.location().map(|l| format!("{}:{}", l.file(), l.line())))));
    let results = job::run_batch(&inputs, &out, target, &budget, njobs, &cfg);
    std::panic::set_hook(old_hook);
    perf::dump();
    if let Err(e) = job::write_reports(&out, &results, njobs) {
        eprintln!("voximesh: {e}");
        std::process::exit(1);
    }
    // the rows that need a look, so a failed run explains itself without opening the report
    for r in results.iter().filter(|r| r.status != "ok") {
        let name = Path::new(&r.input).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        eprintln!("voximesh: {name}: {}: {}", r.status, r.reason);
    }
    let bad_rows = results.iter().filter(|r| r.status != "ok").count();
    println!("{} models, {} not ok; report in {}", results.len(), bad_rows, out.display());
    std::process::exit(if bad_rows == 0 { 0 } else { 2 });
}
