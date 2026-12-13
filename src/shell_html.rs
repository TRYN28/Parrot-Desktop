pub fn build_shell_html(logo_b64: &str, addock_icon_b64: &str) -> String {
    let template = include_str!("../assets/shell.html");
    template
        .replace("__PARROT_LOGO_B64__", logo_b64)
        .replace("__ADDOCK_ICON_B64__", addock_icon_b64)
}
