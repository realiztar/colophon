fn main() {
    // English in the sources, Spanish from lang/es: Slint treats "en" as the
    // untranslated language.
    let config = slint_build::CompilerConfiguration::new()
        .with_style("material".into())
        .with_bundled_translations("lang")
        .with_default_translation_context(slint_build::DefaultTranslationContext::None);
    slint_build::compile_with_config("ui/app.slint", config).expect("the Slint UI compiles");
    println!("cargo:rerun-if-env-changed=COLOPHON_BUILD");
}
