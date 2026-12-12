#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    if let Err(err) = pipfit::run() {
        eprintln!("PipFit fatal error: {err:#}");
        std::process::exit(1);
    }
}
