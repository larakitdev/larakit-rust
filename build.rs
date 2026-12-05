fn main() {
    println!("cargo::rerun-if-changed=migrations");
    // Integration fixtures are available in the repository and excluded from the published crate.
    // Cargo treats a declared but missing input as dirty on every build.
    let test_migrations = "tests/testapp/migrations";
    if std::path::Path::new(test_migrations).is_dir() {
        println!("cargo::rerun-if-changed={test_migrations}");
    }
}
