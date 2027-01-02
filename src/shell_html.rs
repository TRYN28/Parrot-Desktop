pub fn build_shell_html(_logo_b64: &str, _addock_icon_b64: &str, _sari_logo_b64: &str) -> String {
    let template = include_str!("../assets/shell.html");
    // Serve cached binary icons via http://parrot.localhost/{logo,addock,sari}.png instead of
    // duplicating 23 copies of 325 KB base64 strings (~7.5 MB saved in shell_wv DOM & V8 heap!).
    template
        .replace("data:image/png;base64,__PARROT_LOGO_B64__", "/logo.png")
        .replace("data:image/png;base64,__ADDOCK_ICON_B64__", "/addock.png")
        .replace("data:image/png;base64,__SARI_LOGO_B64__", "/sari.png")
        .replace("__PARROT_LOGO_B64__", "")
        .replace("__ADDOCK_ICON_B64__", "")
        .replace("__SARI_LOGO_B64__", "")
}
