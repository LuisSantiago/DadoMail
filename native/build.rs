fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent".into());
    slint_build::compile_with_config("ui/main.slint", config).expect("compile DadoMail UI");
    println!("cargo:rerun-if-changed=ui/main.slint");
    println!("cargo:rerun-if-changed=ui/editor.slint");
    println!("cargo:rerun-if-changed=ui/theme.slint");
    println!("cargo:rerun-if-changed=ui/suite.slint");
    println!("cargo:rerun-if-changed=ui/icons");
    println!("cargo:rerun-if-env-changed=DADO_FEEDBACK_APP_ID");
}
