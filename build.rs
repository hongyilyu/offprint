fn main() {
    println!("cargo::rerun-if-changed=database/migrations");
    println!("cargo::rerun-if-changed=database/schema");

    // `embed!` refuses a missing directory, and a Rust-only checkout hasn't run `npm run build` yet. The server
    // then fails every reader page with a message saying so, which only a development build may ship...
    for directory in ["dist/reader", "dist/shell"] {
        std::fs::create_dir_all(directory).expect("dist/ can be created for the web reader's build");
        println!("cargo::rerun-if-changed={directory}");
    }
    let release = std::env::var("PROFILE").is_ok_and(|profile| profile == "release");
    if release && !std::path::Path::new("dist/shell/index.html").is_file() {
        println!("cargo::error=the web reader isn't built: run `npm ci && npm run build` before a release build");
    }
}
