fn main() {
    // The compiler does not notice changes of the texts by itself.
    println!("cargo:rerun-if-changed=../../locales");
}
