//! One model -> one result row; batches over worker threads; report writers.

use crate::check::{front_matches, meshcheck};
use crate::flat::{detect, slab};
use crate::grid::Grid;
use crate::out_glb::write_glb;
use crate::out_obj::{to_blender_space, to_uwr_space, uwr_header, write_obj, Target};
use crate::vox;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

pub const MAX_JOBS: usize = 18;
pub const DEFAULT_JOBS: usize = 16;
pub const STAGE_SLAB: &str = "slab (unconverted)";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Budget {
    Low,
    High,
    Faces(usize),
}

/// `Faces(n)` -> n. Otherwise base = max(12, surface_cells / 4); Low = min(4096, base) for uwr (base for
/// Blender); High = 4 * base, no cap. Triangles for uwr, polygons (faces) for Blender.
pub fn budget_limit(b: &Budget, target: Target, surface_cells: usize) -> usize {
    let base = (surface_cells / 4).max(12);
    match b {
        Budget::Faces(n) => *n,
        Budget::Low => match target {
            Target::Uwr => base.min(4096),
            Target::Blender => base,
        },
        Budget::High => 4 * base,
    }
}

/// Filled cells with at least one empty 6-neighbour.
pub fn surface_cells(g: &Grid) -> usize {
    let mut n = 0;
    for z in 0..g.h as i32 {
        for y in 0..g.d as i32 {
            for x in 0..g.w as i32 {
                if g.get(x, y, z) == 0 {
                    continue;
                }
                let nb = [(1, 0, 0), (-1, 0, 0), (0, 1, 0), (0, -1, 0), (0, 0, 1), (0, 0, -1)];
                if nb.iter().any(|d| g.get(x + d.0, y + d.1, z + d.2) == 0) {
                    n += 1;
                }
            }
        }
    }
    n
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobResult {
    pub input: String,
    /// ok | over-budget | gate-fail | needs-approach-a | empty | error
    pub status: String,
    /// "slab (unconverted)" for flat-slab output, "" otherwise
    pub stage: String,
    pub reason: String,
    /// notes from reading the file (several models, ...); never change the status
    pub warnings: Vec<String>,
    pub faces: usize,
    pub triangles: usize,
    pub pieces: usize,
    pub outputs: Vec<String>,
}

impl JobResult {
    fn new(input: &Path, status: &str, reason: &str) -> JobResult {
        JobResult {
            input: input.to_string_lossy().replace('\\', "/"),
            status: status.into(),
            stage: String::new(),
            reason: reason.into(),
            warnings: vec![],
            faces: 0,
            triangles: 0,
            pieces: 0,
            outputs: vec![],
        }
    }
}

fn stem_of(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Item number of a uwr input: the leading digits of the file name, zero padded to 3.
pub fn item_number(p: &Path) -> Result<String, String> {
    let s = stem_of(p);
    let d: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
    if d.is_empty() {
        return Err(format!("no item number: file name {s} must start with digits"));
    }
    Ok(format!("{:0>3}", d))
}

/// Blender output names: anything outside [A-Za-z0-9._-] becomes `_`, so the stem is safe as a file name
/// and inside the unquoted `mtllib` / `o` lines of the OBJ.
pub fn sanitize_stem(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '_' }).collect()
}

/// Output file names of a target for `stem`.
fn output_names(stem: &str, target: Target) -> Vec<String> {
    let mut v = vec![format!("{stem}.obj"), format!("{stem}.mtl")];
    if target == Target::Blender {
        v.push(format!("{stem}.glb"));
    }
    v
}

/// Removes the exact files this model would write, so a row that writes nothing never sits beside an old result.
fn clear_outputs(out_dir: &Path, stem: &str, target: Target) -> Result<(), String> {
    for n in output_names(stem, target) {
        match std::fs::remove_file(out_dir.join(&n)) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("cannot remove old {n}: {e}")),
        }
    }
    Ok(())
}

/// The output stem a job would use (uwr: NNN, Blender: the file stem).
fn out_stem(p: &Path, target: Target) -> Result<String, String> {
    match target {
        Target::Uwr => item_number(p),
        Target::Blender => {
            let s = stem_of(p);
            if s.is_empty() { Err("empty file name".into()) } else { Ok(sanitize_stem(&s)) }
        }
    }
}

fn panic_text(p: Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = p.downcast_ref::<&str>() {
        format!("panic: {s}")
    } else if let Some(s) = p.downcast_ref::<String>() {
        format!("panic: {s}")
    } else {
        "panic".to_string()
    }
}

/// Never panics: a panic becomes an `error` row.
pub fn run_one(input: &Path, out_dir: &Path, target: Target, budget: &Budget) -> JobResult {
    match catch_unwind(AssertUnwindSafe(|| work(input, out_dir, target, budget))) {
        Ok(r) => r,
        Err(p) => JobResult::new(input, "error", &panic_text(p)),
    }
}

fn work(input: &Path, out_dir: &Path, target: Target, budget: &Budget) -> JobResult {
    let mut r = JobResult::new(input, "error", "");
    // stale results of an earlier run go first, whatever this run ends up writing
    if let Ok(stem) = out_stem(input, target) {
        if let Err(e) = clear_outputs(out_dir, &stem, target) {
            r.reason = e;
            return r;
        }
    }
    let model = match vox::read(input) {
        Ok(m) => m,
        Err(e) => {
            r.reason = e;
            return r;
        }
    };
    r.warnings = model.warnings.clone();
    let g = Grid::from_model(&model);
    // decided before any writer runs: an empty mesh never reaches a writer
    if g.count() == 0 {
        r.status = "empty".into();
        r.reason = "model has no voxels".into();
        return r;
    }
    let f = match detect(&g) {
        Some(f) => f,
        None => {
            r.status = "needs-approach-a".into();
            r.reason = "not flat (thicker than 2 voxels or mixed colours in a column)".into();
            return r;
        }
    };
    let stem = match out_stem(input, target) {
        Ok(s) => s,
        Err(e) => {
            r.reason = e;
            return r;
        }
    };
    let mesh = slab(&g, &f);
    let rep_vox = meshcheck(&mesh);
    if mesh.faces.is_empty() {
        r.status = "empty".into();
        r.reason = "mesh has no faces".into();
        return r;
    }
    r.stage = STAGE_SLAB.into();
    r.faces = mesh.faces.len();
    r.triangles = mesh.tri_count();
    r.pieces = rep_vox.pieces;
    if let Err(e) = std::fs::create_dir_all(out_dir) {
        r.status = "error".into();
        r.stage.clear();
        r.reason = format!("cannot create {}: {e}", out_dir.display());
        return r;
    }
    let mut fails: Vec<String> = Vec::new();
    let written: Result<Vec<String>, String> = match target {
        Target::Uwr => {
            let y_mid = (f.y0 as f64 + (f.y1 + 1) as f64) / 2.0;
            let m = to_uwr_space(&mesh, g.w, g.h, y_mid);
            let rep = meshcheck(&m);
            if let Err(e) = rep.uwr_ok() {
                fails.push(e);
            }
            if let Err(e) = front_matches(&mesh, &f, &g) {
                fails.push(format!("front mismatch: {e}"));
            }
            let header = uwr_header(&stem, &m, rep.open_edges);
            write_obj(out_dir, &stem, &m, true, &header)
                .map(|_| output_names(&stem, target))
        }
        Target::Blender => {
            let m = to_blender_space(&mesh);
            write_obj(out_dir, &stem, &m, false, &[])
                .and_then(|_| write_glb(&out_dir.join(format!("{stem}.glb")), &m))
                .map(|_| output_names(&stem, target))
        }
    };
    match written {
        Ok(o) => r.outputs = o,
        Err(e) => {
            r.status = "error".into();
            r.stage.clear();
            r.reason = format!("write failed: {e}");
            return r;
        }
    }
    if !fails.is_empty() {
        r.status = "gate-fail".into();
        r.reason = fails.join("; ");
        return r;
    }
    // slabs are minimal: presets only hit the hard caps (checked by the uwr gate); a number is always checked
    if let Budget::Faces(_) = budget {
        let limit = budget_limit(budget, target, surface_cells(&g));
        let (n, what) = match target {
            Target::Uwr => (r.triangles, "triangles"),
            Target::Blender => (r.faces, "faces"),
        };
        if n > limit {
            r.status = "over-budget".into();
            r.reason = format!("{n} {what} > {limit}");
            return r;
        }
    }
    r.status = "ok".into();
    r
}

pub fn resolve_jobs(requested: Option<usize>, available: usize) -> usize {
    match requested {
        Some(n) => n.clamp(1, MAX_JOBS),
        None => available.clamp(1, DEFAULT_JOBS),
    }
}

/// Runs every input on `jobs` worker threads; the result vector is in input order.
pub fn run_batch(inputs: &[PathBuf], out_dir: &Path, target: Target, budget: &Budget, jobs: usize) -> Vec<JobResult> {
    // duplicate output names are decided up front, in input order, so the result is deterministic
    let mut seen: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    let mut dup: Vec<Option<String>> = vec![None; inputs.len()];
    for (i, p) in inputs.iter().enumerate() {
        if let Ok(s) = out_stem(p, target) {
            // Windows file names are case-insensitive
            let s = s.to_lowercase();
            if seen.insert(s.clone(), i).is_some() {
                dup[i] = Some(match target {
                    Target::Uwr => format!("duplicate item number {s}"),
                    Target::Blender => format!("duplicate output name {s}"),
                });
            }
        }
    }
    let next = AtomicUsize::new(0);
    let slots: Mutex<Vec<Option<JobResult>>> = Mutex::new(vec![None; inputs.len()]);
    let workers = jobs.clamp(1, MAX_JOBS).min(inputs.len().max(1));
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::SeqCst);
                if i >= inputs.len() {
                    break;
                }
                let r = match &dup[i] {
                    Some(d) => JobResult::new(&inputs[i], "error", d),
                    None => run_one(&inputs[i], out_dir, target, budget),
                };
                slots.lock().unwrap()[i] = Some(r);
            });
        }
    });
    slots.into_inner().unwrap().into_iter().map(|r| r.unwrap()).collect()
}

fn json_str(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

pub fn report_json(rs: &[JobResult]) -> String {
    let mut o = String::from("[\n");
    for (i, r) in rs.iter().enumerate() {
        let outs: Vec<String> = r.outputs.iter().map(|s| json_str(s)).collect();
        o.push_str(&format!(
            "  {{\"input\": {}, \"status\": {}, \"stage\": {}, \"reason\": {}, \"warnings\": [{}], \"faces\": {}, \"triangles\": {}, \"pieces\": {}, \"outputs\": [{}]}}{}\n",
            json_str(&r.input),
            json_str(&r.status),
            json_str(&r.stage),
            json_str(&r.reason),
            r.warnings.iter().map(|w| json_str(w)).collect::<Vec<_>>().join(", "),
            r.faces,
            r.triangles,
            r.pieces,
            outs.join(", "),
            if i + 1 < rs.len() { "," } else { "" }
        ));
    }
    o.push_str("]\n");
    o
}

/// One line per model, then totals, then `jobs N` as the last line.
pub fn report_txt(rs: &[JobResult], jobs: usize) -> String {
    let mut o = String::new();
    for r in rs {
        let name = Path::new(&r.input).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        o.push_str(&format!("{}  {}  {}/{}  {}  {}", r.status, name, r.faces, r.triangles, r.pieces, r.reason));
        if !r.stage.is_empty() {
            o.push_str(&format!("  [{}]", r.stage));
        }
        o.push('\n');
        for w in &r.warnings {
            o.push_str(&format!("  warning: {w}\n"));
        }
    }
    let mut counts: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for r in rs {
        *counts.entry(r.status.as_str()).or_insert(0) += 1;
    }
    let parts: Vec<String> = counts.iter().map(|(k, v)| format!("{k} {v}")).collect();
    o.push_str(&format!("total {}  {}\n", rs.len(), parts.join("  ")));
    o.push_str(&format!("jobs {jobs}\n"));
    o
}

pub fn write_reports(out_dir: &Path, rs: &[JobResult], jobs: usize) -> Result<(), String> {
    std::fs::create_dir_all(out_dir).map_err(|e| format!("cannot create {}: {e}", out_dir.display()))?;
    std::fs::write(out_dir.join("report.json"), report_json(rs)).map_err(|e| format!("report.json: {e}"))?;
    std::fs::write(out_dir.join("report.txt"), report_txt(rs, jobs)).map_err(|e| format!("report.txt: {e}"))?;
    Ok(())
}

/// Folder -> every `*.vox` sorted by name; otherwise a list file (one path per line, `#` comments;
/// relative paths resolve against the list file's folder).
pub fn collect_inputs(src: &Path) -> Result<Vec<PathBuf>, String> {
    if src.is_dir() {
        let mut v: Vec<PathBuf> = std::fs::read_dir(src)
            .map_err(|e| format!("cannot read {}: {e}", src.display()))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_file() && p.extension().map(|x| x.eq_ignore_ascii_case("vox")).unwrap_or(false))
            .collect();
        v.sort_by_key(|p| p.file_name().map(|s| s.to_string_lossy().to_lowercase()));
        Ok(v)
    } else {
        let t = std::fs::read_to_string(src).map_err(|e| format!("cannot read {}: {e}", src.display()))?;
        Ok(t.lines()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(|l| {
                // relative paths are relative to the list file's folder, not the working directory
                let p = PathBuf::from(l);
                match src.parent() {
                    Some(dir) if !p.is_absolute() && !p.has_root() => dir.join(p),
                    _ => p,
                }
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits() {
        assert_eq!(budget_limit(&Budget::Faces(7), Target::Uwr, 1000), 7);
        assert_eq!(budget_limit(&Budget::Low, Target::Uwr, 40), 12);
        assert_eq!(budget_limit(&Budget::Low, Target::Uwr, 100_000), 4096);
        assert_eq!(budget_limit(&Budget::High, Target::Blender, 100_000), 100_000);
    }

    #[test]
    fn jobs() {
        assert_eq!(resolve_jobs(Some(40), 36), 18);
        assert_eq!(resolve_jobs(None, 36), 16);
        assert_eq!(resolve_jobs(None, 4), 4);
    }

    #[test]
    fn stems_are_sanitised() {
        assert_eq!(sanitize_stem("my item (2)"), "my_item__2_");
        assert_eq!(sanitize_stem("a.b-c_D9"), "a.b-c_D9");
        assert_eq!(out_stem(Path::new("x/my item.vox"), Target::Blender).unwrap(), "my_item");
    }

    #[test]
    fn list_paths_resolve_against_the_list_file() {
        let d = crate::testutil::tmp("job_list");
        std::fs::write(d.join("list.txt"), "# c\nsub/a.vox\n\n/abs/b.vox\n").unwrap();
        let v = collect_inputs(&d.join("list.txt")).unwrap();
        assert_eq!(v[0], d.join("sub/a.vox"));
        assert_eq!(v[1], PathBuf::from("/abs/b.vox"));
    }

    #[test]
    fn numbers() {
        assert_eq!(item_number(Path::new("a/003-dagger.vox")).unwrap(), "003");
        assert!(item_number(Path::new("ghoul.vox")).is_err());
    }
}
