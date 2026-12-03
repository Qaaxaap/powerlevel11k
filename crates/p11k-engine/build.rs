fn main() {
    // `static_loader!` is a proc macro: it regenerates the embedded catalogue when the crate is
    // recompiled, but editing an existing `.ftl` is already tracked by the macro's include. A new
    // locale file needs this trigger, or the build keeps the old catalogue until a clean.
    println!("cargo:rerun-if-changed=locales");
    println!("cargo:rerun-if-changed=templates");
}
