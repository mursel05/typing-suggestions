fn main() {
    println!("cargo:rerun-if-changed=app.rc");
    println!("cargo:rerun-if-changed=app.manifest");
    println!("cargo:rerun-if-changed=../../assets/icon/tsg.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") || !cfg!(windows) {
        return;
    }
    let version = |name: &str| std::env::var(name).expect("cargo sets the package version");
    let macros = [
        format!("VERSION_MAJOR={}", version("CARGO_PKG_VERSION_MAJOR")),
        format!("VERSION_MINOR={}", version("CARGO_PKG_VERSION_MINOR")),
        format!("VERSION_PATCH={}", version("CARGO_PKG_VERSION_PATCH")),
        format!("VERSION_TEXT=\"{}\"", version("CARGO_PKG_VERSION")),
    ];
    embed_resource::compile("app.rc", &macros)
        .manifest_optional()
        .expect("failed to compile the app resources");
}
