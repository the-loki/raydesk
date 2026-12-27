fn main() {
    println!("cargo:rustc-check-cfg=cfg(ffmpeg)");
    println!("cargo:rustc-check-cfg=cfg(direct_nvenc)");
    println!("cargo:rerun-if-env-changed=RAYDESK_NVENC_INCLUDE");
    let linux = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux");
    if linux {
        println!("cargo:rerun-if-changed=src/platform/portal/pipewire.c");
        let pw = pkg_config::Config::new()
            .atleast_version("0.3.30")
            .probe("libpipewire-0.3")
            .expect("PipeWire development files");
        cc::Build::new()
            .includes(pw.include_paths)
            .file("src/platform/portal/pipewire.c")
            .compile("raydesk_pipewire");
    }
    if linux && !cfg!(feature = "portable-h264") {
        println!("cargo:rustc-cfg=ffmpeg");
        println!("cargo:rerun-if-changed=src/codec/av.c");
        cc::Build::new()
            .file("src/codec/av.c")
            .compile("raydesk_video");
        for name in ["avcodec", "avutil", "swscale"] {
            println!("cargo:rustc-link-lib={name}");
        }
    } else if let Some(path) = std::env::var_os("RAYDESK_NVENC_INCLUDE") {
        let path = std::path::PathBuf::from(path);
        println!("cargo:rustc-cfg=direct_nvenc");
        println!(
            "cargo:rerun-if-changed={}",
            path.join("nvEncodeAPI.h").display()
        );
        println!("cargo:rerun-if-changed=src/codec/nvenc.c");
        cc::Build::new()
            .file("src/codec/nvenc.c")
            .include(path)
            .compile("raydesk_nvenc");
        if linux {
            println!("cargo:rustc-link-lib=dl");
        }
    }
}
