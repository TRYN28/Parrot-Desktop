#![windows_subsystem = "windows"]

use std::fs;
use std::process::Command;

static INSTALLER_EXE: &[u8] = include_bytes!("../../installer/target/release/parrot_installer.exe");
static WEBVIEW2_DLL: &[u8] = include_bytes!("../../assets/WebView2Loader.dll");
static PAYLOAD_ZIP: &[u8] = include_bytes!("../../installer/payload.zip");

fn main() {
    let dir = std::env::temp_dir().join(format!("ParrotSetup_{}", std::process::id()));
    let _ = fs::create_dir_all(&dir);
    let dll_path = dir.join("WebView2Loader.dll");
    let exe_path = dir.join("parrot_installer.exe");
    let zip_path = dir.join("payload.zip");

    if fs::write(&dll_path, WEBVIEW2_DLL).is_err()
        || fs::write(&exe_path, INSTALLER_EXE).is_err()
        || fs::write(&zip_path, PAYLOAD_ZIP).is_err()
    {
        return;
    }

    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Ok(mut child) = Command::new(&exe_path).args(&args).current_dir(&dir).spawn() {
        let _ = child.wait();
    }
    let _ = fs::remove_dir_all(&dir);
}
