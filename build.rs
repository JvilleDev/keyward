fn main() {
    println!("cargo:rerun-if-changed=assets/windows");
    #[cfg(windows)]
    embed_resource::compile("assets/windows/keyward.rc", embed_resource::NONE)
        .manifest_optional()
        .expect("No se pudo incrustar el icono");
}
