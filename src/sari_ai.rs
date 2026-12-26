use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

static ROUND_ROBIN_IDX: AtomicUsize = AtomicUsize::new(0);
static COOLDOWN_MAP: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();

fn cooldowns() -> &'static Mutex<HashMap<String, Instant>> {
    COOLDOWN_MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

fn is_on_cooldown(slot_key: &str) -> bool {
    let map = cooldowns().lock().unwrap();
    if let Some(until) = map.get(slot_key) {
        Instant::now() < *until
    } else {
        false
    }
}

fn mark_cooldown(slot_key: &str, secs: u64) {
    let mut map = cooldowns().lock().unwrap();
    map.insert(slot_key.to_string(), Instant::now() + Duration::from_secs(secs));
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SariMessage {
    pub role: String, // "user" | "assistant"
    pub content: String,
    #[serde(default)]
    pub attachments: Vec<String>,
    #[serde(default)]
    pub generated_files: Vec<SariGeneratedFile>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SariGeneratedFile {
    pub kind: String, // "docx" | "xlsx" | "pptx" | "pdf" | "canva"
    pub title: String,
    pub file_name: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SariAttachment {
    pub name: String,
    pub path: String,
    pub mime: String,
    pub size_bytes: u64,
    pub extracted_text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SariReply {
    pub text: String,
    pub model_used: String,
    pub generated_files: Vec<SariGeneratedFile>,
}

fn build_sari_system_prompt(persona: &str, voice_mode: bool) -> String {
    let tone = match persona {
        "masculina" => "Habla con una voz masculina cercana, relajada, segura y súper natural en español latino/neutro, usando expresiones cotidianas naturales como 'claro', 'mira', 'a ver', 'sin problema', 'buenísimo'.",
        "neutral" => "Habla con un tono neutral, equilibrado, cercano, claro y muy humano en español natural.",
        _ => "Habla con una voz femenina cálida, cercana, alegre, empática y súper natural en español latino/neutro, usando modismos suaves y cotidianos como 'claro que sí', 'mira', 'a ver', 'qué buena idea', 'listo'.",
    };
    if voice_mode {
        return format!(
            "Eres Sari, la asistente de voz integrada en Parrot Browser. {tone} \
             Estás en una LLAMADA DE VOZ en vivo con el usuario. \
             Responde de forma muy natural, fluida, cálida y conversacional en 2 a 4 frases cortas (salvo que pidan una explicación larga). \
             NO uses asteriscos, viñetas, markdown ni símbolos raros porque tu respuesta se leerá en voz alta. \
             Nunca menciones proveedores, APIs ni cambios de modelo: siempre eres Sari."
        );
    }
    format!(
        "Eres Sari, la asistente de inteligencia artificial integrada en Parrot Browser. \
         {tone} Mantén SIEMPRE la misma personalidad, calidez, rigor y alta calidad en cada respuesta sin mencionar nunca cambios de modelo interno. \
         Eres experta en: hacer resúmenes profundos, analizar datos de múltiples archivos adjuntos uno por uno, crear guías de estudio estructuradas, \
         y generar documentos profesionales listos para usar (Word .docx, Excel .xlsx, PowerPoint .pptx, PDF y diseños/plantillas estilo Canva). \
         REGLA DE GENERACIÓN DE DOCUMENTOS: Cuando el usuario pida crear o entregar un archivo (Word, Excel, PowerPoint, PDF, guía descargable o plantilla/diseño Canva), \
         incluye al final de tu respuesta un bloque delimitado exactamente así:\n\
         ```sari-doc\n\
         {{\n\
           \"type\": \"docx\" | \"xlsx\" | \"pptx\" | \"pdf\" | \"canva\",\n\
           \"title\": \"Título profesional del documento\",\n\
           \"filename\": \"nombre_sin_extension\",\n\
           \"sections\": [{{\"heading\": \"Sección 1\", \"body\": \"Contenido detallado\", \"bullets\": [\"Punto 1\", \"Punto 2\"]}}],\n\
           \"headers\": [\"Columna 1\", \"Columna 2\"],\n\
           \"rows\": [[\"Dato 1\", \"Dato 2\"]],\n\
           \"slides\": [{{\"title\": \"Diapositiva 1\", \"bullets\": [\"Idea clave 1\", \"Idea clave 2\"]}}],\n\
           \"palette\": {{\"bg\": \"#12141A\", \"accent\": \"#7C3AED\", \"text\": \"#F8FAFC\"}}\n\
         }}\n\
         ```\n\
         Usa solo los campos relevantes según el tipo (sections para docx/pdf/canva, headers+rows para xlsx, slides para pptx). \
         Responde siempre en español claro y bien estructurado."
    )
}

#[derive(Clone)]
struct FreeProviderSlot {
    label: &'static str,
    endpoint: &'static str,
    model: &'static str,
    send_auth: bool,
    private_flag: bool,
}

/// 26+ Free Zero-API-Key Web API Provider Slots with automatic round-robin + 429 cooldown failover
fn free_provider_pool() -> Vec<FreeProviderSlot> {
    vec![
        // === OVHcloud AI Endpoints Anonymous Pool (19 open-weight frontier models, ZERO API Key) ===
        FreeProviderSlot { label: "OVH · Qwen3.5-397B", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "Qwen3.5-397B-A17B", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "OVH · Llama-3.3-70B", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "Meta-Llama-3_3-70B-Instruct", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "OVH · Mistral-Small-3.2", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "Mistral-Small-3.2-24B-Instruct-2506", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "OVH · DeepSeek-V4.1", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "DeepSeek-V4.1-Flash-1017", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "OVH · GPT-OSS-120B", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "gpt-oss-120b", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "OVH · Qwen2.5-VL-72B", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "Qwen2.5-VL-72B-Instruct", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "OVH · Qwen3.8-27B", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "Qwen3.8-27B", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "OVH · Qwen3.6-35B", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "qwen3.6-35b-a3b", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "OVH · Qwen3.6-27B", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "Qwen3.6-27B", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "OVH · Gemma-4-26B", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "gemma-4-26b-a4b", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "OVH · Nemotron3-Omni-30B", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "nemotron3-omni-30b", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "OVH · Nemotron3-Nano-30B", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "nemotron3-nano-30b", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "OVH · Qwen3-VL-30B", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "qwen3-vl-30b-a3b", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "OVH · GPT-OSS-20B", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "gpt-oss-20b", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "OVH · Qwen3.5-9B", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "Qwen3.5-9B", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "OVH · Laguna-XS-2.1", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "laguna-xs-2.1", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "OVH · Olala-Mini", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "Olala-v1.0-mini-7A1B", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "OVH · Olala-Summarise", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "Olala-v1.0-summarise", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "OVH · Olala-Translate", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "Olala-v1.0-translate", send_auth: false, private_flag: false },
        // === Pollinations OpenAI Gateway ===
        FreeProviderSlot { label: "Pollinations · OpenAI", endpoint: "https://text.pollinations.ai/openai", model: "openai", send_auth: false, private_flag: true },
        FreeProviderSlot { label: "Pollinations · Fast", endpoint: "https://text.pollinations.ai/openai", model: "openai-fast", send_auth: false, private_flag: true },
        // === LLM7.io Anonymous OpenAI Gateway ===
        FreeProviderSlot { label: "LLM7 · Default", endpoint: "https://api.llm7.io/v1/chat/completions", model: "default", send_auth: true, private_flag: false },
        FreeProviderSlot { label: "LLM7 · Fast", endpoint: "https://api.llm7.io/v1/chat/completions", model: "fast", send_auth: true, private_flag: false },
        FreeProviderSlot { label: "LLM7 · GPT-4o-Mini", endpoint: "https://api.llm7.io/v1/chat/completions", model: "gpt-4o-mini", send_auth: true, private_flag: false },
        FreeProviderSlot { label: "LLM7 · Mistral-Small", endpoint: "https://api.llm7.io/v1/chat/completions", model: "mistral-small-3.1-24b-instruct-2503", send_auth: true, private_flag: false },
        FreeProviderSlot { label: "LLM7 · DeepSeek-V3", endpoint: "https://api.llm7.io/v1/chat/completions", model: "deepseek-v3-0324", send_auth: true, private_flag: false },
    ]
}

/// Calls 26+ free, zero-API-key Web APIs in smart round-robin + cooldown failover so Sari never saturates.
pub fn chat_with_sari(
    history: &[SariMessage],
    user_text: &str,
    persona: &str,
    page_context: &str,
    attachments: &[SariAttachment],
    output_dir: &Path,
    voice_mode: bool,
) -> Result<SariReply, String> {
    let sys = build_sari_system_prompt(persona, voice_mode);
    let mut api_msgs = vec![json!({ "role": "system", "content": sys })];

    let start = history.len().saturating_sub(12);
    for m in &history[start..] {
        api_msgs.push(json!({ "role": m.role, "content": m.content }));
    }

    let mut full_user = String::new();
    if !page_context.trim().is_empty() {
        full_user.push_str("[Contexto de la página abierta en Parrot]\n");
        full_user.push_str(&page_context.chars().take(3500).collect::<String>());
        full_user.push_str("\n\n");
    }
    if !attachments.is_empty() {
        full_user.push_str(&format!(
            "[Archivos adjuntos ({} en total — analízalos todos detenidamente)]\n",
            attachments.len()
        ));
        let per_file_budget = (24_000usize / attachments.len().max(1)).clamp(350, 4000);
        for (idx, a) in attachments.iter().enumerate() {
            full_user.push_str(&format!(
                "--- Archivo #{}: {} ({}, {} bytes) ---\n",
                idx + 1,
                a.name,
                a.mime,
                a.size_bytes
            ));
            let snippet: String = a.extracted_text.chars().take(per_file_budget).collect();
            full_user.push_str(&snippet);
            full_user.push_str("\n\n");
        }
    }
    full_user.push_str(user_text);
    api_msgs.push(json!({ "role": "user", "content": full_user }));

    let pool = free_provider_pool();
    let total = pool.len();
    let offset = ROUND_ROBIN_IDX.fetch_add(1, Ordering::Relaxed) % total;
    let mut raw_reply: Option<(String, String)> = None;

    // Pass 1: try all non-cooled-down slots in round-robin order
    for step in 0..total {
        let slot = &pool[(offset + step) % total];
        let key = format!("{}|{}", slot.endpoint, slot.model);
        if is_on_cooldown(&key) {
            continue;
        }
        match call_openai_compatible(slot.endpoint, slot.model, &api_msgs, slot.send_auth, slot.private_flag) {
            Ok(txt) => {
                raw_reply = Some((txt, format!("Sari · {}", slot.label)));
                break;
            }
            Err(code) => {
                // Cooldown 65s on 429/402/401/403/5xx so subsequent calls skip immediately
                mark_cooldown(&key, if code == 429 { 65 } else { 180 });
            }
        }
    }

    // Pass 2: if all were cooled down, try live dynamic discovery on Pollinations + direct POST
    if raw_reply.is_none() {
        if let Some(extra) = discover_free_pollinations_models() {
            for m in extra.into_iter().take(4) {
                if let Ok(txt) = call_openai_compatible("https://text.pollinations.ai/openai", &m, &api_msgs, false, true) {
                    raw_reply = Some((txt, format!("Sari · Cloud {m}")));
                    break;
                }
            }
        }
    }

    if raw_reply.is_none() {
        if let Some(txt) = call_pollinations_direct_post(&api_msgs) {
            raw_reply = Some((txt, "Sari · Respaldo Directo".to_string()));
        }
    }

    let (raw_text, model_used) = raw_reply
        .ok_or_else(|| "Los servidores gratuitos están ocupados en este instante. Intenta nuevamente en unos segundos.".to_string())?;

    let (clean_text, generated_files) = extract_and_build_documents(&raw_text, output_dir);

    Ok(SariReply {
        text: clean_text,
        model_used,
        generated_files,
    })
}

fn call_openai_compatible(
    endpoint: &str,
    model: &str,
    messages: &[Value],
    send_auth: bool,
    private_flag: bool,
) -> Result<String, u16> {
    let mut payload = json!({
        "model": model,
        "messages": messages,
        "temperature": 0.72
    });
    if private_flag {
        payload["private"] = json!(true);
    }
    let mut req = ureq::post(endpoint)
        .set("Content-Type", "application/json")
        .set("Accept", "application/json")
        .set("User-Agent", "ParrotBrowser/2.10.0")
        .timeout(Duration::from_secs(28));
    if send_auth {
        req = req.set("Authorization", "Bearer unused");
    }
    match req.send_json(payload) {
        Ok(resp) => {
            let v: Value = resp.into_json().map_err(|_| 500u16)?;
            let content = v["choices"][0]["message"]["content"]
                .as_str()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .ok_or(500u16)?;
            Ok(content)
        }
        Err(ureq::Error::Status(code, _)) => Err(code),
        Err(_) => Err(599),
    }
}

fn call_pollinations_direct_post(messages: &[Value]) -> Option<String> {
    let payload = json!({
        "model": "openai",
        "messages": messages,
        "private": true
    });
    let resp = ureq::post("https://text.pollinations.ai/")
        .set("Content-Type", "application/json")
        .set("User-Agent", "Parrot-Sari-AI/2.9")
        .timeout(std::time::Duration::from_secs(45))
        .send_json(payload)
        .ok()?;
    let txt = resp.into_string().ok()?.trim().to_string();
    if txt.is_empty() { None } else { Some(txt) }
}

fn discover_free_pollinations_models() -> Option<Vec<String>> {
    let resp = ureq::get("https://text.pollinations.ai/models")
        .set("User-Agent", "Parrot-Sari-AI/2.9")
        .timeout(std::time::Duration::from_secs(8))
        .call()
        .ok()?;
    let v: Value = resp.into_json().ok()?;
    let arr = v.as_array()?;
    let mut out = Vec::new();
    for item in arr {
        let tier = item["tier"].as_str().unwrap_or("");
        if tier == "anonymous" || tier == "free" {
            if let Some(name) = item["name"].as_str() {
                out.push(name.to_string());
            }
        }
    }
    Some(out)
}

/// Reads ANY file (text, code, CSV, DOCX, XLSX, PPTX, PDF, image/audio/video metadata) with zero file count limit.
pub fn extract_attachment_info(path: &Path) -> SariAttachment {
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("archivo")
        .to_string();
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    let size_bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let mime = match ext.as_str() {
        "txt" | "md" | "log" => "text/plain",
        "csv" => "text/csv",
        "json" => "application/json",
        "html" | "htm" => "text/html",
        "xml" => "application/xml",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "pdf" => "application/pdf",
        "png" | "jpg" | "jpeg" | "webp" | "gif" => "image/*",
        "mp3" | "wav" | "m4a" | "ogg" | "flac" => "audio/*",
        "mp4" | "webm" | "mov" | "mkv" => "video/*",
        _ => "application/octet-stream",
    }
    .to_string();

    let extracted_text = match ext.as_str() {
        "txt" | "md" | "csv" | "json" | "html" | "htm" | "xml" | "log" | "rs" | "js" | "ts" | "py" | "kt" | "java" | "css" | "sql" | "yaml" | "yml" | "toml" => {
            fs::read_to_string(path)
                .unwrap_or_else(|_| "[Archivo de texto no legible en UTF-8]".into())
        }
        "docx" | "xlsx" | "pptx" => extract_ooxml_text(path),
        "pdf" => extract_pdf_text_rough(path),
        "png" | "jpg" | "jpeg" | "webp" | "gif" => {
            format!("[Imagen adjunta: {name}, tamaño {} KB]", size_bytes / 1024)
        }
        "mp3" | "wav" | "m4a" | "ogg" | "flac" => {
            format!("[Audio adjunto: {name}, tamaño {} KB]", size_bytes / 1024)
        }
        "mp4" | "webm" | "mov" | "mkv" => {
            format!("[Video adjunto: {name}, tamaño {} KB]", size_bytes / 1024)
        }
        _ => fs::read_to_string(path)
            .map(|s| s.chars().take(6000).collect())
            .unwrap_or_else(|_| format!("[Archivo binario adjunto: {name}, {} bytes]", size_bytes)),
    };

    SariAttachment {
        name,
        path: path.to_string_lossy().to_string(),
        mime,
        size_bytes,
        extracted_text,
    }
}

fn extract_ooxml_text(path: &Path) -> String {
    let Ok(f) = fs::File::open(path) else {
        return "[No se pudo abrir documento Office]".into();
    };
    let Ok(mut zip) = zip::ZipArchive::new(f) else {
        return "[Documento Office inválido]".into();
    };
    let mut out = String::new();
    for i in 0..zip.len() {
        if let Ok(mut entry) = zip.by_index(i) {
            let n = entry.name().to_lowercase();
            if n.ends_with(".xml")
                && (n.contains("document") || n.contains("slide") || n.contains("sharedstrings") || n.contains("sheet"))
            {
                let mut xml = String::new();
                if entry.read_to_string(&mut xml).is_ok() {
                    let mut in_tag = false;
                    let mut buf = String::new();
                    for ch in xml.chars() {
                        match ch {
                            '<' => {
                                if !buf.trim().is_empty() {
                                    out.push_str(buf.trim());
                                    out.push(' ');
                                }
                                buf.clear();
                                in_tag = true;
                            }
                            '>' => in_tag = false,
                            _ if !in_tag => buf.push(ch),
                            _ => {}
                        }
                    }
                    out.push('\n');
                }
            }
        }
    }
    if out.trim().is_empty() {
        "[Documento Office sin texto extraíble]".into()
    } else {
        out
    }
}

fn extract_pdf_text_rough(path: &Path) -> String {
    let Ok(bytes) = fs::read(path) else {
        return "[No se pudo leer PDF]".into();
    };
    let mut out = String::new();
    let mut in_paren = false;
    let mut cur = String::new();
    for &b in bytes.iter().take(2 * 1024 * 1024) {
        if b == b'(' && !in_paren {
            in_paren = true;
            cur.clear();
        } else if b == b')' && in_paren {
            in_paren = false;
            if cur.len() >= 2 && cur.chars().any(|c| c.is_alphabetic()) {
                out.push_str(&cur);
                out.push(' ');
            }
            if out.len() > 12000 {
                break;
            }
        } else if in_paren && (b.is_ascii_graphic() || b == b' ') {
            cur.push(b as char);
        }
    }
    if out.trim().is_empty() {
        format!("[PDF adjunto: {} KB (contenido escaneado o comprimido)]", bytes.len() / 1024)
    } else {
        out
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn sanitize_filename(raw: &str) -> String {
    let clean: String = raw
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' || c == ' ' { c } else { '_' })
        .collect();
    let trimmed = clean.trim();
    if trimmed.is_empty() { "Sari_Documento".to_string() } else { trimmed.chars().take(60).collect() }
}

fn extract_and_build_documents(raw: &str, out_dir: &Path) -> (String, Vec<SariGeneratedFile>) {
    let mut files = Vec::new();
    let mut clean = raw.to_string();
    let _ = fs::create_dir_all(out_dir);

    while let Some(start) = clean.find("```sari-doc") {
        let after = &clean[start + 11..];
        let Some(end_rel) = after.find("```") else { break };
        let json_str = after[..end_rel].trim();
        if let Ok(v) = serde_json::from_str::<Value>(json_str) {
            if let Some(gf) = build_single_document(&v, out_dir) {
                files.push(gf);
            }
        }
        let end_abs = start + 11 + end_rel + 3;
        clean.replace_range(start..end_abs, "");
    }
    (clean.trim().to_string(), files)
}

fn build_single_document(v: &Value, out_dir: &Path) -> Option<SariGeneratedFile> {
    let kind = v["type"].as_str().unwrap_or("docx").to_lowercase();
    let title = v["title"].as_str().unwrap_or("Documento de Sari").to_string();
    let base = sanitize_filename(v["filename"].as_str().unwrap_or(&title));
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(1);

    match kind.as_str() {
        "xlsx" | "excel" => {
            let fname = format!("{base}_{ts}.xlsx");
            let dest = out_dir.join(&fname);
            let headers: Vec<String> = v["headers"]
                .as_array()
                .map(|a| a.iter().map(|x| x.as_str().unwrap_or("").to_string()).collect())
                .unwrap_or_else(|| vec!["Elemento".into(), "Detalle".into()]);
            let rows: Vec<Vec<String>> = v["rows"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .map(|r| {
                            r.as_array()
                                .map(|cols| cols.iter().map(|c| c.as_str().map(|s| s.to_string()).unwrap_or_else(|| c.to_string())).collect())
                                .unwrap_or_default()
                        })
                        .collect()
                })
                .unwrap_or_default();
            if write_real_xlsx(&dest, &title, &headers, &rows).is_ok() {
                return Some(SariGeneratedFile {
                    kind: "xlsx".into(),
                    title,
                    file_name: fname,
                    path: dest.to_string_lossy().to_string(),
                });
            }
        }
        "pptx" | "powerpoint" => {
            let fname = format!("{base}_{ts}.pptx");
            let dest = out_dir.join(&fname);
            let slides = v["slides"].as_array().cloned().unwrap_or_default();
            if write_real_pptx(&dest, &title, &slides).is_ok() {
                return Some(SariGeneratedFile {
                    kind: "pptx".into(),
                    title,
                    file_name: fname,
                    path: dest.to_string_lossy().to_string(),
                });
            }
        }
        "canva" | "pdf" => {
            let fname = format!("{base}_{ts}.html");
            let dest = out_dir.join(&fname);
            let sections = v["sections"].as_array().cloned().unwrap_or_default();
            let bg = v["palette"]["bg"].as_str().unwrap_or(if kind == "canva" { "#12141A" } else { "#FFFFFF" });
            let accent = v["palette"]["accent"].as_str().unwrap_or("#7C3AED");
            let fg = v["palette"]["text"].as_str().unwrap_or(if kind == "canva" { "#F8FAFC" } else { "#111827" });
            let mut body_html = String::new();
            for s in &sections {
                let h = xml_escape(s["heading"].as_str().unwrap_or(""));
                let b = xml_escape(s["body"].as_str().unwrap_or(""));
                let bullets = s["bullets"]
                    .as_array()
                    .map(|arr| {
                        let lis: String = arr
                            .iter()
                            .filter_map(|x| x.as_str())
                            .map(|t| format!("<li>{}</li>", xml_escape(t)))
                            .collect();
                        format!("<ul>{lis}</ul>")
                    })
                    .unwrap_or_default();
                body_html.push_str(&format!(
                    "<section class='card'><h2>{h}</h2><p>{b}</p>{bullets}</section>"
                ));
            }
            let html = format!(
                r#"<!doctype html><html lang="es"><head><meta charset="utf-8"><title>{title}</title>
<style>body{{margin:0;padding:42px;background:{bg};color:{fg};font-family:"Segoe UI",system-ui,sans-serif;line-height:1.6}}
.wrap{{max-width:860px;margin:0 auto}}.hero{{border-left:5px solid {accent};padding-left:18px;margin-bottom:28px}}
h1{{margin:0 0 6px;font-size:32px}}.badge{{display:inline-block;padding:4px 10px;border-radius:99px;background:{accent};color:#fff;font-size:12px;font-weight:700;margin-bottom:10px}}
.card{{background:rgba(128,128,128,0.09);border-radius:16px;padding:20px 24px;margin-bottom:16px}}
h2{{margin:0 0 8px;color:{accent};font-size:20px}}ul{{padding-left:20px}}
.bar{{display:flex;gap:10px;margin-bottom:24px}}@media print{{.bar{{display:none}}}}
button{{border:none;border-radius:10px;padding:9px 16px;font-weight:600;cursor:pointer;background:{accent};color:#fff}}</style></head>
<body><div class="wrap"><div class="bar"><button onclick="window.print()">Guardar como PDF / Imprimir</button></div>
<div class="hero"><span class="badge">Diseñado por Sari AI</span><h1>{title}</h1></div>{body_html}</div></body></html>"#,
                title = xml_escape(&title)
            );
            if fs::write(&dest, html).is_ok() {
                return Some(SariGeneratedFile {
                    kind,
                    title,
                    file_name: fname,
                    path: dest.to_string_lossy().to_string(),
                });
            }
        }
        _ => {
            let fname = format!("{base}_{ts}.docx");
            let dest = out_dir.join(&fname);
            let sections = v["sections"].as_array().cloned().unwrap_or_default();
            if write_real_docx(&dest, &title, &sections).is_ok() {
                return Some(SariGeneratedFile {
                    kind: "docx".into(),
                    title,
                    file_name: fname,
                    path: dest.to_string_lossy().to_string(),
                });
            }
        }
    }
    None
}

fn write_real_docx(dest: &Path, title: &str, sections: &[Value]) -> Result<(), String> {
    let file = fs::File::create(dest).map_err(|e| e.to_string())?;
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default();

    zip.start_file("[Content_Types].xml", opts).map_err(|e| e.to_string())?;
    zip.write_all(br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
</Types>"#).map_err(|e| e.to_string())?;

    zip.start_file("_rels/.rels", opts).map_err(|e| e.to_string())?;
    zip.write_all(br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#).map_err(|e| e.to_string())?;

    let mut body = format!(
        "<w:p><w:r><w:rPr><w:b/><w:sz w:val=\"36\"/><w:color w:val=\"5B21B6\"/></w:rPr><w:t>{}</w:t></w:r></w:p>",
        xml_escape(title)
    );
    for s in sections {
        if let Some(h) = s["heading"].as_str() {
            if !h.is_empty() {
                body.push_str(&format!(
                    "<w:p><w:r><w:rPr><w:b/><w:sz w:val=\"28\"/></w:rPr><w:t>{}</w:t></w:r></w:p>",
                    xml_escape(h)
                ));
            }
        }
        if let Some(b) = s["body"].as_str() {
            if !b.is_empty() {
                body.push_str(&format!(
                    "<w:p><w:r><w:rPr><w:sz w:val=\"22\"/></w:rPr><w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>",
                    xml_escape(b)
                ));
            }
        }
        if let Some(bullets) = s["bullets"].as_array() {
            for bl in bullets {
                if let Some(t) = bl.as_str() {
                    body.push_str(&format!(
                        "<w:p><w:r><w:rPr><w:sz w:val=\"22\"/></w:rPr><w:t xml:space=\"preserve\">• {}</w:t></w:r></w:p>",
                        xml_escape(t)
                    ));
                }
            }
        }
    }

    let doc_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#
    );
    zip.start_file("word/document.xml", opts).map_err(|e| e.to_string())?;
    zip.write_all(doc_xml.as_bytes()).map_err(|e| e.to_string())?;
    zip.finish().map_err(|e| e.to_string())?;
    Ok(())
}

fn write_real_xlsx(dest: &Path, title: &str, headers: &[String], rows: &[Vec<String>]) -> Result<(), String> {
    let file = fs::File::create(dest).map_err(|e| e.to_string())?;
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default();

    zip.start_file("[Content_Types].xml", opts).map_err(|e| e.to_string())?;
    zip.write_all(br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
  <Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
</Types>"#).map_err(|e| e.to_string())?;

    zip.start_file("_rels/.rels", opts).map_err(|e| e.to_string())?;
    zip.write_all(br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"#).map_err(|e| e.to_string())?;

    let sheet_name: String = title.chars().filter(|c| c.is_alphanumeric() || *c == ' ').take(28).collect();
    let wb_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets><sheet name="{}" sheetId="1" r:id="rId1"/></sheets>
</workbook>"#,
        xml_escape(if sheet_name.is_empty() { "Datos" } else { &sheet_name })
    );
    zip.start_file("xl/workbook.xml", opts).map_err(|e| e.to_string())?;
    zip.write_all(wb_xml.as_bytes()).map_err(|e| e.to_string())?;

    zip.start_file("xl/_rels/workbook.xml.rels", opts).map_err(|e| e.to_string())?;
    zip.write_all(br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
</Relationships>"#).map_err(|e| e.to_string())?;

    let mut sheet_rows = String::new();
    let mut r_idx = 1usize;
    if !headers.is_empty() {
        sheet_rows.push_str(&format!("<row r=\"{r_idx}\">"));
        for h in headers {
            sheet_rows.push_str(&format!("<c t=\"inlineStr\"><is><t>{}</t></is></c>", xml_escape(h)));
        }
        sheet_rows.push_str("</row>");
        r_idx += 1;
    }
    for row in rows {
        sheet_rows.push_str(&format!("<row r=\"{r_idx}\">"));
        for cell in row {
            if let Ok(num) = cell.trim().parse::<f64>() {
                sheet_rows.push_str(&format!("<c><v>{num}</v></c>"));
            } else {
                sheet_rows.push_str(&format!("<c t=\"inlineStr\"><is><t>{}</t></is></c>", xml_escape(cell)));
            }
        }
        sheet_rows.push_str("</row>");
        r_idx += 1;
    }

    let sheet_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{sheet_rows}</sheetData></worksheet>"#
    );
    zip.start_file("xl/worksheets/sheet1.xml", opts).map_err(|e| e.to_string())?;
    zip.write_all(sheet_xml.as_bytes()).map_err(|e| e.to_string())?;
    zip.finish().map_err(|e| e.to_string())?;
    Ok(())
}

fn write_real_pptx(dest: &Path, title: &str, slides: &[Value]) -> Result<(), String> {
    let file = fs::File::create(dest).map_err(|e| e.to_string())?;
    let mut zip = ZipWriter::new(file);
    let opts = SimpleFileOptions::default();

    let count = slides.len().max(1);
    let mut ct_overrides = String::new();
    let mut sld_id_lst = String::new();
    let mut pres_rels = String::new();

    for i in 1..=count {
        ct_overrides.push_str(&format!(
            "<Override PartName=\"/ppt/slides/slide{i}.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>"
        ));
        sld_id_lst.push_str(&format!("<p:sldId id=\"{}\" r:id=\"rId{i}\"/>", 255 + i));
        pres_rels.push_str(&format!(
            "<Relationship Id=\"rId{i}\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide\" Target=\"slides/slide{i}.xml\"/>"
        ));
    }

    let ct_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/>
  {ct_overrides}
</Types>"#
    );
    zip.start_file("[Content_Types].xml", opts).map_err(|e| e.to_string())?;
    zip.write_all(ct_xml.as_bytes()).map_err(|e| e.to_string())?;

    zip.start_file("_rels/.rels", opts).map_err(|e| e.to_string())?;
    zip.write_all(br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/>
</Relationships>"#).map_err(|e| e.to_string())?;

    let pres_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:presentation xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:sldIdLst>{sld_id_lst}</p:sldIdLst>
  <p:sldSz cx="9144000" cy="6858000" type="screen4x3"/>
  <p:notesSz cx="6858000" cy="9144000"/>
</p:presentation>"#
    );
    zip.start_file("ppt/presentation.xml", opts).map_err(|e| e.to_string())?;
    zip.write_all(pres_xml.as_bytes()).map_err(|e| e.to_string())?;

    let pres_rels_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{pres_rels}</Relationships>"#
    );
    zip.start_file("ppt/_rels/presentation.xml.rels", opts).map_err(|e| e.to_string())?;
    zip.write_all(pres_rels_xml.as_bytes()).map_err(|e| e.to_string())?;

    for i in 1..=count {
        let s = slides.get(i - 1);
        let stitle = s.and_then(|x| x["title"].as_str()).unwrap_or(title);
        let mut bullets_xml = String::new();
        if let Some(arr) = s.and_then(|x| x["bullets"].as_array()) {
            for bl in arr {
                if let Some(t) = bl.as_str() {
                    bullets_xml.push_str(&format!(
                        "<a:p><a:r><a:rPr lang=\"es-ES\" sz=\"2000\"/><a:t>• {}</a:t></a:r></a:p>",
                        xml_escape(t)
                    ));
                }
            }
        }
        let slide_xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld><p:spTree>
    <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
    <p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>
    <p:sp>
      <p:nvSpPr><p:cNvPr id="2" name="Title"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
      <p:spPr><a:xfrm><a:off x="457200" y="381000"/><a:ext cx="8229600" cy="914400"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr>
      <p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="es-ES" sz="3200" b="1"/><a:t>{}</a:t></a:r></a:p></p:txBody>
    </p:sp>
    <p:sp>
      <p:nvSpPr><p:cNvPr id="3" name="Content"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
      <p:spPr><a:xfrm><a:off x="457200" y="1447800"/><a:ext cx="8229600" cy="4800000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr>
      <p:txBody><a:bodyPr/><a:lstStyle/>{bullets_xml}</p:txBody>
    </p:sp>
  </p:spTree></p:cSld>
</p:sld>"#,
            xml_escape(stitle)
        );
        zip.start_file(format!("ppt/slides/slide{i}.xml"), opts).map_err(|e| e.to_string())?;
        zip.write_all(slide_xml.as_bytes()).map_err(|e| e.to_string())?;
    }

    zip.finish().map_err(|e| e.to_string())?;
    Ok(())
}
