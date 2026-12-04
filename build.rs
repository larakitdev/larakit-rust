fn main() {
    println!("cargo::rerun-if-changed=examples/demo/migrations");
    println!("cargo::rerun-if-changed=assets");
    println!("cargo::rerun-if-changed=migrations");
}
