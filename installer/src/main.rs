#![windows_subsystem = "windows"]

use serde::Deserialize;
use std::fs;
use std::io::{Cursor, Read, Write};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::platform::windows::WindowExtWindows;
use tao::window::WindowBuilder;
use wry::WebViewBuilder;

const CREATE_NO_WINDOW: u32 = 0x08000000;
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

static LOGO_PNG: &[u8] = include_bytes!("../../assets/parrot_logo.png");
static HERO_JPG: &[u8] = include_bytes!("../../assets/installer_hero.jpg");
static UI_HTML: &str = include_str!("../ui/installer.html");

#[derive(Debug)]
enum UserEvent {
    JsEval(String),
    Ipc(String),
}

#[derive(Debug, Deserialize)]
struct InstallOpts {
    install_dir: String,
    desktop_shortcut: bool,
    start_menu_shortcut: bool,
}

fn default_install_dir() -> String {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| "C:\\Users\\Public".to_string());
    PathBuf::from(base)
        .join("Programs")
        .join("Parrot")
        .to_string_lossy()
        .to_string()
}

fn perform_install<F>(opts: &InstallOpts, mut on_progress: F) -> Result<String, String>
where
    F: FnMut(u32, &str),
{
    on_progress(4, "Preparando entorno de instalación...");

    // Stop running Parrot instances cleanly if updating (both legacy Parrot.exe and parrot_desktop.exe)
    let _ = Command::new("taskkill")
        .args(["/F", "/IM", "parrot_desktop.exe"])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    let _ = Command::new("taskkill")
        .args(["/F", "/IM", "Parrot.exe"])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    std::thread::sleep(std::time::Duration::from_millis(220));

    let dest = PathBuf::from(opts.install_dir.trim());
    fs::create_dir_all(&dest).map_err(|e| format!("No se pudo crear la carpeta destino: {e}"))?;

    on_progress(10, "Abriendo paquete de Parrot Browser...");
    let zip_path = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("payload.zip")))
        .unwrap_or_else(|| PathBuf::from("payload.zip"));
    let zip_file = fs::File::open(&zip_path)
        .map_err(|e| format!("No se encontró el paquete de instalación: {e}"))?;
    let mut archive = zip::ZipArchive::new(zip_file)
        .map_err(|e| format!("El paquete de instalación está dañado: {e}"))?;

    let total = archive.len().max(1);
    for i in 0..archive.len() {
        let mut file = archive
            .by_index(i)
            .map_err(|e| format!("Error leyendo archivo #{i}: {e}"))?;
        let rel = match file.enclosed_name() {
            Some(p) => p.to_path_buf(),
            None => continue,
        };
        let out_path = dest.join(&rel);
        let pct = 12 + ((i as u32 + 1) * 74 / total as u32);
        let label = format!("Extrayendo {}...", rel.display());
        on_progress(pct.min(86), &label);

        if file.is_dir() {
            fs::create_dir_all(&out_path)
                .map_err(|e| format!("Error creando directorio {}: {e}", rel.display()))?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| format!("Error creando subcarpeta: {e}"))?;
            }
            let mut out_file = fs::File::create(&out_path)
                .map_err(|e| format!("No se pudo escribir {}: {e}", rel.display()))?;
            let mut buf = [0u8; 65536];
            loop {
                let n = file
                    .read(&mut buf)
                    .map_err(|e| format!("Error extrayendo {}: {e}", rel.display()))?;
                if n == 0 {
                    break;
                }
                out_file
                    .write_all(&buf[..n])
                    .map_err(|e| format!("Error escribiendo {}: {e}", rel.display()))?;
            }
        }
    }

    let exe_path = dest.join("parrot_desktop.exe");
    let ico_path = dest.join("assets").join("parrot.ico");
    let ico_str = if ico_path.exists() {
        ico_path.to_string_lossy().to_string()
    } else {
        exe_path.to_string_lossy().to_string()
    };

    on_progress(90, "Creando accesos directos de Windows...");
    create_shortcuts(
        &exe_path,
        &ico_str,
        opts.desktop_shortcut,
        opts.start_menu_shortcut,
    );

    on_progress(95, "Registrando Parrot Browser en Windows...");
    register_windows_entries(&dest, &exe_path, &ico_str);

    on_progress(100, "¡Parrot Browser instalado correctamente!");
    Ok(exe_path.to_string_lossy().to_string())
}

fn ps_escape(s: &str) -> String {
    s.replace('\'', "''")
}

fn create_shortcuts(exe: &Path, ico: &str, desktop: bool, start_menu: bool) {
    let exe_s = ps_escape(&exe.to_string_lossy());
    let work_s = ps_escape(&exe.parent().unwrap_or(Path::new(".")).to_string_lossy());
    let ico_s = ps_escape(ico);
    let mut script = String::from("$ws = New-Object -ComObject WScript.Shell;\n");
    if desktop {
        script.push_str(&format!(
            "$lnk = $ws.CreateShortcut(([Environment]::GetFolderPath('Desktop')) + '\\Parrot.lnk');\n\
             $lnk.TargetPath = '{exe_s}'; $lnk.WorkingDirectory = '{work_s}'; $lnk.IconLocation = '{ico_s}'; $lnk.Description = 'Parrot Browser'; $lnk.Save();\n"
        ));
    }
    if start_menu {
        script.push_str(&format!(
            "$smDir = ([Environment]::GetFolderPath('Programs')) + '\\Parrot';\n\
             New-Item -ItemType Directory -Force -Path $smDir | Out-Null;\n\
             $lnk2 = $ws.CreateShortcut($smDir + '\\Parrot.lnk');\n\
             $lnk2.TargetPath = '{exe_s}'; $lnk2.WorkingDirectory = '{work_s}'; $lnk2.IconLocation = '{ico_s}'; $lnk2.Description = 'Parrot Browser'; $lnk2.Save();\n"
        ));
    }
    let _ = Command::new("powershell")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
}

fn register_windows_entries(dest: &Path, exe: &Path, ico: &str) {
    let dest_s = ps_escape(&dest.to_string_lossy());
    let exe_s = ps_escape(&exe.to_string_lossy());
    let ico_s = ps_escape(ico);
    let uninst_cmd = format!(
        "powershell -NoProfile -WindowStyle Hidden -Command \"Stop-Process -Name parrot_desktop -Force -ErrorAction SilentlyContinue; Remove-Item -Recurse -Force '{dest_s}' -ErrorAction SilentlyContinue; Remove-Item -Force ([Environment]::GetFolderPath('Desktop') + '\\Parrot.lnk') -ErrorAction SilentlyContinue; Remove-Item -Recurse -Force ([Environment]::GetFolderPath('Programs') + '\\Parrot') -ErrorAction SilentlyContinue; Remove-Item -Recurse -Force 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\ParrotBrowser' -ErrorAction SilentlyContinue\""
    );
    let uninst_s = ps_escape(&uninst_cmd);
    let script = format!(
        "$uKey = 'HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\ParrotBrowser';\n\
         New-Item -Path $uKey -Force | Out-Null;\n\
         Set-ItemProperty -Path $uKey -Name 'DisplayName' -Value 'Parrot Browser';\n\
         Set-ItemProperty -Path $uKey -Name 'DisplayVersion' -Value '{APP_VERSION}';\n\
         Set-ItemProperty -Path $uKey -Name 'Publisher' -Value 'Parrot';\n\
         Set-ItemProperty -Path $uKey -Name 'InstallLocation' -Value '{dest_s}';\n\
         Set-ItemProperty -Path $uKey -Name 'DisplayIcon' -Value '{ico_s}';\n\
         Set-ItemProperty -Path $uKey -Name 'UninstallString' -Value '{uninst_s}';\n\
         Set-ItemProperty -Path $uKey -Name 'NoModify' -Type DWord -Value 1;\n\
         Set-ItemProperty -Path $uKey -Name 'NoRepair' -Type DWord -Value 1;\n\
         $cap = 'HKCU:\\Software\\Clients\\StartMenuInternet\\Parrot\\Capabilities';\n\
         New-Item -Path ($cap + '\\URLAssociations') -Force | Out-Null;\n\
         New-Item -Path 'HKCU:\\Software\\Clients\\StartMenuInternet\\Parrot\\shell\\open\\command' -Force | Out-Null;\n\
         Set-ItemProperty -Path $cap -Name 'ApplicationName' -Value 'Parrot Browser';\n\
         Set-ItemProperty -Path $cap -Name 'ApplicationDescription' -Value 'Navegador web rapido con motor Rust';\n\
         Set-ItemProperty -Path ($cap + '\\URLAssociations') -Name 'http' -Value 'ParrotHTML';\n\
         Set-ItemProperty -Path ($cap + '\\URLAssociations') -Name 'https' -Value 'ParrotHTML';\n\
         Set-ItemProperty -Path 'HKCU:\\Software\\Clients\\StartMenuInternet\\Parrot\\shell\\open\\command' -Name '(default)' -Value '\"{exe_s}\"';\n\
         New-Item -Path 'HKCU:\\Software\\Classes\\ParrotHTML\\shell\\open\\command' -Force | Out-Null;\n\
         Set-ItemProperty -Path 'HKCU:\\Software\\Classes\\ParrotHTML\\shell\\open\\command' -Name '(default)' -Value '\"{exe_s}\" \"%1\"';\n\
         New-Item -Path 'HKCU:\\Software\\RegisteredApplications' -Force | Out-Null;\n\
         Set-ItemProperty -Path 'HKCU:\\Software\\RegisteredApplications' -Name 'Parrot' -Value 'Software\\Clients\\StartMenuInternet\\Parrot\\Capabilities';"
    );
    let _ = Command::new("powershell")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
}

fn apply_windows_rounded_corners(hwnd: isize) {
    unsafe {
        // DWMWA_WINDOW_CORNER_PREFERENCE = 33, DWMWCP_ROUND = 2
        let pref: u32 = 2;
        let _ = windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(
            hwnd as windows_sys::Win32::Foundation::HWND,
            33,
            &pref as *const u32 as *const std::ffi::c_void,
            std::mem::size_of::<u32>() as u32,
        );
    }
}

fn main() {
    // Support silent auto-updates from Parrot Desktop
    let args: Vec<String> = std::env::args().collect();
    let silent = args.iter().any(|a| {
        let l = a.to_lowercase();
        l == "/silent" || l == "/verysilent" || l == "--silent"
    });
    if silent {
        let opts = InstallOpts {
            install_dir: default_install_dir(),
            desktop_shortcut: true,
            start_menu_shortcut: true,
        };
        if let Ok(exe) = perform_install(&opts, |_, _| {}) {
            let _ = Command::new(exe).spawn();
        }
        return;
    }

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let window = WindowBuilder::new()
        .with_title("Instalador de Parrot Browser")
        .with_inner_size(LogicalSize::new(920.0, 560.0))
        .with_resizable(false)
        .with_decorations(false)
        .build(&event_loop)
        .expect("Failed to create installer window");

    // Center on primary monitor
    if let Some(mon) = window.current_monitor() {
        let ms = mon.size();
        let ws = window.outer_size();
        let x = (ms.width as i32 - ws.width as i32) / 2;
        let y = (ms.height as i32 - ws.height as i32) / 2;
        window.set_outer_position(tao::dpi::PhysicalPosition::new(x.max(0), y.max(0)));
    }
    apply_windows_rounded_corners(window.hwnd());

    let def_dir_json = serde_json::to_string(&default_install_dir()).unwrap_or_else(|_| "\"\"".into());

    let html = UI_HTML
        .replace("__APP_VERSION__", APP_VERSION)
        .replace("__DEFAULT_DIR_JSON__", &def_dir_json);

    let mut web_context = wry::WebContext::new(Some(std::env::temp_dir().join("ParrotSetupWV2")));
    let html_bytes = html.into_bytes();
    let ipc_proxy = proxy.clone();
    let webview = WebViewBuilder::with_web_context(&mut web_context)
        .with_custom_protocol("parrotsetup".into(), move |_id, request| {
            let path = request.uri().path();
            let (mime, body): (&str, Vec<u8>) = match path {
                "/logo.png" => ("image/png", LOGO_PNG.to_vec()),
                "/hero.jpg" => ("image/jpeg", HERO_JPG.to_vec()),
                _ => ("text/html; charset=utf-8", html_bytes.clone()),
            };
            wry::http::Response::builder()
                .status(200)
                .header("Content-Type", mime)
                .body(std::borrow::Cow::Owned(body))
                .unwrap()
        })
        .with_url("http://parrotsetup.localhost/")
        .with_background_color((16, 18, 21, 255))
        .with_ipc_handler(move |req| {
            let _ = ipc_proxy.send_event(UserEvent::Ipc(req.body().to_string()));
        })
        .build(&window)
        .expect("Failed to initialize WebView2 installer UI");

    window.set_visible(true);

    let mut installed_exe: Option<String> = None;

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                *control_flow = ControlFlow::Exit;
            }
            Event::UserEvent(UserEvent::JsEval(js)) => {
                let _ = webview.evaluate_script(&js);
            }
            Event::UserEvent(UserEvent::Ipc(raw)) => {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
                    let cmd = v["cmd"].as_str().unwrap_or("");
                    match cmd {
                        "drag" => {
                            let _ = window.drag_window();
                        }
                        "minimize" => {
                            window.set_minimized(true);
                        }
                        "close" => {
                            *control_flow = ControlFlow::Exit;
                        }
                        "pick_dir" => {
                            if let Some(dir) = rfd::FileDialog::new()
                                .set_title("Elegir carpeta de instalación de Parrot")
                                .pick_folder()
                            {
                                let path_str = dir.join("Parrot").to_string_lossy().to_string();
                                let js = format!(
                                    "window.__onDirPicked && window.__onDirPicked({});",
                                    serde_json::to_string(&path_str).unwrap_or_default()
                                );
                                let _ = webview.evaluate_script(&js);
                            }
                        }
                        "start_install" => {
                            let opts = InstallOpts {
                                install_dir: v["install_dir"]
                                    .as_str()
                                    .map(|s| s.to_string())
                                    .filter(|s| !s.trim().is_empty())
                                    .unwrap_or_else(default_install_dir),
                                desktop_shortcut: v["desktop_shortcut"].as_bool().unwrap_or(true),
                                start_menu_shortcut: v["start_menu_shortcut"].as_bool().unwrap_or(true),
                            };
                            let p = proxy.clone();
                            std::thread::spawn(move || {
                                let res = perform_install(&opts, |pct, msg| {
                                    let js = format!(
                                        "window.__onProgress && window.__onProgress({pct}, {});",
                                        serde_json::to_string(msg).unwrap_or_default()
                                    );
                                    let _ = p.send_event(UserEvent::JsEval(js));
                                });
                                match res {
                                    Ok(exe) => {
                                        let js = format!(
                                            "window.__onInstallDone && window.__onInstallDone({});",
                                            serde_json::to_string(&exe).unwrap_or_default()
                                        );
                                        let _ = p.send_event(UserEvent::JsEval(js));
                                    }
                                    Err(err) => {
                                        let js = format!(
                                            "window.__onInstallError && window.__onInstallError({});",
                                            serde_json::to_string(&err).unwrap_or_default()
                                        );
                                        let _ = p.send_event(UserEvent::JsEval(js));
                                    }
                                }
                            });
                        }
                        "set_installed_exe" => {
                            if let Some(s) = v["exe"].as_str() {
                                installed_exe = Some(s.to_string());
                            }
                        }
                        "launch_and_exit" => {
                            let target = v["exe"]
                                .as_str()
                                .map(|s| s.to_string())
                                .or_else(|| installed_exe.clone())
                                .unwrap_or_else(|| {
                                    PathBuf::from(default_install_dir())
                                        .join("parrot_desktop.exe")
                                        .to_string_lossy()
                                        .to_string()
                                });
                            let _ = Command::new(target).spawn();
                            *control_flow = ControlFlow::Exit;
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    });
}
