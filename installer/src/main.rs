#![windows_subsystem = "windows"]

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, IDYES, MB_ICONERROR, MB_ICONINFORMATION, MB_ICONQUESTION, MB_YESNO,
};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn msg_box(title: &str, text: &str, flags: u32) -> i32 {
    let t = wide(title);
    let m = wide(text);
    unsafe { MessageBoxW(std::ptr::null_mut(), m.as_ptr(), t.as_ptr(), flags) }
}

fn install_dir() -> PathBuf {
    let local = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".into());
    PathBuf::from(local).join("Programs").join("Parrot")
}

fn perform_install() -> Result<PathBuf, String> {
    let dir = install_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("Error creando carpeta: {e}"))?;

    let exe_path = dir.join("Parrot.exe");
    let dll_path = dir.join("WebView2Loader.dll");
    let ico_path = dir.join("parrot.ico");

    let exe_bytes = include_bytes!("../../target/release/parrot_desktop.exe");
    let dll_bytes = include_bytes!("../../assets/WebView2Loader.dll");
    let ico_bytes = include_bytes!("../../assets/parrot.ico");

    fs::write(&exe_path, exe_bytes).map_err(|e| format!("Error escribiendo Parrot.exe: {e}"))?;
    fs::write(&dll_path, dll_bytes).map_err(|e| format!("Error escribiendo WebView2Loader.dll: {e}"))?;
    fs::write(&ico_path, ico_bytes).map_err(|e| format!("Error escribiendo icono: {e}"))?;

    let exe_str = exe_path.to_string_lossy().replace('\'', "''");
    let ico_str = ico_path.to_string_lossy().replace('\'', "''");

    let ps = format!(
        "$ws = New-Object -ComObject WScript.Shell; \
         $desk = [Environment]::GetFolderPath('Desktop'); \
         $s1 = $ws.CreateShortcut(\"$desk\\Parrot.lnk\"); $s1.TargetPath = '{exe_str}'; $s1.WorkingDirectory = '{}'; $s1.IconLocation = '{ico_str}'; $s1.Save(); \
         $start = [Environment]::GetFolderPath('Programs'); \
         $s2 = $ws.CreateShortcut(\"$start\\Parrot.lnk\"); $s2.TargetPath = '{exe_str}'; $s2.WorkingDirectory = '{}'; $s2.IconLocation = '{ico_str}'; $s2.Save();",
        dir.to_string_lossy().replace('\'', "''"),
        dir.to_string_lossy().replace('\'', "''")
    );
    let _ = Command::new("powershell")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps])
        .output();

    let _ = Command::new("reg").args(["add", r"HKCU\Software\Classes\ParrotHTML\shell\open\command", "/ve", "/d", &format!("\"{}\" \"%1\"", exe_path.display()), "/f"]).output();
    let _ = Command::new("reg").args(["add", r"HKCU\Software\Clients\StartMenuInternet\Parrot\Capabilities\URLAssociations", "/v", "https", "/d", "ParrotHTML", "/f"]).output();
    let _ = Command::new("reg").args(["add", r"HKCU\Software\Clients\StartMenuInternet\Parrot\Capabilities\URLAssociations", "/v", "http", "/d", "ParrotHTML", "/f"]).output();
    let _ = Command::new("reg").args(["add", r"HKCU\Software\RegisteredApplications", "/v", "Parrot", "/d", r"Software\Clients\StartMenuInternet\Parrot\Capabilities", "/f"]).output();
    let _ = Command::new("reg").args(["add", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\ParrotBrowser", "/v", "DisplayName", "/d", "Parrot Browser", "/f"]).output();
    let _ = Command::new("reg").args(["add", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\ParrotBrowser", "/v", "DisplayVersion", "/d", "1.0.1", "/f"]).output();
    let _ = Command::new("reg").args(["add", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\ParrotBrowser", "/v", "DisplayIcon", "/d", &ico_path.to_string_lossy(), "/f"]).output();

    Ok(exe_path)
}

fn main() {
    let ans = msg_box(
        "Instalador de Parrot Browser",
        "¿Deseas instalar Parrot Browser en tu PC?\n\nIncluye AdDock, descargador de YouTube/Música, gestor de contraseñas, Microsoft Rewards y soporte para extensiones Chrome/Edge.",
        MB_YESNO | MB_ICONQUESTION,
    );
    if ans != IDYES {
        return;
    }

    match perform_install() {
        Ok(exe_path) => {
            let launch = msg_box(
                "Parrot Browser instalado",
                &format!(
                    "Parrot Browser se instaló correctamente en:\n{}\n\n¿Deseas abrir Parrot ahora?",
                    exe_path.display()
                ),
                MB_YESNO | MB_ICONINFORMATION,
            );
            if launch == IDYES {
                let _ = Command::new(exe_path).spawn();
            }
        }
        Err(e) => {
            msg_box("Error de instalación", &e, MB_ICONERROR);
        }
    }
}
