fn main() {
    println!("cargo::rerun-if-changed=tests/testapp/migrations");
    println!("cargo::rerun-if-changed=assets");
    println!("cargo::rerun-if-changed=migrations");
}
