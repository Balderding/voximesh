//! The recipe file: which part of a sprite becomes which shape.

use crate::json::{self, Json};
use crate::sprite::{Outline, RegionMap};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Axis {
    Auto,
    X,
    Z,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Slab { thickness: f64 },
    Box { depth: f64 },
    Roll { axis: Axis, radius: Option<f64> },
    Dome { centre: f64, rim: f64, falloff: f64 },
    Blade { spine: f64, edge: f64, axis: Axis },
    Ball { radius: Option<f64> },
    Rim { width: f64, rim: f64, inner: f64 },
    /// A box drawn in 3/4 view (three faces visible), rebuilt as a true cuboid posed as drawn;
    /// `cells` > 1 splits the longest edge into that many colour cells (the others in proportion).
    Crate { cells: usize },
    /// A round puff: the depth follows the distance to the part's outline (a circle arc from the
    /// edge to the middle); `depth` is the full depth at the middle (default: the part's width there).
    Puff { depth: Option<f64> },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pieces {
    One,
    Separate,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ColourMode {
    Part,
    Gradient,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PartSpec {
    pub name: String,
    pub regions: Vec<u16>,
    pub colours: Vec<[u8; 3]>,
    pub rest: bool,
    pub shape: Shape,
    pub shift: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Recipe {
    pub scale: usize,
    pub outline: Outline,
    pub pieces: Pieces,
    pub colour: ColourMode,
    pub band: f64,
    pub floor_deg: f64,
    /// Build parts from smoothed outlines (default); false = Plan 2's pixel squares.
    pub smooth: bool,
    pub parts: Vec<PartSpec>,
    /// Region ids taken out of the sprite before stage 0 (not modelled; the gates treat their pixels
    /// like black ones, counting neither way).
    pub drop: Vec<u16>,
    /// Pixels with max(r, g, b) <= this, 8-connected through such pixels to the background, are the
    /// outline (0 = only pure black, the old rule); see `sprite::outline_mask_dark`.
    pub outline_dark: u8,
    /// Neighbouring regions within this colour distance join one region (0 = off).
    pub merge: u32,
    /// Also write the sprite's pixels as a texture (`<stem>.png`, OBJ with UVs); like `--texture`.
    pub texture: bool,
    /// Above 0: outlines are straightened over stair steps up to this many pixels long (for big
    /// pictures whose outlines step by several pixels); see `outline2d::soften_loops`.
    pub soften: f64,
}

const TOP_KEYS: [&str; 15] = [
    "voximesh_recipe", "item", "scale", "outline", "pieces", "colour", "band", "floor_deg", "smooth", "parts", "drop",
    "outline_dark", "merge", "texture", "soften",
];
const PART_KEYS: [&str; 6] = ["name", "regions", "colours", "rest", "recipe", "shift"];

fn num(key: &str, v: &Json) -> Result<f64, String> {
    match v {
        Json::Num(n) => Ok(*n),
        _ => Err(format!("recipe: {key} must be a number")),
    }
}

fn whole(key: &str, v: &Json) -> Result<i64, String> {
    let n = num(key, v)?;
    if n.fract() != 0.0 || n.abs() > 1e9 {
        return Err(format!("recipe: {key} must be a whole number, got {n}"));
    }
    Ok(n as i64)
}

fn text<'a>(key: &str, v: &'a Json) -> Result<&'a str, String> {
    match v {
        Json::Str(s) => Ok(s),
        _ => Err(format!("recipe: {key} must be a string")),
    }
}

fn boolean(key: &str, v: &Json) -> Result<bool, String> {
    match v {
        Json::Bool(b) => Ok(*b),
        _ => Err(format!("recipe: {key} must be true or false")),
    }
}

fn range(key: &str, v: &Json, lo: f64, hi: f64, lo_open: bool) -> Result<f64, String> {
    let n = num(key, v)?;
    let ok = n <= hi && if lo_open { n > lo } else { n >= lo };
    if !ok {
        let (l, r) = if lo_open { ('(', ']') } else { ('[', ']') };
        return Err(format!("recipe: {key} {n} is outside {l}{lo}, {hi}{r}"));
    }
    Ok(n)
}

/// Longest length in sprite pixels (a 128 px picture needs more than the 32 of a 32 px one).
pub const MAX_LEN: f64 = 128.0;

fn length(key: &str, v: &Json) -> Result<f64, String> {
    range(key, v, 0.0, MAX_LEN, true)
}

fn axis(v: &Json) -> Result<Axis, String> {
    match text("axis", v)? {
        "auto" => Ok(Axis::Auto),
        "x" => Ok(Axis::X),
        "z" => Ok(Axis::Z),
        o => Err(format!("recipe: axis {o} is not auto, x or z")),
    }
}

fn hex_colour(v: &Json) -> Result<[u8; 3], String> {
    let s = text("colours", v)?;
    if s.len() != 6 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("recipe: colours {s} is not 6 hex digits"));
    }
    let b = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).unwrap();
    Ok([b(0), b(2), b(4)])
}

fn part(v: &Json) -> Result<PartSpec, String> {
    let Json::Obj(o) = v else { return Err("recipe: a part must be an object".into()) };
    let name = match o.iter().find(|(e, _)| e == "name") {
        Some((_, v)) => text("name", v)?.to_string(),
        None => return Err("recipe: a part needs a name".into()),
    };
    // errors inside the part name it: `recipe: part <name>: ...`
    part_body(o, name.clone()).map_err(|e| {
        if e.starts_with(&format!("recipe: part {name} ")) {
            e
        } else {
            format!("recipe: part {name}: {}", e.strip_prefix("recipe: ").unwrap_or(&e))
        }
    })
}

fn part_body(o: &[(String, Json)], name: String) -> Result<PartSpec, String> {
    let get = |k: &str| o.iter().find(|(e, _)| e == k).map(|(_, v)| v);
    let kind = match get("recipe") {
        Some(v) => text("recipe", v)?,
        None => return Err(format!("recipe: part {name} needs a recipe key")),
    };
    // (key list of the shape, in order)
    let shape_keys: &[&str] = match kind {
        "slab" => &["thickness"],
        "box" => &["depth"],
        "roll" | "cylinder" => &["axis", "radius"],
        "dome" => &["centre", "rim", "falloff"],
        "blade" | "taper" => &["spine", "edge", "axis"],
        "ball" | "sphere" => &["radius"],
        "rim" | "extrude-rim" => &["width", "rim", "inner"],
        "crate" => &["cells"],
        "puff" => &["depth"],
        o => return Err(format!("recipe: part {name} has unknown recipe {o}")),
    };
    for (k, _) in o {
        if !PART_KEYS.contains(&k.as_str()) && !shape_keys.contains(&k.as_str()) {
            return Err(format!("recipe: unknown key {k}"));
        }
    }
    let need = |k: &str| -> Result<f64, String> {
        match get(k) {
            Some(v) => length(k, v),
            None => Err(format!("recipe: part {name} needs {k}")),
        }
    };
    let opt_len = |k: &str| -> Result<Option<f64>, String> { get(k).map(|v| length(k, v)).transpose() };
    let ax = |d: Axis| -> Result<Axis, String> { get("axis").map(axis).unwrap_or(Ok(d)) };
    let shape = match kind {
        "slab" => Shape::Slab { thickness: need("thickness")? },
        "box" => Shape::Box { depth: need("depth")? },
        "roll" | "cylinder" => Shape::Roll { axis: ax(Axis::Auto)?, radius: opt_len("radius")? },
        "dome" => Shape::Dome {
            centre: need("centre")?,
            rim: need("rim")?,
            falloff: get("falloff").map(|v| range("falloff", v, 0.5, 8.0, false)).unwrap_or(Ok(2.0))?,
        },
        "blade" | "taper" => Shape::Blade { spine: need("spine")?, edge: need("edge")?, axis: ax(Axis::Auto)? },
        "ball" | "sphere" => Shape::Ball { radius: opt_len("radius")? },
        "crate" => Shape::Crate {
            cells: match get("cells") {
                None => 1,
                Some(v) => {
                    let n = whole("cells", v)?;
                    if !(1..=16).contains(&n) {
                        return Err(format!("recipe: cells {n} is outside [1, 16]"));
                    }
                    n as usize
                }
            },
        },
        "puff" => Shape::Puff { depth: opt_len("depth")? },
        _ => Shape::Rim { width: need("width")?, rim: need("rim")?, inner: need("inner")? },
    };
    let mut regions = Vec::new();
    if let Some(v) = get("regions") {
        let Json::Arr(a) = v else { return Err("recipe: regions must be a list".into()) };
        for e in a {
            let n = whole("regions", e)?;
            if !(1..=65535).contains(&n) {
                return Err(format!("recipe: regions {n} is outside [1, 65535]"));
            }
            regions.push(n as u16);
        }
    }
    let mut colours = Vec::new();
    if let Some(v) = get("colours") {
        let Json::Arr(a) = v else { return Err("recipe: colours must be a list".into()) };
        for e in a {
            colours.push(hex_colour(e)?);
        }
    }
    let rest = get("rest").map(|v| boolean("rest", v)).unwrap_or(Ok(false))?;
    let shift = get("shift").map(|v| range("shift", v, -MAX_LEN / 2.0, MAX_LEN / 2.0, false)).unwrap_or(Ok(0.0))?;
    Ok(PartSpec { name, regions, colours, rest, shape, shift })
}

pub fn parse_recipe(text_in: &str) -> Result<Recipe, String> {
    // a UTF-8 byte order mark (PowerShell 5, older editors) is not part of the JSON
    let text_in = text_in.strip_prefix('\u{feff}').unwrap_or(text_in);
    let j = json::parse(text_in).map_err(|e| format!("recipe: {e}"))?;
    let Json::Obj(o) = &j else { return Err("recipe: the file must be a JSON object".into()) };
    for (k, _) in o {
        if !TOP_KEYS.contains(&k.as_str()) {
            return Err(format!("recipe: unknown key {k}"));
        }
    }
    let get = |k: &str| o.iter().find(|(e, _)| e == k).map(|(_, v)| v);
    match get("voximesh_recipe") {
        None => return Err("recipe: voximesh_recipe is missing".into()),
        Some(v) => {
            let n = whole("voximesh_recipe", v)?;
            if n != 1 {
                return Err(format!("recipe: voximesh_recipe {n} is not supported (must be 1)"));
            }
        }
    }
    if let Some(v) = get("item") {
        text("item", v)?;
    }
    let scale = match get("scale") {
        None => 4,
        Some(v) => {
            let n = whole("scale", v)?;
            if !(1..=8).contains(&n) {
                return Err(format!("recipe: scale {n} is outside [1, 8]"));
            }
            n as usize
        }
    };
    let outline = match get("outline").map(|v| text("outline", v)).transpose()? {
        None | Some("drop") => Outline::Drop,
        Some("keep") => Outline::Keep,
        Some(o) => return Err(format!("recipe: outline {o} is not drop or keep")),
    };
    let pieces = match get("pieces").map(|v| text("pieces", v)).transpose()? {
        None | Some("one") => Pieces::One,
        Some("separate") => Pieces::Separate,
        Some(o) => return Err(format!("recipe: pieces {o} is not one or separate")),
    };
    let colour = match get("colour").map(|v| text("colour", v)).transpose()? {
        None | Some("part") => ColourMode::Part,
        Some("gradient") => ColourMode::Gradient,
        Some(o) => return Err(format!("recipe: colour {o} is not part or gradient")),
    };
    let band = get("band").map(|v| range("band", v, 0.0, 0.5, true)).unwrap_or(Ok(0.5))?;
    let floor_deg = get("floor_deg").map(|v| range("floor_deg", v, 1.0, 89.0, false)).unwrap_or(Ok(58.0))?;
    let smooth = get("smooth").map(|v| boolean("smooth", v)).unwrap_or(Ok(true))?;
    let parts = match get("parts") {
        Some(Json::Arr(a)) if !a.is_empty() => a.iter().map(part).collect::<Result<Vec<_>, _>>()?,
        Some(Json::Arr(_)) => return Err("recipe: parts is empty".into()),
        Some(_) => return Err("recipe: parts must be a list".into()),
        None => return Err("recipe: parts is missing".into()),
    };
    if parts.iter().filter(|p| p.rest).count() > 1 {
        return Err("recipe: only one part may have rest".into());
    }
    let mut drop: Vec<u16> = Vec::new();
    if let Some(v) = get("drop") {
        let Json::Arr(a) = v else { return Err("recipe: drop must be a list".into()) };
        for e in a {
            let n = whole("drop", e)?;
            if !(1..=65535).contains(&n) {
                return Err(format!("recipe: drop {n} is outside [1, 65535]"));
            }
            if drop.contains(&(n as u16)) {
                return Err(format!("recipe: drop names region {n} twice"));
            }
            drop.push(n as u16);
        }
    }
    let outline_dark = match get("outline_dark") {
        None => 0,
        Some(v) => {
            let n = whole("outline_dark", v)?;
            if !(0..=255).contains(&n) {
                return Err(format!("recipe: outline_dark {n} is outside [0, 255]"));
            }
            n as u8
        }
    };
    let merge = match get("merge") {
        None => 0,
        Some(v) => {
            let n = whole("merge", v)?;
            if !(0..=765).contains(&n) {
                return Err(format!("recipe: merge {n} is outside [0, 765]"));
            }
            n as u32
        }
    };
    let texture = get("texture").map(|v| boolean("texture", v)).unwrap_or(Ok(false))?;
    let soften = get("soften").map(|v| range("soften", v, 0.0, 16.0, false)).unwrap_or(Ok(0.0))?;
    Ok(Recipe { scale, outline, pieces, colour, band, floor_deg, smooth, parts, drop, outline_dark, merge, texture, soften })
}

/// The region map the recipe sees (its outline rule, dark threshold and merge distance).
pub fn regions_of(s: &crate::sprite::Sprite, r: &Recipe) -> Result<RegionMap, String> {
    crate::sprite::region_map_with(s, r.outline, r.outline_dark, r.merge)
}

pub fn load(path: &Path) -> Result<Recipe, String> {
    let t = std::fs::read_to_string(path).map_err(|e| format!("recipe: cannot read {}: {e}", path.display()))?;
    parse_recipe(&t)
}

/// Index `k - 1` = part index + 1 for region `k`, 0 for a dropped region. Order: explicit regions,
/// then colours, then rest; colours and rest pass over dropped regions.
pub fn assign(r: &Recipe, m: &RegionMap) -> Result<Vec<u16>, String> {
    let n = m.regions.len();
    let mut out = vec![0u16; n];
    let mut by_colour = vec![false; n];
    let mut dropped = vec![false; n];
    for &k in &r.drop {
        let k = k as usize;
        if k > n {
            return Err(format!("recipe: drop names region {k} but the sprite has {n} regions"));
        }
        dropped[k - 1] = true;
    }
    for (pi, p) in r.parts.iter().enumerate() {
        for &k in &p.regions {
            let k = k as usize;
            if k > n {
                return Err(format!("recipe: part {} names region {k} but the sprite has {n} regions", p.name));
            }
            if dropped[k - 1] {
                return Err(format!("recipe: region {k} is in drop and in part {}", p.name));
            }
            if out[k - 1] != 0 {
                return Err(format!("recipe: region {k} is in two parts"));
            }
            out[k - 1] = pi as u16 + 1;
        }
    }
    for (pi, p) in r.parts.iter().enumerate() {
        let me = pi as u16 + 1;
        for c in &p.colours {
            for k in 0..n {
                if m.regions[k].colour != *c || dropped[k] {
                    continue;
                }
                if out[k] == 0 {
                    out[k] = me;
                    by_colour[k] = true;
                } else if by_colour[k] && out[k] != me {
                    return Err(format!("recipe: region {} is in two parts", k + 1));
                }
            }
        }
    }
    if let Some(ri) = r.parts.iter().position(|p| p.rest) {
        for (o, _) in out.iter_mut().zip(&dropped).filter(|(o, d)| **o == 0 && !**d) {
            *o = ri as u16 + 1;
        }
    }
    if let Some(k) = (0..n).find(|&k| out[k] == 0 && !dropped[k]) {
        let g = &m.regions[k];
        return Err(format!(
            "recipe: region {} ({:02x}{:02x}{:02x}, {} px) is in no part",
            k + 1,
            g.colour[0],
            g.colour[1],
            g.colour[2],
            g.pixels
        ));
    }
    for (pi, p) in r.parts.iter().enumerate() {
        if !out.contains(&(pi as u16 + 1)) {
            return Err(format!("recipe: part {} has no pixels", p.name));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sprite::{region_map, Sprite};

    fn one(extra: &str) -> String {
        format!(r#"{{"voximesh_recipe":1{extra},"parts":[{{"name":"p","rest":true,"recipe":"slab","thickness":1}}]}}"#)
    }

    #[test]
    fn recipe_defaults() {
        let r = parse_recipe(r#"{"voximesh_recipe":1,"parts":[{"name":"p","rest":true,"recipe":"slab","thickness":1}]}"#)
            .unwrap();
        assert_eq!(r.scale, 4);
        assert_eq!(r.outline, Outline::Drop);
        assert_eq!(r.pieces, Pieces::One);
        assert_eq!(r.colour, ColourMode::Part);
        assert_eq!(r.band, 0.5);
        assert_eq!(r.floor_deg, 58.0);
        assert!(r.smooth);
        assert_eq!((r.outline_dark, r.merge), (0, 0));
        assert_eq!(r.parts[0].shape, Shape::Slab { thickness: 1.0 });
        assert!(r.parts[0].rest);
        assert_eq!(r.parts[0].shift, 0.0);
    }

    fn shape_of(kind: &str, keys: &str) -> Shape {
        let t = format!(r#"{{"voximesh_recipe":1,"parts":[{{"name":"p","rest":true,"recipe":"{kind}"{keys}}}]}}"#);
        parse_recipe(&t).unwrap().parts.remove(0).shape
    }

    #[test]
    fn recipe_aliases() {
        assert!(matches!(shape_of("cylinder", ""), Shape::Roll { axis: Axis::Auto, radius: None }));
        assert!(matches!(shape_of("taper", r#","spine":0.8,"edge":0.2"#), Shape::Blade { .. }));
        assert!(matches!(shape_of("sphere", ""), Shape::Ball { radius: None }));
        assert!(matches!(shape_of("extrude-rim", r#","width":1,"rim":1,"inner":1"#), Shape::Rim { .. }));
        assert!(matches!(shape_of("dome", r#","centre":2,"rim":1"#), Shape::Dome { falloff, .. } if falloff == 2.0));
        assert_eq!(shape_of("crate", ""), Shape::Crate { cells: 1 });
        assert_eq!(shape_of("crate", r#","cells":8"#), Shape::Crate { cells: 8 });
        assert_eq!(shape_of("puff", ""), Shape::Puff { depth: None });
        assert_eq!(shape_of("puff", r#","depth":6"#), Shape::Puff { depth: Some(6.0) });
    }

    #[test]
    fn recipe_errors() {
        let bad = |s: String| parse_recipe(&s).unwrap_err();
        let e = bad(one("").replace("thickness", "thiknes"));
        assert!(e.contains("unknown key thiknes"), "{e}");
        let e = bad(one("").replace(r#""thickness":1"#, r#""thickness":0"#));
        assert!(e.contains("thickness") && e.starts_with("recipe: "), "{e}");
        let e = bad(one(r#","scale":9"#));
        assert!(e.contains("scale") && e.contains('9'), "{e}");
        assert!(bad(one(r#","scale":2.5"#)).contains("scale"));
        assert!(bad(one("").replace(r#""voximesh_recipe":1"#, r#""voximesh_recipe":2"#)).contains("voximesh_recipe"));
        let e = bad(one("").replace(r#"{"name":"p""#, r#"{"name":"q","rest":true,"recipe":"slab","thickness":1},{"name":"p""#));
        assert!(e.contains("rest"), "{e}");
        let e = bad(one("").replace(r#""thickness":1"#, r#""thickness":1,"spine":1"#));
        assert!(e.contains("unknown key spine"), "{e}");
        assert!(bad(one(r#","bogus":1"#)).contains("unknown key bogus"));
        assert!(bad(one(r#","band":0"#)).contains("band"));
        assert!(bad(one(r#","floor_deg":90"#)).contains("floor_deg"));
        assert!(bad(one(r#","smooth":1"#)).contains("smooth must be true or false"));
        assert!(!parse_recipe(&one(r#","smooth":false"#)).unwrap().smooth);
        assert!(bad(one("").replace(r#""thickness":1"#, r#""thickness":129"#)).contains("129"));
        let deep = parse_recipe(&one("").replace(r#""thickness":1"#, r#""thickness":83.2"#)).unwrap();
        assert_eq!(deep.parts[0].shape, Shape::Slab { thickness: 83.2 });
        assert!(bad(one(r#","outline_dark":256"#)).contains("outline_dark 256"));
        assert!(bad(one(r#","outline_dark":1.5"#)).contains("outline_dark"));
        assert!(bad(one(r#","merge":766"#)).contains("merge 766"));
        let r = parse_recipe(&one(r#","outline_dark":41,"merge":50"#)).unwrap();
        assert_eq!((r.outline_dark, r.merge), (41, 50));
        assert!(!r.texture);
        assert!(parse_recipe(&one(r#","texture":true"#)).unwrap().texture);
        assert!(!parse_recipe(&one(r#","texture":false"#)).unwrap().texture);
        assert!(bad(one(r#","texture":1"#)).contains("texture must be true or false"));
        assert_eq!(r.soften, 0.0);
        assert_eq!(parse_recipe(&one(r#","soften":8"#)).unwrap().soften, 8.0);
        assert!(bad(one(r#","soften":17"#)).contains("soften 17"));
        let e = bad(one("").replace(r#""recipe":"slab","thickness":1"#, r#""recipe":"crate","cells":17"#));
        assert!(e.contains("cells 17"), "{e}");
    }

    #[test]
    fn part_errors_name_the_part() {
        let bad = |s: String| parse_recipe(&s).unwrap_err();
        let two = |second: &str| {
            format!(r#"{{"voximesh_recipe":1,"parts":[{{"name":"blade","recipe":"slab","thickness":1}},{second}]}}"#)
        };
        let e = bad(two(r#"{"name":"guard","rest":true,"recipe":"slab","thiknes":1}"#));
        assert_eq!(e, "recipe: part guard: unknown key thiknes");
        let e = bad(two(r#"{"name":"guard","rest":true,"recipe":"slab","thickness":0}"#));
        assert_eq!(e, "recipe: part guard: thickness 0 is outside (0, 128]");
        let e = bad(two(r#"{"name":"guard","rest":true,"recipe":"slab"}"#));
        assert_eq!(e, "recipe: part guard needs thickness");
        let e = bad(two(r#"{"name":"guard","rest":true}"#));
        assert_eq!(e, "recipe: part guard needs a recipe key");
        let e = bad(two(r#"{"name":"guard","rest":true,"recipe":"slab","thickness":1,"shift":70}"#));
        assert!(e.starts_with("recipe: part guard: shift 70"), "{e}");
        let e = bad(two(r#"{"name":"guard","rest":"yes","recipe":"slab","thickness":1}"#));
        assert_eq!(e, "recipe: part guard: rest must be true or false");
        // a part without a name cannot be named
        assert_eq!(bad(two(r#"{"rest":true,"recipe":"slab","thickness":1}"#)), "recipe: a part needs a name");
    }

    #[test]
    fn recipe_with_bom() {
        let r = parse_recipe(&format!("\u{feff}{}", one(""))).unwrap();
        assert_eq!(r.parts[0].name, "p");
        // only one leading mark is dropped; a mark elsewhere is still an error
        assert!(parse_recipe(&format!("\u{feff}\u{feff}{}", one(""))).is_err());
    }

    #[test]
    fn assign_rules() {
        let (r_, g_, b_, c_) = ([255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [0, 0, 0, 0]);
        let s = Sprite { w: 4, h: 2, px: vec![r_, r_, g_, c_, b_, r_, g_, c_] };
        let m = region_map(&s, Outline::Keep).unwrap();
        let mk = |parts: &str| {
            parse_recipe(&format!(r#"{{"voximesh_recipe":1,"parts":[{parts}]}}"#)).unwrap()
        };
        let p = |name: &str, extra: &str| {
            format!(r#"{{"name":"{name}","recipe":"slab","thickness":1,{extra}}}"#)
        };
        let ok = mk(&format!(
            "{},{},{}",
            p("a", r#""regions":[1]"#),
            p("b", r#""colours":["00FF00"]"#),
            p("c", r#""rest":true"#)
        ));
        assert_eq!(assign(&ok, &m).unwrap(), vec![1, 2, 3]);
        let dup = mk(&format!("{},{},{}", p("a", r#""regions":[1]"#), p("b", r#""regions":[1]"#), p("c", r#""rest":true"#)));
        assert!(assign(&dup, &m).unwrap_err().contains("region 1"));
        let none = mk(&format!("{},{}", p("a", r#""regions":[1]"#), p("b", r#""colours":["00ff00"]"#)));
        let e = assign(&none, &m).unwrap_err();
        assert!(e.contains("region 3 (0000ff, 1 px) is in no part"), "{e}");
        let twice = mk(&format!("{},{},{}", p("a", r#""colours":["ff0000"]"#), p("b", r#""colours":["ff0000"]"#), p("c", r#""rest":true"#)));
        assert!(assign(&twice, &m).unwrap_err().contains("region 1"));
        let big = mk(&format!("{},{}", p("a", r#""regions":[9]"#), p("c", r#""rest":true"#)));
        assert!(assign(&big, &m).unwrap_err().contains("region 9"));
        let empty = mk(&format!("{},{}", p("a", r#""regions":[1,2,3]"#), p("c", r#""rest":true"#)));
        assert!(assign(&empty, &m).unwrap_err().contains("part c has no pixels"));
    }

    #[test]
    fn drop_rules() {
        let (r_, g_, b_, c_) = ([255, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255], [0, 0, 0, 0]);
        let s = Sprite { w: 4, h: 2, px: vec![r_, r_, g_, c_, b_, r_, g_, c_] };
        let m = region_map(&s, Outline::Keep).unwrap();
        let mk = |extra: &str, parts: &str| {
            parse_recipe(&format!(r#"{{"voximesh_recipe":1{extra},"parts":[{parts}]}}"#))
        };
        let rest = r#"{"name":"c","recipe":"slab","thickness":1,"rest":true}"#;
        assert_eq!(mk("", rest).unwrap().drop, Vec::<u16>::new());
        // dropped regions get 0; colours and rest pass over them
        let green = r#"{"name":"a","recipe":"slab","thickness":1,"colours":["00ff00"]}"#;
        let r = mk(r#","drop":[3]"#, &format!("{green},{rest}")).unwrap();
        assert_eq!(assign(&r, &m).unwrap(), vec![2, 1, 0]);
        // a dropped region whose colour a part lists is passed over too
        let blue = r#"{"name":"b","recipe":"slab","thickness":1,"colours":["0000ff","00ff00"]}"#;
        let r = mk(r#","drop":[3]"#, &format!("{blue},{rest}")).unwrap();
        assert_eq!(assign(&r, &m).unwrap(), vec![2, 1, 0]);
        // a dropped region that no part names otherwise is not "in no part"
        let r = mk(r#","drop":[3]"#, r#"{"name":"a","recipe":"slab","thickness":1,"regions":[1,2]}"#).unwrap();
        assert_eq!(assign(&r, &m).unwrap(), vec![1, 1, 0]);
        // unknown id
        let r = mk(r#","drop":[9]"#, rest).unwrap();
        assert_eq!(assign(&r, &m).unwrap_err(), "recipe: drop names region 9 but the sprite has 3 regions");
        // an id that is also in a part
        let named = r#"{"name":"a","recipe":"slab","thickness":1,"regions":[2]}"#;
        let r = mk(r#","drop":[2]"#, &format!("{named},{rest}")).unwrap();
        assert_eq!(assign(&r, &m).unwrap_err(), "recipe: region 2 is in drop and in part a");
        // parse errors: twice, range, not a list
        assert_eq!(mk(r#","drop":[2,2]"#, rest).unwrap_err(), "recipe: drop names region 2 twice");
        assert!(mk(r#","drop":[0]"#, rest).unwrap_err().contains("drop 0 is outside"));
        assert_eq!(mk(r#","drop":2"#, rest).unwrap_err(), "recipe: drop must be a list");
    }
}
