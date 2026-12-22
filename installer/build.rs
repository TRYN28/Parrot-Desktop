fn main() {
    println!("cargo:rerun-if-changed=../assets/parrot.ico");
    println!("cargo:rerun-if-changed=../assets/parrot_logo.png");
    println!("cargo:rerun-if-changed=../assets/installer_hero.jpg");
    println!("cargo:rerun-if-changed=ui/installer.html");
    println!("cargo:rerun-if-changed=payload.zip");

    let ico = std::path::Path::new("../assets/parrot.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") && ico.exists() {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../assets/parrot.ico");
        res.set("ProductName", "Parrot Browser Setup");
        res.set("FileDescription", "Instalador oficial de Parrot Browser para Windows");
        res.set("CompanyName", "Parrot");
        res.set_manifest(r#"<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0"><trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges><requestedExecutionLevel level="asInvoker" uiAccess="false"/></requestedPrivileges></security></trustInfo></assembly>"#);
        let _ = res.compile();
    }
}
