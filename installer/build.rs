fn main() {
    let ico = std::path::Path::new("../assets/parrot.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") && ico.exists() {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../assets/parrot.ico");
        res.set("ProductName", "Parrot Browser Installer");
        res.set("FileDescription", "Instalador oficial de Parrot Browser para Windows");
        let _ = res.compile();
    }
}
