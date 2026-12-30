fn main() {
    // `static_loader!` regenerates the embedded locale catalog on recompilation; a newly added
    // locale file needs this trigger or the crate keeps the old catalog until a clean build.
    println!("cargo:rerun-if-changed=locales");
}
