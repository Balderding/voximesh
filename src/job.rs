//! One model -> one result row; batches over worker threads; report writers.

use crate::check::{front_matches, meshcheck, CheckReport, MAX_TRIANGLES};
use crate::convert::{prepare, uwr_mesh};
use crate::flat::{detect, slab};
use crate::grid::Grid;
use crate::out_glb::{write_glb, write_glb_textured};
use crate::out_obj::{bounds, to_blender_space, to_uwr_space, uwr_header, write_obj, write_obj_textured, Target};
use crate::quads::tris_to_quads;
use crate::recipe::{self, Recipe};
use crate::sprite::{flat_grid, Sprite};
use crate::spritegate::{gate, ignore_scaled, ingame_reference, sprite_match, sprite_match_textured, with_ignored, Textured};
use crate::stage0;
use crate::texture::{atlas_of, is_side, planar_uv, CrateUV, Layout};
use crate::vox;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

pub const MAX_JOBS: usize = 18;
pub const DEFAULT_JOBS: usize = 16;
pub const STAGE_SLAB: &str = "slab (unconverted)";
pub const STAGE_CONVERTED: &str = "converted";

/// Where recipes come from and what extra files a run writes.
#[derive(Debug, Clone, Default)]
pub struct Cfg {
    /// `--recipe`: one recipe file for the single input.
    pub recipe: Option<PathBuf>,
    /// `--recipes`: folder of `<stem>.recipe.json` files.
    pub recipes_dir: Option<PathBuf>,
    /// `--voxels`: converted rows also write `<stem>.stage0.vox`.
    pub voxels: bool,
    /// `--gate-pics` / `VOXIMESH_GATE_PICS`: folder of uwr's in-game 32x32 pictures `<id>.png`.
    pub gate_pics: Option<PathBuf>,
    /// `--texture`: converted rows also write `<stem>.png` (the sprite's pixels) and a textured OBJ.
    pub texture: bool,
    /// `--texture-square N`: the texture is an N x N RGBA picture (turns `texture` on).
    pub texture_square: Option<usize>,
    /// `--crate-texture`: each face of a crate part takes its texture from the sprite region drawn
    /// for it instead of the planar projection (turns `texture` on).
    pub crate_texture: bool,
}

/// The recipe of an input: `--recipe`; else `<recipes dir>/<stem>.recipe.json` when that file exists;
/// else `<input dir>/<stem>.recipe.json` when it exists (only without `--recipes`); else none.
pub fn find_recipe(input: &Path, cfg: &Cfg) -> Option<PathBuf> {
    if let Some(r) = &cfg.recipe {
        return Some(r.clone());
    }
    let name = format!("{}.recipe.json", stem_of(input));
    let dir = match &cfg.recipes_dir {
        Some(d) => d.clone(),
        None => input.parent().map(|p| p.to_path_buf()).unwrap_or_default(),
    };
    let p = dir.join(name);
    if p.is_file() { Some(p) } else { None }
}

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

#[derive(Debug, Clone, PartialEq)]
pub struct JobResult {
    pub input: String,
    /// ok | over-budget | gate-fail | needs-approach-a | empty | error
    pub status: String,
    /// "slab (unconverted)" for flat-slab output, "converted" for recipe output, "" otherwise
    pub stage: String,
    pub reason: String,
    /// notes from reading the file (several models, ...); never change the status
    pub warnings: Vec<String>,
    pub faces: usize,
    pub triangles: usize,
    pub pieces: usize,
    /// Bodies of a converted row; 0 for slabs.
    pub bodies: usize,
    /// Sprite-match scores of a converted row.
    pub silhouette: Option<f64>,
    pub colour: Option<f64>,
    /// File name of the recipe used; empty without one.
    pub recipe: String,
    /// Budgets tried: 1 for a single try, more when the low-budget ladder climbed.
    pub tries: usize,
    /// What the sprite gate scored against: "original" or "in-game"; empty for rows without a gate.
    pub gate_ref: String,
    /// Scores against the original sprite, only when the gate used the in-game picture.
    pub silhouette_original: Option<f64>,
    pub colour_original: Option<f64>,
    /// With a texture: the colour score of the textured model (the texture's texels instead of the flat
    /// face colours) against the same picture as `colour`. Reported only; the gate scores the flat colours.
    pub colour_textured: Option<f64>,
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
            bodies: 0,
            silhouette: None,
            colour: None,
            recipe: String::new(),
            tries: 1,
            gate_ref: String::new(),
            silhouette_original: None,
            colour_original: None,
            colour_textured: None,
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

fn stage0_vox_name(stem: &str) -> String {
    format!("{stem}.stage0.vox")
}

fn texture_name(stem: &str) -> String {
    format!("{stem}.png")
}

/// Both paths exist and are the same file.
fn same_file(a: &Path, b: &Path) -> bool {
    matches!((a.canonicalize(), b.canonicalize()), (Ok(x), Ok(y)) if x == y)
}

/// Removes the exact files this model would write, so a row that writes nothing never sits beside an old result.
/// The texture `<stem>.png` goes only with `--texture`, and never when it is the input itself.
fn clear_outputs(out_dir: &Path, stem: &str, target: Target, input: &Path, texture: bool) -> Result<(), String> {
    let mut names = output_names(stem, target);
    names.push(stage0_vox_name(stem));
    if texture && !same_file(&out_dir.join(texture_name(stem)), input) {
        names.push(texture_name(stem));
    }
    for n in names {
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

thread_local! {
    /// Where the last panic of this thread happened (`file:line`), noted by the panic hook.
    static PANIC_AT: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// For the panic hook: remembers where this thread panicked, so the `error` row can say it.
pub fn note_panic(at: Option<String>) {
    PANIC_AT.with(|p| *p.borrow_mut() = at.map(|s| s.replace('\\', "/")));
}

fn panic_text(p: Box<dyn std::any::Any + Send>) -> String {
    let at = PANIC_AT.with(|p| p.borrow_mut().take()).map(|a| format!(" at {a}")).unwrap_or_default();
    if let Some(s) = p.downcast_ref::<&str>() {
        format!("panic{at}: {s}")
    } else if let Some(s) = p.downcast_ref::<String>() {
        format!("panic{at}: {s}")
    } else {
        format!("panic{at}")
    }
}

/// Never panics: a panic becomes an `error` row.
pub fn run_one(input: &Path, out_dir: &Path, target: Target, budget: &Budget, cfg: &Cfg) -> JobResult {
    guarded(input, || work(input, out_dir, target, budget, cfg))
}

fn guarded(input: &Path, f: impl FnOnce() -> JobResult) -> JobResult {
    note_panic(None);
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(r) => r,
        Err(p) => JobResult::new(input, "error", &panic_text(p)),
    }
}

/// A recipe file with the input's item number under another name (in the folder recipes are looked for in),
/// as a warning for a row that found no recipe: a renamed or misspelt file would otherwise silently give a slab.
fn near_recipe(input: &Path, cfg: &Cfg) -> Option<String> {
    let id = item_number(input).ok()?;
    let dir = match &cfg.recipes_dir {
        Some(d) => d.clone(),
        None => input.parent().map(|p| p.to_path_buf()).unwrap_or_default(),
    };
    let dir = if dir.as_os_str().is_empty() { PathBuf::from(".") } else { dir };
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.file_name().to_string_lossy().into_owned()))
        .filter(|n| n.to_lowercase().ends_with(".recipe.json") && item_number(Path::new(n)).ok().as_deref() == Some(id.as_str()))
        .collect();
    names.sort();
    let n = names.first()?;
    Some(format!("no recipe used: {n} has item number {id} but is not named {}.recipe.json", stem_of(input)))
}

fn is_vox(p: &Path) -> bool {
    p.extension().map(|e| e.eq_ignore_ascii_case("vox")).unwrap_or(false)
}

fn work(input: &Path, out_dir: &Path, target: Target, budget: &Budget, cfg: &Cfg) -> JobResult {
    let mut r = JobResult::new(input, "error", "");
    crate::perf::set_item(&stem_of(input));
    // stale results of an earlier run go first, whatever this run ends up writing
    if let Ok(stem) = out_stem(input, target) {
        if let Err(e) = clear_outputs(out_dir, &stem, target, input, cfg.texture || cfg.texture_square.is_some()) {
            r.reason = e;
            return r;
        }
    }
    if let Some(rp) = find_recipe(input, cfg) {
        return work_converted(input, &rp, out_dir, target, budget, cfg, r);
    }
    let near = near_recipe(input, cfg);
    let g = if is_vox(input) {
        let model = match crate::perf!("read", vox::read(input)) {
            Ok(m) => m,
            Err(e) => {
                r.reason = e;
                return r;
            }
        };
        r.warnings = model.warnings.clone();
        r.warnings.extend(near);
        Grid::from_model(&model)
    } else {
        r.warnings.extend(near);
        match crate::perf!("read", Sprite::read(input).and_then(|s| flat_grid(&s))) {
            Ok(g) => g,
            Err(e) => {
                r.reason = e;
                return r;
            }
        }
    };
    // decided before any writer runs: an empty mesh never reaches a writer
    if g.count() == 0 {
        r.status = "empty".into();
        r.reason = "model has no voxels".into();
        return r;
    }
    let f = match crate::perf!("detect", detect(&g)) {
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
    let mesh = crate::perf!("slab", slab(&g, &f));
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
            // an error row leaves no half-written model behind
            let _ = clear_outputs(out_dir, &stem, target, input, false);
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

/// Voxel cells of the stage 0 solid with an empty 6-neighbour, as a grid-free count for the budget.
fn solid_surface_cells(so: &stage0::Solid) -> usize {
    let mut g = Grid::new(so.w, so.d, so.h, [[0u8; 4]; 256]);
    for z in 0..so.h {
        for y in 0..so.d {
            for x in 0..so.w {
                let i = x + so.w * (y + so.d * z);
                if so.part[i] != 0 && so.body[i] != 0 {
                    g.set(x, y, z, 1);
                }
            }
        }
    }
    surface_cells(&g)
}

/// A recipe error names its file: `recipe: ...` becomes `recipe <file>: ...` (other errors stay as they are).
fn name_recipe(e: String, file: &str) -> String {
    match e.strip_prefix("recipe: ") {
        Some(rest) if !file.is_empty() => format!("recipe {file}: {rest}"),
        _ => e,
    }
}

/// A recipe row: sprite -> stage 0 -> convert -> gates -> files.
fn work_converted(input: &Path, rp: &Path, out_dir: &Path, target: Target, budget: &Budget, cfg: &Cfg, mut r: JobResult) -> JobResult {
    r.recipe = rp.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let stem = match out_stem(input, target) {
        Ok(s) => s,
        Err(e) => {
            r.reason = e;
            return r;
        }
    };
    let sprite = match crate::perf!("read", Sprite::read(input)) {
        Ok(s) => s,
        Err(e) => {
            r.reason = e;
            return r;
        }
    };
    let recipe: Recipe = match crate::perf!("recipe", recipe::load(rp)) {
        Ok(x) => x,
        Err(e) => {
            r.reason = name_recipe(e, &r.recipe);
            return r;
        }
    };
    let so = match crate::perf!("stage0", stage0::build(&sprite, &recipe)) {
        Ok(s) => s,
        Err(e) => {
            r.reason = name_recipe(e, &r.recipe);
            return r;
        }
    };
    let rmap = match crate::perf!("regions", recipe::regions_of(&sprite, &recipe)) {
        Ok(m) => m,
        Err(e) => {
            r.reason = name_recipe(e, &r.recipe);
            return r;
        }
    };
    if let Err(e) = crate::perf!("front", stage0::front_ok(&so, &sprite, &rmap)) {
        r.reason = format!("stage 0 front: {e}");
        return r;
    }
    let surf = crate::perf!("surface-cells", solid_surface_cells(&so)) / (so.scale * so.scale);
    let first = match target {
        Target::Uwr => budget_limit(budget, target, surf).min(4096),
        Target::Blender => budget_limit(budget, target, surf),
    };
    // In-game picture of the item (uwr's own gate reference), when --gate-pics has one.
    let ingame = match (&cfg.gate_pics, item_number(input)) {
        (Some(d), Ok(id)) => match ingame_reference(d, &id) {
            Ok(p) => p,
            Err(note) => {
                r.warnings.push(format!("gate-pics: {id}.png {note}"));
                None
            }
        },
        _ => None,
    };
    r.gate_ref = if ingame.is_some() { "in-game" } else { "original" }.into();
    // Low uwr budgets double until the gates pass (4096 is the last try); everything else tries once.
    let mut ladder = vec![first];
    if target == Target::Uwr && *budget == Budget::Low {
        while *ladder.last().unwrap() < 4096 {
            ladder.push((ladder.last().unwrap() * 2).min(4096));
        }
    }
    // Dropped regions (recipe "drop") and a dark outline (recipe "outline_dark") count neither way in the sprite gate: on the original directly, and on
    // the in-game picture as the k x k cells of each dropped original pixel (when the sizes scale exactly).
    let orig = with_ignored(&sprite, &so.ignore);
    let ingame = ingame.map(|p| match ignore_scaled(&so.ignore, sprite.w, sprite.h, p.w, p.h) {
        Some(mask) => with_ignored(&p, &mask),
        None => {
            r.warnings.push(format!(
                "gate-pics: drop not applied to the in-game score ({}x{} sprite does not scale to {}x{})",
                sprite.w, sprite.h, p.w, p.h
            ));
            p
        }
    });
    let mut chosen = None;
    let prep = crate::perf!("prepare", prepare(&so, &recipe, &ladder));
    for (i, &limit) in ladder.iter().enumerate() {
        let c = crate::perf!("try-convert", prep.convert(&so, &recipe, limit));
        if c.mesh.faces.is_empty() {
            r.status = "empty".into();
            r.reason = "mesh has no faces".into();
            r.tries = i + 1;
            return r;
        }
        let um = crate::perf!("try-uwr-mesh", uwr_mesh(&c, &so));
        let rep = crate::perf!("try-meshcheck", meshcheck(&um));
        let sc_orig = crate::perf!("try-gate", sprite_match(&um, &orig));
        let sc = match &ingame {
            Some(p) => crate::perf!("try-gate2", sprite_match(&um, p)),
            None => sc_orig,
        };
        let mut fails: Vec<String> = Vec::new();
        let mut sprite_ok = true;
        if target == Target::Uwr {
            if let Err(e) = rep.uwr_ok_pieces(c.bodies) {
                fails.push(e);
            }
            if let Err(e) = &c.rest_ok {
                fails.push(e.clone());
            }
            if let Err(e) = gate(&sc) {
                sprite_ok = false;
                fails.push(e);
            }
        }
        let done = fails.is_empty() || i + 1 == ladder.len() || (sprite_ok && !budget_may_fix(&rep)) || prep.final_at(limit);
        if done {
            chosen = Some((limit, c, um, rep, sc, sc_orig, fails, i + 1));
            break;
        }
    }
    let (limit, c, um, rep, sc, sc_orig, fails, tries) = chosen.expect("ladder has at least one budget");
    // a crate was gated as drawn; it is written standing level (a rigid turn of the gated mesh)
    let (c, um) = if so.crates.is_empty() {
        (c, um)
    } else {
        let (c, um) = crate::perf!("stand-up", {
            let c = crate::convert::stand_up(c, &so);
            let um = uwr_mesh(&c, &so);
            (c, um)
        });
        (c, um)
    };
    // crate texture (opt-in): each face of a crate takes its texture from the sprite region drawn
    // for it. The frames are built in the space the mesh was written in: voxel units after the
    // turn above when it was applied; each writer undoes its own space map before asking.
    let crate_uv = if (cfg.crate_texture || recipe.crate_texture) && !so.crates.is_empty() && !um.verts.is_empty() {
        Some(CrateUV::new(&so, crate::convert::stand_up_turn(&so)))
    } else {
        None
    };
    r.tries = tries;
    r.silhouette = Some(sc.silhouette);
    r.colour = Some(sc.colour);
    if ingame.is_some() {
        r.silhouette_original = Some(sc_orig.silhouette);
        r.colour_original = Some(sc_orig.colour);
    }
    r.stage = STAGE_CONVERTED.into();
    let out_mesh = if target == Target::Blender { tris_to_quads(&c.mesh) } else { c.mesh.clone() };
    r.faces = out_mesh.faces.len();
    r.triangles = out_mesh.tri_count();
    r.pieces = rep.pieces;
    r.bodies = c.bodies;
    let fail_stage = |r: &mut JobResult, reason: String| {
        r.status = "error".into();
        r.stage.clear();
        r.silhouette = None;
        r.colour = None;
        r.silhouette_original = None;
        r.colour_original = None;
        r.colour_textured = None;
        r.gate_ref.clear();
        r.reason = reason;
    };
    if let Err(e) = std::fs::create_dir_all(out_dir) {
        fail_stage(&mut r, format!("cannot create {}: {e}", out_dir.display()));
        return r;
    }
    let mut outputs: Vec<String> = Vec::new();
    // Texture: the sprite's pixels, planar from the front (u = x / so.w, v = z / so.h in the mesh's own
    // voxel space; the written vertices are mapped back to that space first), into the atlas half for
    // front/back faces or for side faces (normals are kept by both space transforms).
    let png_name = texture_name(&stem);
    let mut layout = Layout::atlas(sprite.w, sprite.h);
    let texture = if cfg.texture || recipe.texture || cfg.texture_square.is_some() || cfg.crate_texture || recipe.crate_texture {
        if let Some(side) = cfg.texture_square {
            layout = match Layout::square(sprite.w, sprite.h, side) {
                Ok(l) => l,
                Err(e) => {
                    fail_stage(&mut r, e);
                    return r;
                }
            };
        }
        if same_file(&out_dir.join(&png_name), input) {
            fail_stage(&mut r, format!("texture {png_name} would overwrite the input"));
            return r;
        }
        Some(crate::perf!("texture", atlas_of(&sprite, recipe.outline_dark)))
    } else {
        None
    };
    let (sw, sh) = (so.w as f64, so.h as f64);
    if let Some(t) = &texture {
        // the textured model as a reader shows it (uwr space, the texture file's own pixels and UVs)
        let s = 32.0 / sh;
        let uv = |p: [f64; 3], n: [f64; 3]| {
            // a crate face takes its UV from the drawn sector of its face; everything else the
            // planar projection from the sprite camera. Undo the uwr space map first:
            // x' = s*x - 16, y' = s*(y - y_mid), z' = s*z.
            if let Some(cu) = &crate_uv {
                if let Some(uv) = cu.uv([(p[0] + 16.0) / s, p[1] / s + so.y_mid, p[2] / s], n) {
                    return layout.uv(uv, false);
                }
            }
            layout.uv(planar_uv([(p[0] + 16.0) / s, 0.0, p[2] / s], sw, sh), is_side(n))
        };
        let px = layout.pixels(t);
        let tex = Textured { uv: &uv, w: layout.tex_w, h: layout.tex_h, px: &px };
        r.colour_textured = Some(crate::perf!("tex-gate", sprite_match_textured(&um, ingame.as_ref().unwrap_or(&orig), &tex)).colour);
    }
    let written: Result<(), String> = crate::perf!("write", match target {
        Target::Uwr => {
            let mut header = uwr_header(&stem, &um, rep.open_edges);
            header.push(format!("converted: recipe {}, parts {}, bodies {}", r.recipe, recipe.parts.len(), c.bodies));
            match &texture {
                None => write_obj(out_dir, &stem, &um, true, &header),
                Some(_) => {
                    header.push(layout.describe(&png_name));
                    let s = 32.0 / sh;
                    let uv = |p: [f64; 3], n: [f64; 3]| {
                        // a crate face takes its UV from the drawn sector of its face; everything
                        // else the planar projection. Undo the uwr space map first.
                        if let Some(cu) = &crate_uv {
                            if let Some(uv) = cu.uv([(p[0] + 16.0) / s, p[1] / s + so.y_mid, p[2] / s], n) {
                                return layout.uv(uv, false);
                            }
                        }
                        layout.uv(planar_uv([(p[0] + 16.0) / s, 0.0, p[2] / s], sw, sh), is_side(n))
                    };
                    write_obj_textured(out_dir, &stem, &um, true, &header, uv, &png_name)
                }
            }
        }
        Target::Blender => {
            let m = to_blender_space(&out_mesh);
            match &texture {
                None => write_obj(out_dir, &stem, &m, false, &[]).and_then(|_| write_glb(&out_dir.join(format!("{stem}.glb")), &m)),
                Some(t) => {
                    // to_blender_space moved x by -cx, y by -cy and z by -lo_z
                    let (lo, hi) = bounds(&out_mesh);
                    let (cx, cy, lz) = ((lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, lo[2]);
                    let uv = |p: [f64; 3], n: [f64; 3]| {
                        // a crate face takes its UV from the drawn sector of its face; everything
                        // else the planar projection. Undo the translation first.
                        if let Some(cu) = &crate_uv {
                            if let Some(uv) = cu.uv([p[0] + cx, p[1] + cy, p[2] + lz], n) {
                                return layout.uv(uv, false);
                            }
                        }
                        layout.uv(planar_uv([p[0] + cx, 0.0, p[2] + lz], sw, sh), is_side(n))
                    };
                    let png = layout.png(t);
                    write_obj_textured(out_dir, &stem, &m, false, &[], uv, &png_name)
                        .and_then(|_| write_glb_textured(&out_dir.join(format!("{stem}.glb")), &m, uv, &png))
                }
            }
        }
    });
    let written = written.and_then(|_| match &texture {
        None => Ok(()),
        Some(t) => std::fs::write(out_dir.join(&png_name), layout.png(t)).map_err(|e| format!("{png_name}: {e}")),
    });
    if let Err(e) = written {
        // an error row leaves no half-written model behind
        let _ = clear_outputs(out_dir, &stem, target, input, texture.is_some());
        fail_stage(&mut r, format!("write failed: {e}"));
        return r;
    }
    outputs.extend(output_names(&stem, target));
    if texture.is_some() {
        outputs.push(png_name);
    }
    if cfg.voxels {
        let name = stage0_vox_name(&stem);
        let w = stage0::to_vox(&so, &sprite).and_then(|v| vox::write(&out_dir.join(&name), &v));
        if let Err(e) = w {
            let _ = clear_outputs(out_dir, &stem, target, input, texture.is_some());
            fail_stage(&mut r, format!("write failed: {e}"));
            return r;
        }
        outputs.push(name);
    }
    r.outputs = outputs;
    if !fails.is_empty() {
        r.status = "gate-fail".into();
        r.reason = fails.join("; ");
        return r;
    }
    // uwr counts triangles; Blender counts the polygons written (after the quad merge), as the slab rows do
    let (n, what) = match target {
        Target::Uwr => (c.reached, "triangles"),
        Target::Blender => (r.faces, "faces"),
    };
    if n > limit {
        r.status = "over-budget".into();
        r.reason = format!("{n} {what} > {limit}");
        return r;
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
pub fn run_batch(inputs: &[PathBuf], out_dir: &Path, target: Target, budget: &Budget, jobs: usize, cfg: &Cfg) -> Vec<JobResult> {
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
    let worker = || loop {
        let i = next.fetch_add(1, Ordering::SeqCst);
        if i >= inputs.len() {
            break;
        }
        let r = match &dup[i] {
            Some(d) => JobResult::new(&inputs[i], "error", d),
            None => run_one(&inputs[i], out_dir, target, budget, cfg),
        };
        // a poisoned lock still holds every finished row
        slots.lock().unwrap_or_else(|e| e.into_inner())[i] = Some(r);
    };
    std::thread::scope(|s| {
        // a thread the system refuses is not fatal: the others (at worst this one) take its rows
        let started = (0..workers).filter(|_| std::thread::Builder::new().spawn_scoped(s, worker).is_ok()).count();
        if started == 0 {
            worker();
        }
    });
    let slots = slots.into_inner().unwrap_or_else(|e| e.into_inner());
    // every index is claimed by a worker; a row is missing only if its thread died outside `run_one`
    slots
        .into_iter()
        .zip(inputs)
        .map(|(r, p)| r.unwrap_or_else(|| JobResult::new(p, "error", "the worker thread died before the row finished")))
        .collect()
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

fn num3(v: Option<f64>) -> String {
    match v {
        Some(x) => format!("{x:.3}"),
        None => "null".to_string(),
    }
}

pub fn report_json(rs: &[JobResult]) -> String {
    let mut o = String::from("[\n");
    for (i, r) in rs.iter().enumerate() {
        let outs: Vec<String> = r.outputs.iter().map(|s| json_str(s)).collect();
        o.push_str(&format!(
            "  {{\"input\": {}, \"status\": {}, \"stage\": {}, \"reason\": {}, \"warnings\": [{}], \"faces\": {}, \"triangles\": {}, \"pieces\": {}, \"bodies\": {}, \"silhouette\": {}, \"colour\": {}, \"recipe\": {}, \"tries\": {}, \"gate_ref\": {}{}, \"outputs\": [{}]}}{}\n",
            json_str(&r.input),
            json_str(&r.status),
            json_str(&r.stage),
            json_str(&r.reason),
            r.warnings.iter().map(|w| json_str(w)).collect::<Vec<_>>().join(", "),
            r.faces,
            r.triangles,
            r.pieces,
            r.bodies,
            num3(r.silhouette),
            num3(r.colour),
            json_str(&r.recipe),
            r.tries,
            json_str(&r.gate_ref),
            match (r.silhouette_original, r.colour_original) {
                (Some(s), Some(c)) => format!(", \"silhouette_original\": {s:.3}, \"colour_original\": {c:.3}"),
                _ => String::new(),
            } + &match r.colour_textured {
                Some(c) => format!(", \"colour_textured\": {c:.3}"),
                None => String::new(),
            },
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
        if let (Some(s), Some(c)) = (r.silhouette, r.colour) {
            o.push_str(&format!("  sil {s:.3} col {c:.0}"));
        }
        if let Some(c) = r.colour_textured {
            o.push_str(&format!(" tex col {c:.0}"));
        }
        if r.gate_ref == "in-game" {
            o.push_str(" ref in-game");
        }
        if r.tries > 1 {
            o.push_str(&format!(" tries {}", r.tries));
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

/// Folder -> every `*.vox` and `*.png` sorted by lower-case name; otherwise a list file (one path per line, `#` comments;
/// relative paths resolve against the list file's folder).
pub fn collect_inputs(src: &Path) -> Result<Vec<PathBuf>, String> {
    if src.is_dir() {
        let mut v: Vec<PathBuf> = std::fs::read_dir(src)
            .map_err(|e| format!("cannot read {}: {e}", src.display()))?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.is_file() && p.extension().map(|x| x.eq_ignore_ascii_case("vox") || x.eq_ignore_ascii_case("png")).unwrap_or(false))
            .collect();
        v.sort_by_key(|p| p.file_name().map(|s| s.to_string_lossy().to_lowercase()));
        Ok(v)
    } else {
        let bytes = std::fs::read(src).map_err(|e| format!("cannot read {}: {e}", src.display()))?;
        if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
            return Err(format!("{} is UTF-16: save the list as UTF-8", src.display()));
        }
        let t = String::from_utf8(bytes)
            .map_err(|_| format!("{} is not a text list (one path per line): for one input leave out --batch", src.display()))?;
        // a byte order mark is not part of the first path; neither are the quotes of a pasted path
        let t = t.strip_prefix('\u{feff}').unwrap_or(&t);
        Ok(t.lines()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(|l| l.strip_prefix('"').and_then(|x| x.strip_suffix('"')).unwrap_or(l))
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

/// True when a bigger budget might still fix the mesh check: open or non-manifold edges, or too many
/// triangles. The ladder keeps climbing for these. Rest errors (support, stray) and a body-count
/// mismatch do not depend on the budget, so once the sprite gate passes and only those are left
/// the ladder stops.
fn budget_may_fix(rep: &CheckReport) -> bool {
    rep.open_edges != 0 || rep.nonmanifold_edges != 0 || rep.triangles > MAX_TRIANGLES
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ladder_climbs_only_for_budget_errors() {
        let ok = CheckReport { open_edges: 0, nonmanifold_edges: 0, flipped_edges: 0, malformed: 0, triangles: 100, pieces: 3 };
        assert!(!budget_may_fix(&ok));
        assert!(budget_may_fix(&CheckReport { open_edges: 2, ..ok.clone() }));
        assert!(budget_may_fix(&CheckReport { nonmanifold_edges: 1, ..ok.clone() }));
        assert!(budget_may_fix(&CheckReport { triangles: MAX_TRIANGLES + 1, ..ok.clone() }));
        assert!(!budget_may_fix(&CheckReport { triangles: MAX_TRIANGLES, ..ok }));
    }

    #[test]
    fn a_panic_becomes_an_error_row_with_its_place() {
        let r = guarded(Path::new("a/003-x.png"), || {
            note_panic(Some("src\\dc.rs:12".into()));
            std::panic::resume_unwind(Box::new("boom".to_string()))
        });
        assert_eq!((r.status.as_str(), r.reason.as_str()), ("error", "panic at src/dc.rs:12: boom"));
        // the place does not leak into the next row
        let r = guarded(Path::new("a/004-x.png"), || std::panic::resume_unwind(Box::new("again")));
        assert_eq!(r.reason, "panic: again");
    }

    #[test]
    fn list_lines_lose_mark_and_quotes() {
        let d = crate::testutil::tmp("job_list_bom");
        std::fs::write(d.join("list.txt"), "\u{feff}\"sub dir/a.vox\"\r\n  b.png  \r\n").unwrap();
        let v = collect_inputs(&d.join("list.txt")).unwrap();
        assert_eq!(v, vec![d.join("sub dir/a.vox"), d.join("b.png")]);
    }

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
