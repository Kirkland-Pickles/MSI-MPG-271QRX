fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=assets/tray.ico");
    println!("cargo:rerun-if-changed=assets/tray-light.ico");
    let version = env!("CARGO_PKG_VERSION");
    let numbers = version.replace('.', ",");
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::write(
        out.join("app-version.h"),
        format!("#define VERSION_NUMBERS {numbers},0\n#define VERSION_STRING \"{version}\"\n"),
    )
    .unwrap();
    embed_resource::compile("app.rc", embed_resource::NONE)
        .manifest_required()
        .unwrap();
}
