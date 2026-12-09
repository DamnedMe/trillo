fn main() {
    slint_build::compile_with_config(
        "ui/call.slint",
        slint_build::CompilerConfiguration::new().with_style("fluent".into()),
    )
    .expect("the .slint files must compile");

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
