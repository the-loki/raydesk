fn main() {
    println!("cargo:rustc-check-cfg=cfg(ffmpeg)");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo:rerun-if-changed=src/platform/portal/pipewire.c");
        let pw = pkg_config::Config::new()
            .atleast_version("0.3.30")
            .probe("libpipewire-0.3")
            .expect("PipeWire development files");
        cc::Build::new()
            .includes(pw.include_paths)
            .file("src/platform/portal/pipewire.c")
            .compile("raydesk_pipewire");
        if cfg!(feature = "portable-h264") {
            return;
        }
        println!("cargo:rustc-cfg=ffmpeg");
        println!("cargo:rerun-if-changed=src/codec/av.c");
        cc::Build::new()
            .file("src/codec/av.c")
            .compile("raydesk_video");
        for name in ["avcodec", "avutil", "swscale"] {
            println!("cargo:rustc-link-lib={name}");
        }
    }
}
