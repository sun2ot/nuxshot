fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=ui/App.tsx");
    println!("cargo:rerun-if-changed=ui/Preview.tsx");
    #[cfg(target_os = "linux")]
    build_linux_ui()?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn build_linux_ui() -> Result<(), Box<dyn std::error::Error>> {
    let sets = vec![
        nsh_base::registry_of([
            nsh_base::parts::core as nsh_base::parts::Part,
            nsh_base::parts::fields,
        ])
        .into(),
    ];
    let out =
        std::path::PathBuf::from(std::env::var_os("OUT_DIR").ok_or("OUT_DIR is not set by Cargo")?);
    for name in ["App", "Preview"] {
        let path = format!("ui/{name}.tsx");
        let bundle = nsh_bundler::bundle(&nsh_bundler::BundleOptions {
            entry: std::path::PathBuf::from(&path),
            minify: false,
            split: false,
            ui_sets: sets.clone(),
            ..Default::default()
        })?;
        std::fs::write(out.join(format!("{name}.js")), bundle.code)?;
    }
    for soname in [
        "libgtk4-layer-shell.so.0",
        "libgtk-4.so.1",
        "libgio-2.0.so.0",
        "libgobject-2.0.so.0",
        "libglib-2.0.so.0",
        "libcairo.so.2",
        "libX11.so.6",
        "libZXing.so.3",
    ] {
        println!("cargo:rustc-link-lib=dylib:+verbatim={soname}");
    }
    Ok(())
}
