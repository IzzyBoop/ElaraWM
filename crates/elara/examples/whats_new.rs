//! Draws the "What's New" window into a PNG file, without putting anything on screen.
//!
//! ```sh
//! cargo run -p elara --example whats_new -- out.png          # light
//! cargo run -p elara --example whats_new -- out.png --dark   # dark
//! ```

#[cfg(target_os = "macos")]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(path) = args.iter().find(|arg| !arg.starts_with("--")) else {
        eprintln!("usage: whats_new <out.png> [--dark]");
        return;
    };
    let dark = args.iter().any(|arg| arg == "--dark");
    let whats_new = elara::ui::changelog::whats_new();
    let png = elara_macos::render_whats_new(&whats_new, dark).expect("the window can be drawn");
    std::fs::write(path, png).expect("could not write the file");
    println!("wrote {path}");
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("only macOS is supported");
}
