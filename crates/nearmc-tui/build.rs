//! The icon and version details in the Windows exe.

fn main() {
    println!("cargo:rerun-if-changed=../../packaging/icons/nearmc.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut resource = winresource::WindowsResource::new();
    resource.set_icon("../../packaging/icons/nearmc.ico");
    // Without a resource compiler (some cross builds) the exe just has no icon.
    if let Err(err) = resource.compile() {
        println!("cargo:warning=the exe gets no icon: {err}");
    }
}
