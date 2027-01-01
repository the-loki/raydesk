fn main() {
    // The compiler does not notice changes of the texts by itself.
    println!("cargo:rerun-if-changed=../../locales");
    println!("cargo:rustc-check-cfg=cfg(ffmpeg)");
    println!("cargo:rustc-check-cfg=cfg(direct_nvenc)");
    println!("cargo:rustc-check-cfg=cfg(nvdec)");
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
    let ffmpeg = linux && !cfg!(feature = "portable-h264");
    if ffmpeg {
        println!("cargo:rustc-cfg=ffmpeg");
        println!("cargo:rerun-if-changed=src/codec/av.c");
        cc::Build::new()
            .file("src/codec/av.c")
            .compile("raydesk_video");
        for name in ["avcodec", "avutil", "swscale", "va"] {
            println!("cargo:rustc-link-lib={name}");
        }
    }
    if let Some(path) = std::env::var_os("RAYDESK_NVENC_INCLUDE") {
        let path = std::path::PathBuf::from(path);
        println!("cargo:rerun-if-changed={}", path.display());
        println!("cargo:rerun-if-changed=src/codec/nvidia.h");
        let mut driver = cc::Build::new();
        driver.include(&path);
        if !ffmpeg {
            println!("cargo:rustc-cfg=direct_nvenc");
            println!("cargo:rerun-if-changed=src/codec/nvenc.c");
            driver.file("src/codec/nvenc.c");
        }
        if path.join("dynlink_nvcuvid.h").exists() {
            println!("cargo:rustc-cfg=nvdec");
            println!("cargo:rerun-if-changed=src/codec/nvdec.c");
            driver.file("src/codec/nvdec.c");
        } else if ffmpeg {
            return;
        }
        driver.compile("raydesk_nvidia");
        if linux {
            println!("cargo:rustc-link-lib=dl");
        }
    }
}
