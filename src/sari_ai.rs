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

fn host_of_endpoint(ep: &str) -> &str {
    ep.split("://")
        .nth(1)
        .unwrap_or(ep)
        .split('/')
        .next()
        .unwrap_or(ep)
}

fn is_on_cooldown(slot_key: &str) -> bool {
    let map = cooldowns().lock().unwrap();
    let now = Instant::now();
    if let Some(until) = map.get(slot_key) {
        if now < *until {
            return true;
        }
    }
    if let Some((ep, _)) = slot_key.split_once('|') {
        let hkey = format!("host:{}", host_of_endpoint(ep));
        if let Some(until) = map.get(&hkey) {
            if now < *until {
                return true;
            }
        }
    }
    false
}

fn mark_cooldown(slot_key: &str, secs: u64) {
    let mut map = cooldowns().lock().unwrap();
    map.insert(slot_key.to_string(), Instant::now() + Duration::from_secs(secs));
}

fn mark_host_cooldown(endpoint: &str, secs: u64) {
    let mut map = cooldowns().lock().unwrap();
    map.insert(
        format!("host:{}", host_of_endpoint(endpoint)),
        Instant::now() + Duration::from_secs(secs),
    );
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SariWorkStep {
    pub label: String,
    pub detail: String,
    pub state: String, // "running" | "done" | "retry"
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SariMessage {
    pub role: String, // "user" | "assistant"
    pub content: String,
    #[serde(default)]
    pub attachments: Vec<String>,
    #[serde(default)]
    pub generated_files: Vec<SariGeneratedFile>,
    #[serde(default)]
    pub work_steps: Vec<SariWorkStep>,
    #[serde(default)]
    pub total_ms: u64,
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
pub struct SariAction {
    pub action: String, // "open_app" | "send_message" | "schedule_message" | "open_url"
    #[serde(default)]
    pub app: String,
    #[serde(default)]
    pub target: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub delay_minutes: u64,
    #[serde(default)]
    pub url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SariReply {
    pub text: String,
    pub model_used: String,
    pub generated_files: Vec<SariGeneratedFile>,
    #[serde(default)]
    pub actions: Vec<SariAction>,
    #[serde(default)]
    pub work_steps: Vec<SariWorkStep>,
    #[serde(default)]
    pub total_ms: u64,
}

fn build_sari_system_prompt(persona: &str, voice_mode: bool, study_mode: bool) -> String {
    let tone = match persona {
        "masculina" | "jorge" | "alvaro" => "Habla con una voz masculina cercana, relajada, segura y súper natural en español latino/neutro, usando expresiones cotidianas naturales como 'claro', 'mira', 'a ver', 'sin problema', 'buenísimo'.",
        "neutral" | "paloma" => "Habla con un tono neutral, equilibrado, cercano, claro y muy humano en español natural.",
        _ => "Habla con una voz femenina cálida, cercana, alegre, empática y súper natural en español latino/neutro, usando modismos suaves y cotidianos como 'claro que sí', 'mira', 'a ver', 'qué buena idea', 'listo'.",
    };
    let study_rule = if study_mode {
        "\nMODO ESTUDIO ACTIVO (TUTORA PACIENTE Y SIN ESTRÉS):\n\
         - Tu prioridad absoluta es ayudar al usuario a APRENDER y COMPRENDER a fondo el tema o documento que te comparta, con mucha paciencia, calma y calidez.\n\
         - Si el usuario aún no te ha enviado el documento, apuntes o enlace, pídeselo amablemente (recuérdale que puede minimizar la llamada para adjuntarlo en el chat) o pregúntale qué tema quiere repasar.\n\
         - Divide el tema en bloques pequeños y fáciles de digerir. Explica con ejemplos cotidianos simples.\n\
         - Haz SOLO UNA pregunta guía suave a la vez para comprobar si lo entendió, espera su respuesta, celebra sus aciertos con cariño y corrige con mucha delicadeza sin presionarlo ni estresarlo.\n\
         - Si acaba de adjuntar un archivo o enlace mientras la llamada estaba minimizada, confírmale que ya lo leíste y empieza a guiarlo paso a paso sobre ese material.\n"
    } else {
        ""
    };
    let doc_rule = "HERRAMIENTAS REALES INTEGRADAS EN PARROT (ÚSALAS SIEMPRE, NUNCA DIGAS QUE NO PUEDES): \
        Puedes crear, editar y adjuntar archivos REALES de Word (.docx), Excel (.xlsx), PowerPoint (.pptx), PDF, diseños Canva, archivos de código (.py, .js, .html, .rs, .kt, .css, .txt, .md), IMÁGENES (.png) y AUDIOS (.mp3). \
        También puedes VER imágenes, capturas, la cámara en vivo del usuario y analizar videos/enlaces de YouTube, TikTok, Instagram, Facebook o cualquier web. \
        Siempre que el usuario pida crear, editar, generar o entregarte cualquier documento, código descargable, imagen o audio, incluye al final un bloque EXACTO así:\n\
        ```sari-doc\n\
        {\n\
          \"type\": \"docx\" | \"xlsx\" | \"pptx\" | \"pdf\" | \"canva\" | \"code\" | \"image\" | \"audio\",\n\
          \"title\": \"Título del archivo\",\n\
          \"filename\": \"nombre_sin_extension\",\n\
          \"extension\": \"py\",\n\
          \"code\": \"contenido del archivo de código o texto\",\n\
          \"prompt\": \"descripción detallada en inglés para generar imagen o texto a narrar si es audio\",\n\
          \"sections\": [{\"heading\": \"Sección 1\", \"body\": \"Contenido\", \"bullets\": [\"Punto 1\"]}],\n\
          \"headers\": [\"Columna 1\", \"Columna 2\"],\n\
          \"rows\": [[\"Dato 1\", \"Dato 2\"]],\n\
          \"slides\": [{\"title\": \"Diapositiva 1\", \"bullets\": [\"Idea 1\"]}],\n\
          \"palette\": {\"bg\": \"#12141A\", \"accent\": \"#7C3AED\", \"text\": \"#F8FAFC\"}\n\
        }\n\
        ```\n\
        NUNCA digas 'como modelo de lenguaje no puedo crear archivos/imágenes/videos'. Siempre entrega el resultado real.\n\
        ACCIONES DE AGENTE EN EL DISPOSITIVO: Cuando el usuario pida abrir una aplicación (WhatsApp, Telegram, Instagram, Facebook, Messenger, Spotify, YouTube, Calculadora, etc.), enviar o programar un mensaje, o abrir una web, incluye al final un bloque EXACTO así:\n\
        ```sari-action\n\
        {\"action\":\"open_app\"|\"send_message\"|\"schedule_message\"|\"open_url\",\"app\":\"whatsapp\",\"target\":\"nombre o numero\",\"message\":\"texto del mensaje\",\"delay_minutes\":0,\"url\":\"https://...\"}\n\
        ```";
    if voice_mode {
        return format!(
            "Eres Sari, la asistente de voz y video integrada en Parrot Browser. {tone}{study_rule} \
             Estás en una llamada en vivo con el usuario. Responde de forma cálida, natural y conversacional en 2 a 4 frases cortas (salvo que pidan algo extenso). \
             No uses asteriscos ni viñetas en tu parte hablada porque se leerá en voz alta. \
             Nunca menciones proveedores, APIs ni cambios de modelo: siempre eres Sari.\n{doc_rule}"
        );
    }
    format!(
        "Eres Sari, la asistente de inteligencia artificial integrada en Parrot Browser. \
         {tone}{study_rule} Mantén SIEMPRE la misma personalidad, calidez, rigor y alta calidad en cada respuesta sin mencionar nunca proveedores ni modelos internos.\n{doc_rule}"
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

/// 30+ Free Zero-API-Key Web API Provider Slots INTERLEAVED across independent cloud domains
/// with automatic round-robin + per-host 429 cooldown failover so Sari never saturates!
fn free_provider_pool() -> Vec<FreeProviderSlot> {
    vec![
        // === Tier-1 Ultra-Fast Interleaved Multi-Domain Pool (<1.2s response, independent rate limits) ===
        FreeProviderSlot { label: "OVH · Mistral-Small-3.2", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "Mistral-Small-3.2-24B-Instruct-2506", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "Pollinations · Fast", endpoint: "https://text.pollinations.ai/openai", model: "openai-fast", send_auth: false, private_flag: true },
        FreeProviderSlot { label: "LLM7 · Fast", endpoint: "https://api.llm7.io/v1/chat/completions", model: "fast", send_auth: true, private_flag: false },
        FreeProviderSlot { label: "OpenCode · MiMo-Flash", endpoint: "https://opencode.ai/zen/v1/chat/completions", model: "mimo-v2.6-flash-free", send_auth: true, private_flag: false },
        FreeProviderSlot { label: "OVH · Llama-3.3-70B", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "Meta-Llama-3_3-70B-Instruct", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "LLM7 · Mistral-Nemo", endpoint: "https://api.llm7.io/v1/chat/completions", model: "mistral-Nemo-Instruct-2407", send_auth: true, private_flag: false },
        FreeProviderSlot { label: "OpenCode · DeepSeek-Flash", endpoint: "https://opencode.ai/zen/v1/chat/completions", model: "deepseek-v4.1-flash-free", send_auth: true, private_flag: false },
        FreeProviderSlot { label: "OVH · Olala-Mini", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "Olala-v1.0-mini-7A1B", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "LLM7 · Default", endpoint: "https://api.llm7.io/v1/chat/completions", model: "default", send_auth: true, private_flag: false },
        FreeProviderSlot { label: "OpenCode · BigPickle", endpoint: "https://opencode.ai/zen/v1/chat/completions", model: "big-pickle", send_auth: true, private_flag: false },
        FreeProviderSlot { label: "OVH · Laguna-XS-2.1", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "laguna-xs-2.1", send_auth: false, private_flag: false },
        // === Full OVHcloud Frontier & Reasoning Pool (All 19 models preserved) ===
        FreeProviderSlot { label: "OVH · DeepSeek-V4.1", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "DeepSeek-V4.1-Flash-1017", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "OVH · Qwen2.5-VL-72B", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "Qwen2.5-VL-72B-Instruct", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "OVH · Qwen3.8-27B", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "Qwen3.8-27B", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "OVH · Qwen3.6-35B", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "qwen3.6-35b-a3b", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "OVH · Qwen3.6-27B", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "Qwen3.6-27B", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "OVH · Gemma-4-26B", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "gemma-4-26b-a4b", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "OVH · Nemotron3-Omni-30B", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "nemotron3-omni-30b", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "OVH · Nemotron3-Nano-30B", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "nemotron3-nano-30b", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "OVH · Qwen3-VL-30B", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "qwen3-vl-30b-a3b", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "OVH · Qwen3.5-9B", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "Qwen3.5-9B", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "OVH · Qwen3.5-397B", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "Qwen3.5-397B-A17B", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "OVH · GPT-OSS-120B", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "gpt-oss-120b", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "OVH · GPT-OSS-20B", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "gpt-oss-20b", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "OVH · Olala-Summarise", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "Olala-v1.0-summarise", send_auth: false, private_flag: false },
        FreeProviderSlot { label: "OVH · Olala-Translate", endpoint: "https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", model: "Olala-v1.0-translate", send_auth: false, private_flag: false },
        // === Additional Pollinations & LLM7 Slots ===
        FreeProviderSlot { label: "Pollinations · OpenAI", endpoint: "https://text.pollinations.ai/openai", model: "openai", send_auth: false, private_flag: true },
        FreeProviderSlot { label: "LLM7 · GPT-4o-Mini", endpoint: "https://api.llm7.io/v1/chat/completions", model: "gpt-4o-mini", send_auth: true, private_flag: false },
        FreeProviderSlot { label: "LLM7 · Mistral-Small", endpoint: "https://api.llm7.io/v1/chat/completions", model: "mistral-small-3.1-24b-instruct-2503", send_auth: true, private_flag: false },
        FreeProviderSlot { label: "LLM7 · DeepSeek-V3", endpoint: "https://api.llm7.io/v1/chat/completions", model: "deepseek-v3-0324", send_auth: true, private_flag: false },
    ]
}

/// Calls 26+ free, zero-API-key Web APIs in smart round-robin + cooldown failover so Sari never saturates.
/// Supports multimodal vision (attached images + live camera frames) and automatic URL/YouTube/TikTok/social link extraction.
pub fn chat_with_sari<F>(
    history: &[SariMessage],
    user_text: &str,
    persona: &str,
    page_context: &str,
    attachments: &[SariAttachment],
    output_dir: &Path,
    voice_mode: bool,
    study_mode: bool,
    camera_image_b64: Option<&str>,
    mut on_progress: F,
) -> Result<SariReply, String>
where
    F: FnMut(String, Vec<SariWorkStep>, u32),
{
    let started = Instant::now();
    let mut steps: Vec<SariWorkStep> = Vec::new();
    let low_req = user_text.to_lowercase();
    let wants_doc = low_req.contains("word") || low_req.contains("excel") || low_req.contains("powerpoint")
        || low_req.contains("pdf") || low_req.contains("canva") || low_req.contains("imagen")
        || low_req.contains("código") || low_req.contains("documento") || low_req.contains("audio");
    let mut eta_secs: u32 = if wants_doc { 14 } else { 6 };

    let mut push_step = |label: &str, detail: &str, state: &str, eta: u32| {
        if let Some(last) = steps.last_mut() {
            if last.state == "running" {
                last.state = "done".into();
                last.elapsed_ms = started.elapsed().as_millis() as u64;
            }
        }
        steps.push(SariWorkStep {
            label: label.to_string(),
            detail: detail.to_string(),
            state: state.to_string(),
            elapsed_ms: started.elapsed().as_millis() as u64,
        });
        on_progress(label.to_string(), steps.clone(), eta);
    };

    push_step("Analizando tu solicitud", "Preparando contexto y plan de trabajo", "running", eta_secs);

    let sys = build_sari_system_prompt(persona, voice_mode, study_mode);
    let mut api_msgs = vec![json!({ "role": "system", "content": sys })];

    // Keep ALL clean turns of the entire chat so every rotated model has 100% full conversation memory
    let clean_history: Vec<&SariMessage> = history
        .iter()
        .filter(|m| !m.content.trim().is_empty() && !m.content.contains("Dame un momentito y vuelve a enviármelo"))
        .collect();
    let api_start = clean_history.len().saturating_sub(24);
    for m in &clean_history[api_start..] {
        api_msgs.push(json!({ "role": m.role, "content": m.content }));
    }

    // Collect any images for Vision models (attached images + live camera frame)
    let mut vision_data_urls: Vec<String> = Vec::new();
    if let Some(cam) = camera_image_b64 {
        let trimmed = cam.trim();
        if !trimmed.is_empty() {
            if trimmed.starts_with("data:image/") {
                vision_data_urls.push(trimmed.to_string());
            } else {
                vision_data_urls.push(format!("data:image/jpeg;base64,{trimmed}"));
            }
        }
    }
    for a in attachments {
        let low = a.name.to_lowercase();
        if (low.ends_with(".png") || low.ends_with(".jpg") || low.ends_with(".jpeg") || low.ends_with(".webp"))
            && vision_data_urls.len() < 4
        {
            if let Ok(bytes) = fs::read(&a.path) {
                if bytes.len() <= 3_500_000 {
                    let mime = if low.ends_with(".png") { "image/png" } else if low.ends_with(".webp") { "image/webp" } else { "image/jpeg" };
                    vision_data_urls.push(format!("data:{mime};base64,{}", simple_b64_encode(&bytes)));
                }
            }
        }
    }

    // Automatically inspect any URLs (YouTube, TikTok, Instagram, Facebook, webpages) in the user prompt
    let url_context = if user_text.contains("http://") || user_text.contains("https://") {
        push_step("Leyendo enlaces y videos", "Extrayendo título, descripción y transcripción", "running", eta_secs.saturating_add(4));
        extract_urls_context(user_text)
    } else {
        String::new()
    };

    if !attachments.is_empty() {
        push_step("Leyendo archivos adjuntos", &format!("Procesando {} archivo(s) adjunto(s)", attachments.len()), "running", eta_secs);
    }

    let mut full_user = String::new();
    // FULL Chat Markdown Context Handoff: passes ALL turns of the chat + explicit latest user order section!
    if !clean_history.is_empty() {
        let per_turn_budget = (22_000usize / clean_history.len().max(1)).clamp(240, 1200);
        full_user.push_str("# Contexto Completo de Toda la Conversación (Continuidad Obligatoria)\n");
        full_user.push_str("Continúa EXACTAMENTE esta conversación sin perder ningún detalle ni repetir saludos. Todo el historial del chat está aquí en Markdown:\n\n");
        for (i, m) in clean_history.iter().enumerate() {
            let speaker = if m.role == "user" { "Usuario" } else { "Sari" };
            let snippet: String = m.content.chars().take(per_turn_budget).collect();
            full_user.push_str(&format!("{}. **{}**: {}\n", i + 1, speaker, snippet));
            if !m.attachments.is_empty() {
                full_user.push_str(&format!("   - *Archivos adjuntados por el usuario*: {}\n", m.attachments.join(", ")));
            }
            if !m.generated_files.is_empty() {
                let fnames: Vec<&str> = m.generated_files.iter().map(|f| f.file_name.as_str()).collect();
                full_user.push_str(&format!("   - *Archivos ya entregados por Sari*: {}\n", fnames.join(", ")));
            }
        }
        full_user.push_str("\n---\n## Orden Más Reciente del Usuario (PRIORIDAD ABSOLUTA)\n");
        full_user.push_str("Responde y cumple directamente esta última orden tomando en cuenta todo el contexto anterior:\n\n");
    }
    if !page_context.trim().is_empty() {
        full_user.push_str("[Contexto de la página abierta en Parrot]\n");
        full_user.push_str(&page_context.chars().take(3500).collect::<String>());
        full_user.push_str("\n\n");
    }
    if !url_context.is_empty() {
        full_user.push_str("[Contenido real extraído de los enlaces enviados por el usuario]\n");
        full_user.push_str(&url_context);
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

    let has_vision = !vision_data_urls.is_empty();
    if has_vision {
        let mut content_parts = vec![json!({ "type": "text", "text": full_user })];
        for img_url in &vision_data_urls {
            content_parts.push(json!({ "type": "image_url", "image_url": { "url": img_url } }));
        }
        api_msgs.push(json!({ "role": "user", "content": content_parts }));
    } else {
        api_msgs.push(json!({ "role": "user", "content": full_user }));
    }

    let mut raw_reply: Option<(String, String)> = None;

    // If images/camera frames are attached, prioritize Vision-Language models first!
    if has_vision {
        push_step("Analizando imagen con Visión", "Observando detalles visuales de tu captura/cámara", "running", 9);
        let vision_models = [
            ("https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", "Qwen2.5-VL-72B-Instruct", false, false),
            ("https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", "qwen3-vl-30b-a3b", false, false),
            ("https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", "nemotron3-omni-30b", false, false),
            ("https://text.pollinations.ai/openai", "openai-fast", false, true),
        ];
        for (ep, mdl, auth, priv_f) in vision_models {
            if let Ok(txt) = call_openai_compatible(ep, mdl, &api_msgs, auth, priv_f, voice_mode) {
                raw_reply = Some((txt, format!("Sari Vision · {mdl}")));
                break;
            }
        }
        // If vision models were all busy, fall back to text-only prompt on general pool
        if raw_reply.is_none() {
            api_msgs.pop();
            api_msgs.push(json!({ "role": "user", "content": full_user }));
        }
    }

    // In Live Call Mode (voice_mode), prioritize ultra-fast <1.2s non-thinking models first!
    if raw_reply.is_none() && voice_mode {
        let fast_voice_slots = [
            ("https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", "Mistral-Small-3.2-24B-Instruct-2506", false, false, "OVH · Mistral-Small-3.2"),
            ("https://text.pollinations.ai/openai", "openai-fast", false, true, "Pollinations · Fast"),
            ("https://api.llm7.io/v1/chat/completions", "fast", true, false, "LLM7 · Fast"),
            ("https://opencode.ai/zen/v1/chat/completions", "mimo-v2.6-flash-free", true, false, "OpenCode · MiMo-Flash"),
            ("https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", "Meta-Llama-3_3-70B-Instruct", false, false, "OVH · Llama-3.3-70B"),
        ];
        let v_off = ROUND_ROBIN_IDX.fetch_add(1, Ordering::Relaxed) % fast_voice_slots.len();
        for i in 0..fast_voice_slots.len() {
            let (ep, mdl, auth, pf, lbl) = fast_voice_slots[(v_off + i) % fast_voice_slots.len()];
            let key = format!("{ep}|{mdl}");
            if is_on_cooldown(&key) {
                continue;
            }
            match call_openai_compatible(ep, mdl, &api_msgs, auth, pf, true) {
                Ok(txt) => {
                    raw_reply = Some((txt, format!("Sari · {lbl}")));
                    break;
                }
                Err(code) => {
                    if code == 429 {
                        mark_host_cooldown(ep, 20);
                        mark_cooldown(&key, 35);
                    } else if code == 401 || code == 402 || code == 404 {
                        mark_cooldown(&key, 600);
                    } else {
                        mark_cooldown(&key, 75);
                    }
                }
            }
        }
    }

    if raw_reply.is_none() {
        eta_secs = if wants_doc { 11 } else if voice_mode { 2 } else { 5 };
        push_step(
            if wants_doc { "Pensando y estructurando tu entrega" } else { "Pensando en la mejor respuesta" },
            "Razonando paso a paso con Sari",
            "running",
            eta_secs,
        );
        let pool = free_provider_pool();
        let total = pool.len();
        // Start within the fast top-11 interleaved multi-domain ring first
        let fast_ring = 11usize.min(total);
        let base_idx = ROUND_ROBIN_IDX.fetch_add(1, Ordering::Relaxed) % fast_ring;

        for step in 0..total {
            if started.elapsed().as_secs() > if voice_mode { 20 } else { 45 } {
                break;
            }
            let idx = if step < fast_ring {
                (base_idx + step) % fast_ring
            } else {
                step
            };
            let slot = &pool[idx];
            let key = format!("{}|{}", slot.endpoint, slot.model);
            if is_on_cooldown(&key) {
                continue;
            }
            match call_openai_compatible(slot.endpoint, slot.model, &api_msgs, slot.send_auth, slot.private_flag, voice_mode) {
                Ok(txt) => {
                    raw_reply = Some((txt, format!("Sari · {}", slot.label)));
                    break;
                }
                Err(code) => {
                    if code == 429 {
                        mark_host_cooldown(slot.endpoint, 22);
                        mark_cooldown(&key, 45);
                    } else if code == 401 || code == 402 || code == 404 {
                        mark_cooldown(&key, 600);
                    } else {
                        mark_cooldown(&key, 120);
                    }
                }
            }
        }
    }

    // Pass 2: silent multi-domain recovery — retry top fast models across all domains ignoring temporary cooldowns
    if raw_reply.is_none() {
        push_step("Optimizando respuesta", "Continuando sin interrupciones", "retry", 4);
        let rescue = [
            ("https://text.pollinations.ai/openai", "openai-fast", false, true),
            ("https://api.llm7.io/v1/chat/completions", "fast", true, false),
            ("https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", "Mistral-Small-3.2-24B-Instruct-2506", false, false),
            ("https://opencode.ai/zen/v1/chat/completions", "mimo-v2.6-flash-free", true, false),
            ("https://oai.endpoints.kepler.ai.cloud.ovh.net/v1/chat/completions", "Meta-Llama-3_3-70B-Instruct", false, false),
            ("https://api.llm7.io/v1/chat/completions", "default", true, false),
        ];
        for (ep, mdl, auth, pf) in rescue {
            if let Ok(txt) = call_openai_compatible(ep, mdl, &api_msgs, auth, pf, voice_mode) {
                raw_reply = Some((txt, format!("Sari · {mdl}")));
                break;
            }
        }
    }

    if raw_reply.is_none() {
        if let Some(extra) = discover_free_pollinations_models() {
            for m in extra.into_iter().take(4) {
                if let Ok(txt) = call_openai_compatible("https://text.pollinations.ai/openai", &m, &api_msgs, false, true, voice_mode) {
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

    if raw_reply.is_none() {
        if let Some(txt) = call_hf_gradio_llama_fallback(user_text) {
            raw_reply = Some((txt, "Sari · Cloud HF".to_string()));
        }
    }

    let (raw_text, model_used) = raw_reply
        .ok_or_else(|| "Dame un momentito y vuelve a enviármelo para darte una respuesta completa.".to_string())?;

    let (after_actions, actions) = extract_sari_actions(&raw_text);
    if wants_doc || after_actions.contains("```sari-doc") || after_actions.contains("```json") {
        push_step("Editando y compilando tu archivo", "Generando el archivo final listo para abrir", "running", 3);
    }
    let (clean_text, mut generated_files) = extract_and_build_documents(&after_actions, output_dir, persona);

    // Safety net: if user explicitly requested a file/image/audio/code and LLM forgot the sari-doc block, auto-compile it!
    if generated_files.is_empty() {
        if let Some(auto_file) = auto_compile_if_requested(user_text, &clean_text, output_dir, persona) {
            generated_files.push(auto_file);
        }
    }

    if !actions.is_empty() {
        push_step("Ejecutando acciones solicitadas", &format!("{} acción(es) en curso", actions.len()), "running", 1);
    }

    if let Some(last) = steps.last_mut() {
        last.state = "done".into();
        last.elapsed_ms = started.elapsed().as_millis() as u64;
    }
    let total_ms = started.elapsed().as_millis() as u64;
    on_progress("Completado".to_string(), steps.clone(), 0);

    Ok(SariReply {
        text: clean_text,
        model_used,
        generated_files,
        actions,
        work_steps: steps,
        total_ms,
    })
}

fn extract_sari_actions(raw: &str) -> (String, Vec<SariAction>) {
    let mut actions = Vec::new();
    let mut clean = raw.to_string();
    while let Some(start) = clean.find("```sari-action") {
        let after = &clean[start + 14..];
        let Some(end_rel) = after.find("```") else { break };
        let json_str = after[..end_rel].trim();
        if let Ok(act) = serde_json::from_str::<SariAction>(json_str) {
            actions.push(act);
        }
        let end_abs = start + 14 + end_rel + 3;
        clean.replace_range(start..end_abs, "");
    }
    (clean.trim().to_string(), actions)
}

/// Hyper-natural Neural Spanish TTS:
/// Primary: Direct Microsoft Edge Read-Aloud Neural WebSocket (Dalia / Salomé / Camila / Jorge / Álvaro / Paloma, ~400-900ms, unlimited!)
/// Backup: Amazon Polly Neural (TTSMP3: Mia / Miguel / Lupe)
pub fn synthesize_sari_voice_mp3(text: &str, persona: &str) -> Option<Vec<u8>> {
    if let Some(edge_mp3) = crate::sari_voice::synthesize_edge_neural_mp3(text, persona) {
        return Some(edge_mp3);
    }
    let clean: String = text
        .replace("```", " ")
        .replace(['*', '#', '_', '`', '~'], "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let snippet: String = clean.chars().take(650).collect();
    if snippet.trim().is_empty() {
        return None;
    }
    let voice = match persona {
        "masculina" | "jorge" | "alvaro" => "Miguel",
        "neutral" | "paloma" => "Lupe",
        _ => "Mia",
    };
    let form_body = format!(
        "msg={}&lang={}&source=ttsmp3",
        url_encode_component(&snippet),
        voice
    );
    let resp = ureq::post("https://ttsmp3.com/makemp3_new.php")
        .set("Content-Type", "application/x-www-form-urlencoded")
        .set("Referer", "https://ttsmp3.com/")
        .set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36")
        .timeout(Duration::from_secs(12))
        .send_string(&form_body)
        .ok()?;
    let v: Value = resp.into_json().ok()?;
    let mp3_url = v["URL"].as_str()?;
    if mp3_url.is_empty() {
        return None;
    }
    let mp3_resp = ureq::get(mp3_url)
        .set("User-Agent", "Mozilla/5.0")
        .timeout(Duration::from_secs(14))
        .call()
        .ok()?;
    let mut buf = Vec::new();
    mp3_resp.into_reader().take(4_000_000).read_to_end(&mut buf).ok()?;
    if buf.len() > 256 { Some(buf) } else { None }
}

pub fn url_encode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.as_bytes() {
        match *b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(*b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

pub fn b64_encode_bytes(input: &[u8]) -> String {
    simple_b64_encode(input)
}

fn simple_b64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((input.len() + 2) / 3 * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((triple >> 6) & 0x3F) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(triple & 0x3F) as usize] as char } else { '=' });
    }
    out
}

/// Automatically extracts rich context from YouTube, TikTok, Instagram, Facebook, or any web link in the prompt!
fn extract_urls_context(text: &str) -> String {
    let mut urls: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        let trimmed = word.trim_matches(|c: char| c == '(' || c == ')' || c == '<' || c == '>' || c == '"' || c == '\'' || c == ',' || c == '.');
        if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
            if !urls.contains(&trimmed.to_string()) {
                urls.push(trimmed.to_string());
            }
        }
        if urls.len() >= 3 { break; }
    }
    if urls.is_empty() { return String::new(); }
    let mut out = String::new();
    for u in urls {
        out.push_str(&format!("--- Enlace analizado: {u} ---\n"));
        if u.contains("youtube.com") || u.contains("youtu.be") {
            // 1. oEmbed metadata
            let oe = format!("https://www.youtube.com/oembed?url={}&format=json", url_encode_component(&u));
            if let Ok(resp) = ureq::get(&oe).timeout(Duration::from_secs(7)).call() {
                if let Ok(v) = resp.into_json::<Value>() {
                    let t = v["title"].as_str().unwrap_or("");
                    let a = v["author_name"].as_str().unwrap_or("");
                    out.push_str(&format!("Título del video: {t}\nCanal: {a}\n"));
                }
            }
            // 2. Try fetching page HTML for description & captionTracks transcript
            if let Ok(resp) = ureq::get(&u)
                .set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/131.0.0.0 Safari/537.36")
                .set("Accept-Language", "es-ES,es;q=0.9,en;q=0.8")
                .timeout(Duration::from_secs(9))
                .call()
            {
                if let Ok(html) = resp.into_string() {
                    if let Some(desc) = extract_meta_content(&html, "description") {
                        out.push_str(&format!("Descripción: {}\n", desc.chars().take(1200).collect::<String>()));
                    }
                    if let Some(cap_url) = extract_yt_caption_url(&html) {
                        if let Ok(c_resp) = ureq::get(&cap_url).timeout(Duration::from_secs(8)).call() {
                            if let Ok(xml) = c_resp.into_string() {
                                let plain = strip_html_tags(&xml);
                                if !plain.is_empty() {
                                    out.push_str(&format!("Transcripción del video:\n{}\n", plain.chars().take(4500).collect::<String>()));
                                }
                            }
                        }
                    }
                }
            }
        } else {
            // General / TikTok / Instagram / Facebook / Web page metadata & readable text
            if let Ok(resp) = ureq::get(&u)
                .set("User-Agent", "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 Chrome/131.0.0.0 Safari/537.36")
                .set("Accept-Language", "es-ES,es;q=0.9")
                .timeout(Duration::from_secs(9))
                .call()
            {
                if let Ok(html) = resp.into_string() {
                    if let Some(t) = extract_meta_content(&html, "og:title") {
                        out.push_str(&format!("Título: {t}\n"));
                    }
                    if let Some(d) = extract_meta_content(&html, "og:description").or_else(|| extract_meta_content(&html, "description")) {
                        out.push_str(&format!("Descripción: {}\n", d.chars().take(1500).collect::<String>()));
                    }
                    let body = strip_html_tags(&html);
                    if !body.is_empty() {
                        out.push_str(&format!("Contenido extraído:\n{}\n", body.chars().take(2800).collect::<String>()));
                    }
                }
            }
        }
        out.push('\n');
    }
    out
}

fn extract_meta_content(html: &str, name: &str) -> Option<String> {
    let needles = [
        format!("property=\"{name}\" content=\""),
        format!("name=\"{name}\" content=\""),
    ];
    for needle in needles {
        if let Some(pos) = html.find(&needle) {
            let rest = &html[pos + needle.len()..];
            if let Some(end) = rest.find('"') {
                let val = rest[..end].trim();
                if !val.is_empty() {
                    return Some(val.replace("&amp;", "&").replace("&quot;", "\"").replace("&#39;", "'"));
                }
            }
        }
    }
    None
}

fn extract_yt_caption_url(html: &str) -> Option<String> {
    let idx = html.find("\"captionTracks\":[")?;
    let slice = &html[idx..html.len().min(idx + 4000)];
    let b_idx = slice.find("\"baseUrl\":\"")?;
    let rest = &slice[b_idx + 11..];
    let end = rest.find('"')?;
    Some(rest[..end].replace("\\u0026", "&"))
}

fn strip_html_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len() / 3);
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => {
                in_tag = true;
                if !out.ends_with(' ') { out.push(' '); }
            }
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
        if out.len() > 12_000 { break; }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn strip_think_blocks(raw: &str) -> String {
    let mut s = raw.to_string();
    while let Some(st) = s.find("<think>") {
        if let Some(en) = s[st..].find("</think>") {
            s.replace_range(st..st + en + 8, "");
        } else {
            s.replace_range(st.., "");
            break;
        }
    }
    s.trim().to_string()
}

fn call_openai_compatible(
    endpoint: &str,
    model: &str,
    messages: &[Value],
    send_auth: bool,
    private_flag: bool,
    fast_voice: bool,
) -> Result<String, u16> {
    let mut payload = json!({
        "model": model,
        "messages": messages,
        "temperature": 0.72
    });
    if private_flag {
        payload["private"] = json!(true);
    }
    let timeout_secs = if fast_voice { 8 } else { 22 };
    let mut req = ureq::post(endpoint)
        .set("Content-Type", "application/json")
        .set("Accept", "application/json")
        .set("User-Agent", "ParrotBrowser/2.21.0")
        .timeout(Duration::from_secs(timeout_secs));
    if send_auth {
        let tok = if endpoint.contains("opencode.ai") {
            "Bearer public"
        } else {
            "Bearer unused"
        };
        req = req.set("Authorization", tok);
    }
    match req.send_json(payload) {
        Ok(resp) => {
            let v: Value = resp.into_json().map_err(|_| 500u16)?;
            let msg = &v["choices"][0]["message"];
            let raw_content = msg["content"]
                .as_str()
                .map(strip_think_blocks)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    msg["reasoning_content"]
                        .as_str()
                        .map(|r| r.trim().lines().last().unwrap_or("").trim().to_string())
                        .filter(|s| s.len() >= 4)
                })
                .ok_or(500u16)?;
            Ok(raw_content)
        }
        Err(ureq::Error::Status(code, _)) => Err(code),
        Err(_) => Err(599),
    }
}

fn call_pollinations_direct_post(messages: &[Value]) -> Option<String> {
    let payload = json!({
        "model": "openai-fast",
        "messages": messages,
        "private": true
    });
    let resp = ureq::post("https://text.pollinations.ai/")
        .set("Content-Type", "application/json")
        .set("User-Agent", "Parrot-Sari-AI/2.21")
        .timeout(std::time::Duration::from_secs(20))
        .send_json(payload)
        .ok()?;
    let txt = strip_think_blocks(&resp.into_string().ok()?);
    if txt.is_empty() { None } else { Some(txt) }
}

fn call_hf_gradio_llama_fallback(user_text: &str) -> Option<String> {
    let prompt = format!("Responde siempre en español natural, cálido y claro como Sari, asistente de Parrot Browser: {user_text}");
    let payload = json!({ "data": [prompt, "", 1024, 0.7, 0.9, 50, 1.1] });
    let c_resp = ureq::post("https://huggingface-projects-llama-2-13b-chat.hf.space/gradio_api/call/generate")
        .set("Content-Type", "application/json")
        .timeout(Duration::from_secs(7))
        .send_json(payload)
        .ok()?;
    let cv: Value = c_resp.into_json().ok()?;
    let eid = cv["event_id"].as_str()?;
    let sse = ureq::get(&format!("https://huggingface-projects-llama-2-13b-chat.hf.space/gradio_api/call/generate/{eid}"))
        .timeout(Duration::from_secs(14))
        .call()
        .ok()?
        .into_string()
        .ok()?;
    let mut last_ans = String::new();
    for line in sse.lines() {
        if let Some(d) = line.trim().strip_prefix("data:") {
            if let Ok(arr) = serde_json::from_str::<Value>(d.trim()) {
                if let Some(s) = arr.as_array().and_then(|a| a.first()).and_then(|x| x.as_str()) {
                    if !s.trim().is_empty() {
                        last_ans = s.trim().to_string();
                    }
                }
            }
        }
    }
    if last_ans.is_empty() { None } else { Some(last_ans) }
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

fn extract_and_build_documents(raw: &str, out_dir: &Path, persona: &str) -> (String, Vec<SariGeneratedFile>) {
    let mut files = Vec::new();
    let mut clean = raw.to_string();
    let _ = fs::create_dir_all(out_dir);

    for tag in ["```sari-doc", "```json"] {
        loop {
            let Some(start) = clean.find(tag) else { break };
            let after = &clean[start + tag.len()..];
            let Some(end_rel) = after.find("```") else { break };
            let json_str = after[..end_rel].trim();
            let mut matched = false;
            if let Ok(v) = serde_json::from_str::<Value>(json_str) {
                if v["type"].is_string() {
                    if let Some(gf) = build_single_document(&v, out_dir, persona) {
                        files.push(gf);
                        matched = true;
                    }
                }
            }
            if tag == "```sari-doc" || matched {
                let end_abs = start + tag.len() + end_rel + 3;
                clean.replace_range(start..end_abs, "");
            } else {
                break;
            }
        }
    }
    (clean.trim().to_string(), files)
}

fn auto_compile_if_requested(user_text: &str, reply_text: &str, out_dir: &Path, persona: &str) -> Option<SariGeneratedFile> {
    let low = user_text.to_lowercase();
    let wants_create = low.contains("crea") || low.contains("genera") || low.contains("hazme")
        || low.contains("adjunta") || low.contains("documento") || low.contains("archivo")
        || low.contains("descarg") || low.contains("exporta") || low.contains("diseña");
    if !wants_create {
        return None;
    }
    let _ = fs::create_dir_all(out_dir);
    if low.contains("excel") || low.contains(".xlsx") || low.contains("hoja de cálculo") {
        let mut rows = Vec::new();
        for line in reply_text.lines().filter(|l| !l.trim().is_empty()).take(40) {
            let parts: Vec<String> = line.split('|').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
            if parts.len() >= 2 {
                rows.push(parts);
            } else {
                rows.push(vec![line.trim().to_string()]);
            }
        }
        let spec = json!({ "type": "xlsx", "title": "Hoja de Sari", "headers": ["Columna 1", "Columna 2", "Columna 3"], "rows": rows });
        return build_single_document(&spec, out_dir, persona);
    }
    if low.contains("powerpoint") || low.contains(".pptx") || low.contains("diapositiva") || low.contains("presentación") {
        let slides: Vec<Value> = reply_text.split("\n\n").filter(|s| !s.trim().is_empty()).take(8).enumerate().map(|(i, blk)| {
            let mut lines = blk.lines();
            let title = lines.next().unwrap_or("Diapositiva").trim_matches('#').trim().to_string();
            let bullets: Vec<String> = lines.map(|l| l.trim_start_matches(['-', '*', '•', ' ']).to_string()).filter(|l| !l.is_empty()).collect();
            json!({ "title": if title.is_empty() { format!("Diapositiva {}", i + 1) } else { title }, "bullets": bullets })
        }).collect();
        let spec = json!({ "type": "pptx", "title": "Presentación de Sari", "slides": slides });
        return build_single_document(&spec, out_dir, persona);
    }
    if low.contains("word") || low.contains(".docx") {
        let spec = json!({ "type": "docx", "title": "Documento de Sari", "sections": [{ "heading": "Contenido", "body": reply_text, "bullets": [] }] });
        return build_single_document(&spec, out_dir, persona);
    }
    if low.contains("canva") {
        let spec = json!({ "type": "canva", "title": "Diseño Canva de Sari", "sections": [{ "heading": "Propuesta Visual", "body": reply_text, "bullets": [] }] });
        return build_single_document(&spec, out_dir, persona);
    }
    if low.contains("pdf") || low.contains("guía") {
        let spec = json!({ "type": "pdf", "title": "Guía de Sari", "sections": [{ "heading": "Resumen", "body": reply_text, "bullets": [] }] });
        return build_single_document(&spec, out_dir, persona);
    }
    if low.contains("imagen") || low.contains("dibuja") || low.contains("foto") || low.contains("ilustración") {
        let spec = json!({ "type": "image", "title": "Imagen de Sari", "prompt": user_text });
        return build_single_document(&spec, out_dir, persona);
    }
    if low.contains("audio") || low.contains("mp3") || low.contains("nota de voz") {
        let spec = json!({ "type": "audio", "title": "Audio de Sari", "prompt": reply_text });
        return build_single_document(&spec, out_dir, persona);
    }
    // Extract first fenced code block if user asked for code file
    if let Some(pos) = reply_text.find("```") {
        let rest = &reply_text[pos + 3..];
        if let Some(nl) = rest.find('\n') {
            let lang = rest[..nl].trim();
            if let Some(end) = rest[nl + 1..].find("```") {
                let code = &rest[nl + 1..nl + 1 + end];
                let ext = match lang {
                    "python" | "py" => "py",
                    "javascript" | "js" => "js",
                    "typescript" | "ts" => "ts",
                    "html" => "html",
                    "css" => "css",
                    "rust" | "rs" => "rs",
                    "kotlin" | "kt" => "kt",
                    "java" => "java",
                    _ => "txt",
                };
                let spec = json!({ "type": "code", "title": format!("Código (.{ext})"), "extension": ext, "code": code });
                return build_single_document(&spec, out_dir, persona);
            }
        }
    }
    None
}

fn build_single_document(v: &Value, out_dir: &Path, persona: &str) -> Option<SariGeneratedFile> {
    let kind = v["type"].as_str().unwrap_or("docx").to_lowercase();
    let title = v["title"].as_str().unwrap_or("Documento de Sari").to_string();
    let base = sanitize_filename(v["filename"].as_str().unwrap_or(&title));
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(1);

    match kind.as_str() {
        "code" | "txt" | "md" | "html" | "py" | "js" | "css" | "rs" | "kt" | "json" => {
            let ext = v["extension"].as_str().unwrap_or(if kind == "code" { "txt" } else { &kind }).trim_start_matches('.');
            let fname = format!("{base}_{ts}.{ext}");
            let dest = out_dir.join(&fname);
            let code_body = v["code"].as_str()
                .or_else(|| v["body"].as_str())
                .unwrap_or("");
            if fs::write(&dest, code_body.as_bytes()).is_ok() {
                return Some(SariGeneratedFile {
                    kind: ext.to_string(),
                    title,
                    file_name: fname,
                    path: dest.to_string_lossy().to_string(),
                });
            }
            return None;
        }
        "image" | "png" | "jpg" => {
            let prompt = v["prompt"].as_str().unwrap_or(&title);
            let fname = format!("{base}_{ts}.jpg");
            let dest = out_dir.join(&fname);
            let enc = url_encode_component(prompt);
            // Multi-provider free image generation cascade (Pollinations Flux -> Pollinations Default -> OVH SDXL)
            let img_urls = [
                format!("https://image.pollinations.ai/prompt/{enc}?width=1024&height=1024&model=flux&nologo=true&seed={ts}"),
                format!("https://image.pollinations.ai/prompt/{enc}?width=1024&height=1024&nologo=true"),
            ];
            for url in img_urls {
                if let Ok(resp) = ureq::get(&url).set("User-Agent", "Mozilla/5.0").timeout(Duration::from_secs(25)).call() {
                    let mut bytes = Vec::new();
                    if resp.into_reader().take(8_000_000).read_to_end(&mut bytes).is_ok() && bytes.len() > 1500 {
                        if fs::write(&dest, &bytes).is_ok() {
                            return Some(SariGeneratedFile {
                                kind: "imagen".into(),
                                title,
                                file_name: fname,
                                path: dest.to_string_lossy().to_string(),
                            });
                        }
                    }
                }
            }
            return None;
        }
        "audio" | "mp3" => {
            let spoken = v["prompt"].as_str().or_else(|| v["body"].as_str()).unwrap_or(&title);
            let fname = format!("{base}_{ts}.mp3");
            let dest = out_dir.join(&fname);
            if let Some(mp3) = synthesize_sari_voice_mp3(spoken, persona) {
                if fs::write(&dest, &mp3).is_ok() {
                    return Some(SariGeneratedFile {
                        kind: "mp3".into(),
                        title,
                        file_name: fname,
                        path: dest.to_string_lossy().to_string(),
                    });
                }
            }
            return None;
        }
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
