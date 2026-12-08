fn main() {
    // The PHP app's schema dump builds the test databases (see `src/app.rs`).
    println!("cargo::rerun-if-changed=../database/schema");
}
