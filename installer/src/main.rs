#![windows_subsystem = "windows"]

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::{Icon, WindowBuilder};
use wry::WebViewBuilder;

enum InstEvent {
    DoInstall,
    LaunchAndExit,
}

fn base64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((bytes.len() + 2) / 3 * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let t = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((t >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((t >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((t >> 6) & 0x3F) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(t & 0x3F) as usize] as char } else { '=' });
    }
    out
}

fn install_dir() -> PathBuf {
    let local = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".into());
    PathBuf::from(local).join("Programs").join("Parrot")
}

fn perform_install() -> Result<PathBuf, String> {
    let dir = install_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("Error creando carpeta: {e}"))?;
    let exe_path = dir.join("Parrot.exe");
    let ico_path = dir.join("parrot.ico");

    let exe_bytes = include_bytes!("../../target/release/parrot_desktop.exe");
    let ico_bytes = include_bytes!("../../assets/parrot.ico");
    fs::write(&exe_path, exe_bytes).map_err(|e| format!("Error escribiendo Parrot.exe: {e}"))?;
    fs::write(&ico_path, ico_bytes).map_err(|e| format!("Error escribiendo icono: {e}"))?;

    let exe_str = exe_path.to_string_lossy().replace('\'', "''");
    let ico_str = ico_path.to_string_lossy().replace('\'', "''");

    // Create Desktop & Start Menu shortcuts + Register default browser capability
    let ps = format!(
        "$ws = New-Object -ComObject WScript.Shell; \
         $desk = [Environment]::GetFolderPath('Desktop'); \
         $s1 = $ws.CreateShortcut(\"$desk\\Parrot.lnk\"); $s1.TargetPath = '{exe_str}'; $s1.IconLocation = '{ico_str}'; $s1.Save(); \
         $start = [Environment]::GetFolderPath('Programs'); \
         $s2 = $ws.CreateShortcut(\"$start\\Parrot.lnk\"); $s2.TargetPath = '{exe_str}'; $s2.IconLocation = '{ico_str}'; $s2.Save();"
    );
    let _ = Command::new("powershell").args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &ps]).output();

    // Register ParrotHTML & Default Browser capabilities in HKCU
    let _ = Command::new("reg").args(["add", r"HKCU\Software\Classes\ParrotHTML\shell\open\command", "/ve", "/d", &format!("\"{}\" \"%1\"", exe_path.display()), "/f"]).output();
    let _ = Command::new("reg").args(["add", r"HKCU\Software\Clients\StartMenuInternet\Parrot\Capabilities\URLAssociations", "/v", "https", "/d", "ParrotHTML", "/f"]).output();
    let _ = Command::new("reg").args(["add", r"HKCU\Software\Clients\StartMenuInternet\Parrot\Capabilities\URLAssociations", "/v", "http", "/d", "ParrotHTML", "/f"]).output();
    let _ = Command::new("reg").args(["add", r"HKCU\Software\RegisteredApplications", "/v", "Parrot", "/d", r"Software\Clients\StartMenuInternet\Parrot\Capabilities", "/f"]).output();
    let _ = Command::new("reg").args(["add", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\ParrotBrowser", "/v", "DisplayName", "/d", "Parrot Browser", "/f"]).output();
    let _ = Command::new("reg").args(["add", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\ParrotBrowser", "/v", "DisplayVersion", "/d", "1.0.0", "/f"]).output();
    let _ = Command::new("reg").args(["add", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\ParrotBrowser", "/v", "DisplayIcon", "/d", &ico_path.to_string_lossy(), "/f"]).output();

    Ok(exe_path)
}

fn load_icon() -> Option<Icon> {
    let img = image::load_from_memory(include_bytes!("../../assets/parrot_logo.png")).ok()?.into_rgba8();
    let (w, h) = img.dimensions();
    Icon::from_rgba(img.into_raw(), w, h).ok()
}

fn main() {
    let event_loop = EventLoopBuilder::<InstEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let mut wb = WindowBuilder::new()
        .with_title("Instalador de Parrot Browser")
        .with_inner_size(LogicalSize::new(480.0, 360.0))
        .with_resizable(false);
    if let Some(ic) = load_icon() {
        wb = wb.with_window_icon(Some(ic));
    }
    let window = wb.build(&event_loop).unwrap();

    let logo = base64_encode(include_bytes!("../../assets/parrot_logo.png"));
    let html = format!(
        r#"<!DOCTYPE html><html lang="es"><head><meta charset="UTF-8"><style>
        *{{box-sizing:border-box;margin:0;padding:0;font-family:-apple-system,BlinkMacSystemFont,"Segoe UI",sans-serif;}}
        body{{background:#F7F6F3;color:#232524;height:100vh;display:flex;flex-direction:column;justify-content:space-between;padding:28px;}}
        .head{{display:flex;align-items:center;gap:14px;}}
        .head img{{width:54px;height:54px;border-radius:14px;background:#fff;padding:6px;}}
        h1{{font-size:20px;font-weight:700;}} p{{font-size:13px;color:#616462;margin-top:4px;line-height:1.5;}}
        .card{{background:#FFFFFF;border-radius:16px;padding:16px;font-size:12.5px;color:#616462;}}
        .btn{{width:100%;padding:13px;border:none;border-radius:14px;background:#C43E37;color:#FAF9F7;font-size:14px;font-weight:600;cursor:pointer;}}
        .btn:disabled{{opacity:.6;}}
        </style></head><body>
        <div class="head"><img src="data:image/png;base64,{logo}"/><div><h1>Parrot Browser</h1><p>Navegador hecho en Rust para Windows</p></div></div>
        <div class="card" id="statusCard">Incluye bloqueador AdDock, descarga de música/video de YouTube hasta 2K+, gestor de contraseñas, Microsoft Rewards y extensiones Chrome/Edge.</div>
        <button class="btn" id="mainBtn" onclick="window.ipc.postMessage('install')">Instalar Parrot en este PC</button>
        <script>
          window.onInstalled = function(ok, msg){{
            const b = document.getElementById('mainBtn');
            const c = document.getElementById('statusCard');
            if(ok){{
              c.textContent = 'Instalado correctamente en ' + msg;
              b.textContent = 'Abrir Parrot';
              b.disabled = false;
              b.onclick = function(){{ window.ipc.postMessage('launch'); }};
            }} else {{
              c.textContent = msg; b.disabled = false;
            }}
          }};
        </script></body></html>"#
    );

    let p_ipc = proxy.clone();
    let wv = WebViewBuilder::new()
        .with_html(html)
        .with_ipc_handler(move |req| {
            match req.body().as_str() {
                "install" => { let _ = p_ipc.send_event(InstEvent::DoInstall); }
                "launch" => { let _ = p_ipc.send_event(InstEvent::LaunchAndExit); }
                _ => {}
            }
        })
        .build(&window)
        .unwrap();

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent { event: WindowEvent::CloseRequested, .. } => *control_flow = ControlFlow::Exit,
            Event::UserEvent(InstEvent::DoInstall) => {
                match perform_install() {
                    Ok(p) => {
                        let esc = p.to_string_lossy().replace('\\', "\\\\");
                        let _ = wv.evaluate_script(&format!("window.onInstalled(true, '{esc}')"));
                    }
                    Err(e) => {
                        let esc = e.replace('\'', "");
                        let _ = wv.evaluate_script(&format!("window.onInstalled(false, '{esc}')"));
                    }
                }
            }
            Event::UserEvent(InstEvent::LaunchAndExit) => {
                let exe = install_dir().join("Parrot.exe");
                let _ = Command::new(exe).spawn();
                *control_flow = ControlFlow::Exit;
            }
            _ => {}
        }
    });
}
