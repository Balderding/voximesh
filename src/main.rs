mod check;
mod grid;
mod mesh;
mod vox;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version") {
        println!("voximesh {}", env!("CARGO_PKG_VERSION"));
    }
}
