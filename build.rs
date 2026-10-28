//! Windows: embed the app icon in the .exe, so Explorer, shortcuts and pins show it.

fn main() {
    println!("cargo:rerun-if-changed=assets/icons/roomy.ico");
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/icons/roomy.ico");
        res.compile().expect("embedding the Windows icon");
    }
}
