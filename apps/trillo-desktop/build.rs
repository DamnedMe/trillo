fn main() {
    slint_build::compile_with_config(
        "ui/call.slint",
        slint_build::CompilerConfiguration::new().with_style("fluent".into()),
    )
    .expect("the .slint files must compile");

    // Skia (the renderer) and libwebrtc (LiveKit) each bundle libjpeg-turbo.
    // On Linux both copies export the same constant table
    // `jpeg_natural_order` (the standard JPEG zig-zag order, identical in
    // every libjpeg), so the linker sees it twice. Keeping the first copy is
    // safe; MSVC on Windows does not hit this.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        println!("cargo:rustc-link-arg-bins=-Wl,--allow-multiple-definition");
    }

    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set("ProductName", "Trillo");
        res.set("FileDescription", "Trillo");
        if std::path::Path::new("assets/trillo.ico").exists() {
            res.set_icon("assets/trillo.ico");
        }
        res.compile().expect("Windows resources");
    }
}
