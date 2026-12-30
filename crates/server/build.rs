fn main() {
    // The compiler does not notice changes of the texts by itself.
    println!("cargo:rerun-if-changed=../../locales");
    // Without the files it would build, and show the names of the texts instead.
    assert!(std::path::Path::new("../../locales/en.json").exists());
}
