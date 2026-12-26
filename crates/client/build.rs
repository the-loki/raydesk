fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo:rerun-if-changed=src/codec/av.c");
        cc::Build::new()
            .file("src/codec/av.c")
            .compile("raydesk_video");
        for name in ["avcodec", "avutil", "swscale"] {
            println!("cargo:rustc-link-lib={name}");
        }
    }
}
