//! Rebuilds the server when the web build changes.

fn main() {
    let web_build = "../../web/dist";
    // Cargo reruns this script on every build while a watched path is missing. An empty directory
    // avoids that on a clone where the web app was never built.
    std::fs::create_dir_all(web_build).expect("web/dist can be created");
    println!("cargo::rerun-if-changed={web_build}");
}
