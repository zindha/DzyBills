fn main() {
    if std::env::var_os("CARGO_CFG_WINDOWS").is_some() {
        // Unoptimized Slint layouts for the GST page exceed MSVC's 1 MiB stack.
        if cfg!(debug_assertions) && std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc")
        {
            println!("cargo:rustc-link-arg-bins=/STACK:8388608");
        }
        println!("cargo:rerun-if-changed=ui/icons/dzybills.ico");
        winresource::WindowsResource::new()
            .set_icon("ui/icons/dzybills.ico")
            .compile()
            .expect("failed to embed the DzyBills Windows icon");
    }

    slint_build::compile_with_config(
        "ui/main.slint",
        slint_build::CompilerConfiguration::new().with_style("fluent".into()),
    )
    .expect("failed to compile Slint UI");
}
