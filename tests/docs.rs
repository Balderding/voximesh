//! The README documents every command line option and recipe key, and none that does not exist.
//! The option and key names are read from the source text, so a new one fails here until it is documented.

const MAIN: &str = include_str!("../src/main.rs");
const RECIPE: &str = include_str!("../src/recipe.rs");
const README: &str = include_str!("../README.md");

/// Every string literal of `src` that satisfies `keep`, in order, without repeats.
fn literals(src: &str, keep: impl Fn(&str) -> bool) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for (i, part) in src.split('"').enumerate() {
        if i % 2 == 1 && keep(part) && !out.iter().any(|o| o == part) {
            out.push(part.to_string());
        }
    }
    out
}

fn is_option(s: &str) -> bool {
    let name = s.trim_start_matches('-');
    s.starts_with('-') && s.len() - name.len() <= 2 && !name.is_empty() && name.bytes().all(|b| b.is_ascii_alphabetic() || b == b'-')
}

/// The string literals between `const <name>` and the closing `];`.
fn key_list(name: &str) -> Vec<String> {
    let at = RECIPE.find(&format!("const {name}")).unwrap_or_else(|| panic!("no {name} in recipe.rs"));
    let body = &RECIPE[at..];
    let body = &body[body.find('=').unwrap()..body.find("];").unwrap()];
    literals(body, |_| true)
}

/// First cells (without backticks and aliases) of the table rows under the heading `## ... <title>`.
fn table_keys(title: &str) -> Vec<String> {
    let at = README.find(title).unwrap_or_else(|| panic!("no heading {title} in the README"));
    let mut out = vec![];
    for l in README[at..].lines().skip(1) {
        if l.starts_with('#') {
            break;
        }
        if let Some(cell) = l.strip_prefix("| `") {
            out.extend(cell.split('`').next().map(|s| s.to_string()));
        }
    }
    out
}

#[test]
fn readme_lists_every_option() {
    let opts = literals(MAIN, is_option);
    assert!(opts.iter().any(|o| o == "--batch") && opts.iter().any(|o| o == "-o"), "{opts:?}");
    let rows: Vec<&str> = README.lines().filter(|l| l.starts_with("| `-")).collect();
    for o in &opts {
        assert!(rows.iter().any(|r| r.split('|').nth(1).unwrap().split('`').any(|w| w.split(' ').next() == Some(o))), "option {o} is not in the README option table");
    }
    // and the table names no option the program does not know
    for r in rows {
        for w in r.split('|').nth(1).unwrap().split('`').filter(|w| w.starts_with('-')) {
            let name = w.split(' ').next().unwrap();
            assert!(opts.iter().any(|o| o == name), "the README documents {name}, which main.rs does not know");
        }
    }
    // the usage block in the README is the program's usage text
    let usage = MAIN.split("const USAGE: &str = \"").nth(1).unwrap().split("\";").next().unwrap();
    for line in usage.split("\\n") {
        let line = line.trim().trim_start_matches("usage: ");
        assert!(README.contains(line), "usage line missing from the README: {line}");
    }
}

#[test]
fn readme_lists_every_recipe_key() {
    let (top, part) = (key_list("TOP_KEYS"), key_list("PART_KEYS"));
    assert!(top.len() >= 14 && part.len() >= 6, "{top:?} {part:?}");
    let (doc_top, mut doc_part) = (table_keys("### Top-level keys"), table_keys("### Part keys"));
    // the part section holds two tables: the keys, then the shapes
    let mut shapes: Vec<String> = doc_part.split_off(part.len().min(doc_part.len()));
    shapes.retain(|s| s != "recipe"); // the shape table's header cell
    let sorted = |v: &[String]| {
        let mut v = v.to_vec();
        v.sort();
        v
    };
    assert_eq!(sorted(&doc_top), sorted(&top), "README top-level key table vs TOP_KEYS");
    assert_eq!(sorted(&doc_part), sorted(&part), "README part key table vs PART_KEYS");
    // shapes and their numbers: every match arm `"slab" => &["thickness"]` of recipe.rs is in the shape table
    let arms = &RECIPE[RECIPE.find("let shape_keys").unwrap()..];
    let arms = &arms[..arms.find("        o =>").expect("the catch-all arm `o =>` of shape_keys")];
    let shape_rows: Vec<&str> = README.lines().filter(|l| l.starts_with("| `") && shapes.iter().any(|s| l.starts_with(&format!("| `{s}`")))).collect();
    let mut seen = 0;
    for arm in arms.lines().filter(|l| l.contains("=>") && l.contains('"')) {
        let (names, keys) = arm.split_once("=>").unwrap();
        let names = literals(names, |_| true);
        let row = shape_rows.iter().find(|r| r.starts_with(&format!("| `{}`", names[0]))).unwrap_or_else(|| panic!("shape {} is not in the README", names[0]));
        for n in names.iter().chain(&literals(keys, |_| true)) {
            assert!(row.contains(&format!("`{n}`")), "{n} is missing from the README row of shape {}", names[0]);
        }
        seen += 1;
    }
    assert_eq!(seen, shape_rows.len(), "the README shape table has a row recipe.rs does not know: {shape_rows:?}");
    assert!(seen >= 7);
}
