// Embeds the icon and version information into the Windows exe.
fn main() {
    println!("cargo:rerun-if-changed=assets/filecells.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/filecells.ico");
    res.set("ProductName", "FileCells");
    res.set("FileDescription", "FileCells disk usage analyzer");
    // Without a resource compiler (rc.exe / windres) the exe still builds,
    // just without an icon.
    if let Err(e) = res.compile() {
        println!("cargo:warning=icon not embedded: {e}");
    }
}
