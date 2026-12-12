mod check;
mod flat;
mod grid;
mod mesh;
mod out_glb;
mod out_obj;
mod vox;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version") {
        println!("voximesh {}", env!("CARGO_PKG_VERSION"));
    }
}
