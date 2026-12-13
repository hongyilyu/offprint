fn main() {
    println!("cargo::rerun-if-changed=database/migrations");
    println!("cargo::rerun-if-changed=database/schema");

    // `embed!` refuses a missing directory, and a Rust-only checkout hasn't run `npm run build` yet. The server
    // then answers /app with a message saying so...
    for directory in ["dist/reader", "dist/shell"] {
        std::fs::create_dir_all(directory).expect("dist/ can be created for the web reader's build");
        println!("cargo::rerun-if-changed={directory}");
    }
}
