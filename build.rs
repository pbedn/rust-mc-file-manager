const APP_NAME: &str = "Rust MC File Manager";
const ICON: &str = "assets/app-icon.ico";

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=Cargo.toml");
    println!("cargo:rerun-if-changed={ICON}");
    println!("cargo:rustc-env=APP_DISPLAY_NAME={APP_NAME}");

    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        winresource::WindowsResource::new()
            .set_icon(ICON)
            .set("ProductName", APP_NAME)
            .set("FileDescription", APP_NAME)
            .compile()
            .expect("failed to embed Windows icon and version information");
    }
}
