fn main() {
    // The schema dump and the migrations are embedded in the binary (see `src/app.rs`).
    println!("cargo::rerun-if-changed=database/schema");
    println!("cargo::rerun-if-changed=database/migrations");
}
