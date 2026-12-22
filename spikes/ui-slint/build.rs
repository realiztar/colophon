fn main() {
    // English in the sources, Spanish from lang/es: Slint treats "en" as the
    // untranslated language.
    let config = slint_build::CompilerConfiguration::new()
        .with_style("material".into())
        .with_bundled_translations("lang")
        .with_default_translation_context(slint_build::DefaultTranslationContext::None);
    slint_build::compile_with_config("ui/app.slint", config).expect("the Slint UI compiles");
    println!("cargo:rerun-if-env-changed=COLOPHON_CONNECT_URL");
    println!("cargo:rerun-if-env-changed=COLOPHON_BUILD");
    println!("cargo:rerun-if-env-changed=COLOPHON_VERSION");

    // Colophon's icon on the program, for Explorer, the taskbar and the
    // shortcuts Setup.exe makes.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let icon = "../../assets/icon/colophon.ico";
        println!("cargo:rerun-if-changed={icon}");
        let mut res = winresource::WindowsResource::new();
        res.set_icon(icon).set("FileDescription", "Colophon").set("ProductName", "Colophon");
        if let Ok(version) = std::env::var("COLOPHON_VERSION") {
            res.set("ProductVersion", &version);
        }
        res.compile().expect("the program's icon");
    }
}
