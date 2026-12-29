//! Categorized catalog of vision and multimodal model providers for FreeDive.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ProviderTier {
    Free,
    SignIn,
    Paid,
    Local,
}

impl ProviderTier {
    pub fn label(self) -> &'static str {
        match self {
            Self::Free => "FREE API",
            Self::SignIn => "SIGN-IN",
            Self::Paid => "PAID / CREDITS",
            Self::Local => "LOCAL · OFFLINE",
        }
    }

    pub fn short(self) -> &'static str {
        match self {
            Self::Free => "FREE",
            Self::SignIn => "SIGN-IN",
            Self::Paid => "PAID",
            Self::Local => "LOCAL",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct ProviderMeta {
    pub id: &'static str,
    pub name: &'static str,
    pub default_model: &'static str,
    pub tier: ProviderTier,
    pub base_url: &'static str,
    pub signup_url: &'static str,
    pub auth_label: &'static str,
    pub note: &'static str,
    pub supports_signin: bool,
    pub supports_keyless: bool,
    pub custom_url: bool,
    pub cloud_catalog: bool,
    pub vision_ready: bool,
}

pub const CATALOG: &[ProviderMeta] = &[
    // ── Free API Tier (Vision & Multimodal) ──────────────────────────────────
    ProviderMeta {
        id: "gemini",
        name: "Gemini (Google AI Studio)",
        default_model: "gemini-3.5-flash-lite",
        tier: ProviderTier::Free,
        base_url: "",
        signup_url: "https://aistudio.google.com/api-keys",
        auth_label: "Get free Gemini key (Google Sign-in)",
        note: "Permanent free tier · native image, audio & video · RPM/RPD capped.",
        supports_signin: true,
        supports_keyless: false,
        custom_url: false,
        cloud_catalog: false,
        vision_ready: true,
    },
    ProviderMeta {
        id: "openrouter",
        name: "OpenRouter (:free vision pool)",
        default_model: "openrouter/free",
        tier: ProviderTier::Free,
        base_url: "",
        signup_url: "https://openrouter.ai/keys",
        auth_label: "Get OpenRouter key",
        note: "Rotating :free vision models · 50 req/day free (1,000/day after $10 credit) · supports OAuth sign-in.",
        supports_signin: true,
        supports_keyless: false,
        custom_url: false,
        cloud_catalog: true,
        vision_ready: true,
    },
    ProviderMeta {
        id: "groq",
        name: "Groq (LPU · Ultra-fast)",
        default_model: "qwen/qwen3.8-27b",
        tier: ProviderTier::Free,
        base_url: "",
        signup_url: "https://console.groq.com/keys",
        auth_label: "Get free Groq key",
        note: "Permanent free tier · no card required · Qwen 3.8 27B vision + Whisper audio.",
        supports_signin: false,
        supports_keyless: false,
        custom_url: false,
        cloud_catalog: true,
        vision_ready: true,
    },
    ProviderMeta {
        id: "mistral",
        name: "Mistral AI (La Plateforme)",
        default_model: "pixtral-12b-2409",
        tier: ProviderTier::Free,
        base_url: "",
        signup_url: "https://console.mistral.ai/api-keys",
        auth_label: "Get free Mistral key",
        note: "Free Experiment mode · ~1 req/s · no card required · Pixtral & Mistral vision.",
        supports_signin: false,
        supports_keyless: false,
        custom_url: false,
        cloud_catalog: true,
        vision_ready: true,
    },
    ProviderMeta {
        id: "nvidia",
        name: "NVIDIA NIM",
        default_model: "mistralai/pixtral-12b-2409",
        tier: ProviderTier::Free,
        base_url: "",
        signup_url: "https://build.nvidia.com/explore/discover",
        auth_label: "Get free NVIDIA API key",
        note: "Free developer API credits (nvapi-…) · no card required · RPM capped.",
        supports_signin: false,
        supports_keyless: false,
        custom_url: false,
        cloud_catalog: true,
        vision_ready: true,
    },
    ProviderMeta {
        id: "zhipu",
        name: "Z.ai / Zhipu GLM",
        default_model: "glm-4.6v-flash",
        tier: ProviderTier::Free,
        base_url: "",
        signup_url: "https://z.ai/manage-apikey/apikey-list",
        auth_label: "Get free Z.ai key",
        note: "Free GLM-4.6V-Flash vision tier · concurrency limited.",
        supports_signin: false,
        supports_keyless: false,
        custom_url: false,
        cloud_catalog: true,
        vision_ready: true,
    },
    ProviderMeta {
        id: "siliconflow",
        name: "SiliconFlow",
        default_model: "Qwen/Qwen2-VL-7B-Instruct",
        tier: ProviderTier::Free,
        base_url: "",
        signup_url: "https://cloud.siliconflow.com/account/ak",
        auth_label: "Get free SiliconFlow key",
        note: "Free open-weight VLM tiers (Qwen-VL / InternVL) + signup credits.",
        supports_signin: false,
        supports_keyless: false,
        custom_url: false,
        cloud_catalog: true,
        vision_ready: true,
    },
    ProviderMeta {
        id: "cloudflare",
        name: "Cloudflare Workers AI",
        default_model: "@cf/meta/llama-4-scout-17b-16e-instruct",
        tier: ProviderTier::Free,
        base_url: "https://api.cloudflare.com/client/v4/accounts/ACCOUNT_ID/ai/v1",
        signup_url: "https://dash.cloudflare.com/?to=/:account/ai/workers-ai",
        auth_label: "Get Cloudflare API token",
        note: "10,000 Neurons/day free · replace ACCOUNT_ID in base URL with your account ID.",
        supports_signin: false,
        supports_keyless: false,
        custom_url: true,
        cloud_catalog: false,
        vision_ready: true,
    },
    ProviderMeta {
        id: "pollinations",
        name: "Pollinations.ai",
        default_model: "openai/gpt-5.4-nano",
        tier: ProviderTier::Free,
        base_url: "",
        signup_url: "https://enter.pollinations.ai/keys",
        auth_label: "Get free Pollinations key",
        note: "Free OpenAI-compatible vision endpoint · get a free API key at enter.pollinations.ai/keys for streaming.",
        supports_signin: false,
        supports_keyless: false,
        custom_url: false,
        cloud_catalog: true,
        vision_ready: true,
    },
    ProviderMeta {
        id: "cohere",
        name: "Cohere (Trial Key)",
        default_model: "command-a-vision-07-2025",
        tier: ProviderTier::Free,
        base_url: "",
        signup_url: "https://dashboard.cohere.com/api-keys",
        auth_label: "Get free Cohere trial key",
        note: "Free Trial key for evaluation · Command A Vision (strict RPM cap).",
        supports_signin: false,
        supports_keyless: false,
        custom_url: false,
        cloud_catalog: true,
        vision_ready: true,
    },
    ProviderMeta {
        id: "dashscope",
        name: "Alibaba Qwen (DashScope)",
        default_model: "qwen-vl-plus",
        tier: ProviderTier::Free,
        base_url: "",
        signup_url: "https://modelstudio.console.alibabacloud.com/",
        auth_label: "Get DashScope key (1M free tokens)",
        note: "New international accounts get 1M free trial tokens · Qwen-VL native vision.",
        supports_signin: false,
        supports_keyless: false,
        custom_url: false,
        cloud_catalog: true,
        vision_ready: true,
    },
    ProviderMeta {
        id: "modelscope",
        name: "ModelScope (Free Inference)",
        default_model: "Qwen/Qwen2.5-VL-7B-Instruct",
        tier: ProviderTier::Free,
        base_url: "",
        signup_url: "https://modelscope.cn/my/myaccesstoken",
        auth_label: "Get ModelScope token",
        note: "Free serverless VLM inference quotas (account verification may apply).",
        supports_signin: false,
        supports_keyless: false,
        custom_url: false,
        cloud_catalog: true,
        vision_ready: true,
    },
    // ── Sign-in (No API key required) ────────────────────────────────────────
    ProviderMeta {
        id: "chatgpt",
        name: "ChatGPT · Codex CLI",
        default_model: "",
        tier: ProviderTier::SignIn,
        base_url: "",
        signup_url: "https://chatgpt.com/",
        auth_label: "Open ChatGPT",
        note: "Uses your Codex CLI login (turn-based screenshots; no API key required).",
        supports_signin: true,
        supports_keyless: true,
        custom_url: false,
        cloud_catalog: false,
        vision_ready: true,
    },
    // ── Paid APIs / Trial Credits ────────────────────────────────────────────
    ProviderMeta {
        id: "openai",
        name: "OpenAI",
        default_model: "gpt-4o-mini",
        tier: ProviderTier::Paid,
        base_url: "",
        signup_url: "https://platform.openai.com/api-keys",
        auth_label: "Get OpenAI key",
        note: "Paid API · also enables OpenAI Realtime Live Stream Mode.",
        supports_signin: false,
        supports_keyless: false,
        custom_url: false,
        cloud_catalog: false,
        vision_ready: true,
    },
    ProviderMeta {
        id: "anthropic",
        name: "Anthropic (Claude)",
        default_model: "claude-sonnet-4-5",
        tier: ProviderTier::Paid,
        base_url: "",
        signup_url: "https://console.anthropic.com/settings/keys",
        auth_label: "Get Anthropic key",
        note: "Paid API · strong screenshot & UI reasoning.",
        supports_signin: false,
        supports_keyless: false,
        custom_url: false,
        cloud_catalog: false,
        vision_ready: true,
    },
    ProviderMeta {
        id: "deepseek",
        name: "DeepSeek",
        default_model: "deepseek-flash",
        tier: ProviderTier::Paid,
        base_url: "",
        signup_url: "https://platform.deepseek.com/api_keys",
        auth_label: "Get DeepSeek key",
        note: "Low-cost paid API · verify image input support on selected model.",
        supports_signin: false,
        supports_keyless: false,
        custom_url: false,
        cloud_catalog: false,
        vision_ready: false,
    },
    ProviderMeta {
        id: "vercel",
        name: "Vercel AI Gateway",
        default_model: "google/gemini-3.1-flash-lite",
        tier: ProviderTier::Paid,
        base_url: "",
        signup_url: "https://vercel.com/dashboard",
        auth_label: "Open Vercel dashboard",
        note: "Unified paid gateway across multiple vision model providers.",
        supports_signin: false,
        supports_keyless: false,
        custom_url: false,
        cloud_catalog: false,
        vision_ready: true,
    },
    ProviderMeta {
        id: "xai",
        name: "xAI (Grok)",
        default_model: "grok-2-vision-1212",
        tier: ProviderTier::Paid,
        base_url: "",
        signup_url: "https://console.x.ai/",
        auth_label: "Get xAI key",
        note: "Paid API (no permanent free tier) · Grok vision models.",
        supports_signin: false,
        supports_keyless: false,
        custom_url: false,
        cloud_catalog: true,
        vision_ready: true,
    },
    ProviderMeta {
        id: "together",
        name: "Together AI",
        default_model: "meta-llama/Llama-4-Scout-17B-16E-Instruct",
        tier: ProviderTier::Paid,
        base_url: "",
        signup_url: "https://api.together.ai/settings/api-keys",
        auth_label: "Get Together AI key",
        note: "Paid + trial signup credits · fast serverless Llama/Qwen vision.",
        supports_signin: false,
        supports_keyless: false,
        custom_url: false,
        cloud_catalog: true,
        vision_ready: true,
    },
    ProviderMeta {
        id: "fireworks",
        name: "Fireworks AI",
        default_model: "accounts/fireworks/models/llama4-scout-instruct-basic",
        tier: ProviderTier::Paid,
        base_url: "",
        signup_url: "https://fireworks.ai/account/api-keys",
        auth_label: "Get Fireworks key",
        note: "Paid + small trial balance · fast open-weight vision inference.",
        supports_signin: false,
        supports_keyless: false,
        custom_url: false,
        cloud_catalog: true,
        vision_ready: true,
    },
    ProviderMeta {
        id: "sambanova",
        name: "SambaNova Cloud",
        default_model: "Llama-4-Scout-17B-16E-Instruct",
        tier: ProviderTier::Paid,
        base_url: "",
        signup_url: "https://cloud.sambanova.ai/apis",
        auth_label: "Get SambaNova key",
        note: "Trial credit tier · fast Llama 4 Scout vision.",
        supports_signin: false,
        supports_keyless: false,
        custom_url: false,
        cloud_catalog: true,
        vision_ready: true,
    },
    ProviderMeta {
        id: "cerebras",
        name: "Cerebras",
        default_model: "llama-3.3-70b",
        tier: ProviderTier::Paid,
        base_url: "",
        signup_url: "https://cloud.cerebras.ai/",
        auth_label: "Get Cerebras key",
        note: "$5 trial credit (card required) · ultra-fast text reasoning.",
        supports_signin: false,
        supports_keyless: false,
        custom_url: false,
        cloud_catalog: true,
        vision_ready: false,
    },
    ProviderMeta {
        id: "hyperbolic",
        name: "Hyperbolic",
        default_model: "Qwen/Qwen2.5-VL-7B-Instruct",
        tier: ProviderTier::Paid,
        base_url: "",
        signup_url: "https://app.hyperbolic.xyz/settings",
        auth_label: "Get Hyperbolic key",
        note: "Trial credits + paid · Qwen-VL serverless inference.",
        supports_signin: false,
        supports_keyless: false,
        custom_url: false,
        cloud_catalog: true,
        vision_ready: true,
    },
    ProviderMeta {
        id: "deepinfra",
        name: "DeepInfra",
        default_model: "Qwen/Qwen3-VL-30B-A3B-Instruct",
        tier: ProviderTier::Paid,
        base_url: "",
        signup_url: "https://deepinfra.com/dash/api_keys",
        auth_label: "Get DeepInfra key",
        note: "Low-cost pay-as-you-go · Qwen3-VL, Gemma 4, and Llama 4 Scout vision.",
        supports_signin: false,
        supports_keyless: false,
        custom_url: false,
        cloud_catalog: true,
        vision_ready: true,
    },
    ProviderMeta {
        id: "novita",
        name: "Novita AI",
        default_model: "qwen/qwen3-vl-plus",
        tier: ProviderTier::Paid,
        base_url: "",
        signup_url: "https://novita.ai/settings/key-management",
        auth_label: "Get Novita key",
        note: "Trial credits + pay-as-you-go · Qwen3-VL Plus & open vision catalog.",
        supports_signin: false,
        supports_keyless: false,
        custom_url: false,
        cloud_catalog: true,
        vision_ready: true,
    },
    ProviderMeta {
        id: "huggingface",
        name: "Hugging Face Router",
        default_model: "Qwen/Qwen3-VL-8B-Instruct",
        tier: ProviderTier::Paid,
        base_url: "",
        signup_url: "https://huggingface.co/settings/tokens",
        auth_label: "Get HF token",
        note: "Requires HF PRO or prepaid credits (free inference tier removed).",
        supports_signin: false,
        supports_keyless: false,
        custom_url: false,
        cloud_catalog: true,
        vision_ready: true,
    },
    ProviderMeta {
        id: "venice",
        name: "Venice AI (Privacy)",
        default_model: "mistral-small-3-2-24b-instruct",
        tier: ProviderTier::Paid,
        base_url: "",
        signup_url: "https://venice.ai/settings/api",
        auth_label: "Get Venice key",
        note: "Privacy-first open-weight API · vision capable.",
        supports_signin: false,
        supports_keyless: false,
        custom_url: false,
        cloud_catalog: true,
        vision_ready: true,
    },
    ProviderMeta {
        id: "requesty",
        name: "Requesty Gateway",
        default_model: "google/gemini-2.5-flash",
        tier: ProviderTier::Paid,
        base_url: "",
        signup_url: "https://app.requesty.ai/api-keys",
        auth_label: "Get Requesty key",
        note: "Unified router across 600+ models with spend caps.",
        supports_signin: false,
        supports_keyless: false,
        custom_url: false,
        cloud_catalog: true,
        vision_ready: true,
    },
    ProviderMeta {
        id: "moonshot",
        name: "Moonshot / Kimi",
        default_model: "moonshot-v1-8k-vision-preview",
        tier: ProviderTier::Paid,
        base_url: "",
        signup_url: "https://platform.moonshot.ai/console/api-keys",
        auth_label: "Get Moonshot key",
        note: "Paid API (min $1 top-up) · Kimi vision preview models.",
        supports_signin: false,
        supports_keyless: false,
        custom_url: false,
        cloud_catalog: true,
        vision_ready: true,
    },
    // ── Local / Self-Hosted (100% Free, Offline) ─────────────────────────────
    ProviderMeta {
        id: "embedded_local",
        name: "Built-in Local Engine (llama-server)",
        default_model: "smolvlm-500m",
        tier: ProviderTier::Local,
        base_url: "http://127.0.0.1:8088/v1",
        signup_url: "https://github.com/ggml-org/llama.cpp",
        auth_label: "About llama.cpp",
        note: "100% free & offline managed llama-server + libmtmd · 0% idle CPU until started.",
        supports_signin: false,
        supports_keyless: true,
        custom_url: true,
        cloud_catalog: false,
        vision_ready: true,
    },
    ProviderMeta {
        id: "ollama",
        name: "Ollama (Local)",
        default_model: "",
        tier: ProviderTier::Local,
        base_url: "http://localhost:11434/v1",
        signup_url: "https://ollama.com/library",
        auth_label: "Browse Ollama vision models",
        note: "100% free & offline on your PC · no API key needed.",
        supports_signin: false,
        supports_keyless: true,
        custom_url: true,
        cloud_catalog: false,
        vision_ready: true,
    },
    ProviderMeta {
        id: "lmstudio",
        name: "LM Studio (Local)",
        default_model: "",
        tier: ProviderTier::Local,
        base_url: "http://localhost:1234/v1",
        signup_url: "https://lmstudio.ai/",
        auth_label: "Open LM Studio",
        note: "100% free & offline desktop model server.",
        supports_signin: false,
        supports_keyless: true,
        custom_url: true,
        cloud_catalog: false,
        vision_ready: true,
    },
    ProviderMeta {
        id: "vllm",
        name: "vLLM (Local)",
        default_model: "",
        tier: ProviderTier::Local,
        base_url: "http://localhost:8000/v1",
        signup_url: "https://docs.vllm.ai/",
        auth_label: "Open vLLM docs",
        note: "100% free self-hosted OpenAI-compatible server.",
        supports_signin: false,
        supports_keyless: true,
        custom_url: true,
        cloud_catalog: false,
        vision_ready: true,
    },
    ProviderMeta {
        id: "openai-compatible",
        name: "OpenAI-compatible (Custom)",
        default_model: "",
        tier: ProviderTier::Local,
        base_url: "http://localhost:8000/v1",
        signup_url: "",
        auth_label: "",
        note: "Connect any custom OpenAI-compatible vision server.",
        supports_signin: false,
        supports_keyless: true,
        custom_url: true,
        cloud_catalog: false,
        vision_ready: true,
    },
];

#[derive(Clone, Copy, Debug)]
pub struct OllamaModelEntry {
    pub tag: &'static str,
    pub label: &'static str,
    pub category: &'static str,
    pub size_gb: f32,
    pub min_ram_gb: f32,
    pub min_vram_gb: f32,
    pub vision: bool,
    pub note: &'static str,
    pub con: &'static str,
}

pub const OLLAMA_CATEGORIES: &[&str] = &[
    "Best for PC",
    "Installed",
    "Vision & GUI",
    "Text & Code",
    "All",
];

pub const OLLAMA_MODELS: &[OllamaModelEntry] = &[
    // Vision & GUI (multimodal — can see screenshots for FreeDive desktop control)
    OllamaModelEntry { tag: "moondream", label: "Moondream 1.8B", category: "Vision & GUI", size_gb: 1.7, min_ram_gb: 4.0, min_vram_gb: 2.0, vision: true, note: "Ultra-light screen Q&A", con: "Weak on dense UIs and multi-step clicks" },
    OllamaModelEntry { tag: "granite3.2-vision:2b", label: "Granite 3.2 Vision 2B", category: "Vision & GUI", size_gb: 2.4, min_ram_gb: 6.0, min_vram_gb: 3.0, vision: true, note: "Compact document & UI OCR", con: "Limited complex reasoning" },
    OllamaModelEntry { tag: "qwen2.5vl:3b", label: "Qwen2.5-VL 3B", category: "Vision & GUI", size_gb: 3.2, min_ram_gb: 6.0, min_vram_gb: 4.0, vision: true, note: "Sharp UI grounding on light PCs", con: "Slower than Cloud AI on CPU-only" },
    OllamaModelEntry { tag: "qwen3-vl:4b", label: "Qwen3-VL 4B", category: "Vision & GUI", size_gb: 3.3, min_ram_gb: 8.0, min_vram_gb: 4.0, vision: true, note: "Best compact desktop GUI vision model", con: "Smaller brain than Cloud AI; ~4–7s/step on CPU" },
    OllamaModelEntry { tag: "gemma3:4b", label: "Gemma 3 4B", category: "Vision & GUI", size_gb: 3.3, min_ram_gb: 8.0, min_vram_gb: 4.0, vision: true, note: "Strong general vision & reasoning", con: "Less precise UI click coordinates than Qwen-VL" },
    OllamaModelEntry { tag: "gemma3:4b-it-qat", label: "Gemma 3 4B QAT", category: "Vision & GUI", size_gb: 4.0, min_ram_gb: 8.0, min_vram_gb: 5.0, vision: true, note: "Quantization-aware 4-bit vision", con: "Larger download than standard 4B" },
    OllamaModelEntry { tag: "llava:7b", label: "LLaVA 7B", category: "Vision & GUI", size_gb: 4.7, min_ram_gb: 10.0, min_vram_gb: 6.0, vision: true, note: "Classic open VLM", con: "Older architecture; weaker OCR than Qwen-VL" },
    OllamaModelEntry { tag: "minicpm-v:8b", label: "MiniCPM-V 8B", category: "Vision & GUI", size_gb: 5.5, min_ram_gb: 12.0, min_vram_gb: 6.0, vision: true, note: "High-res screenshot OCR", con: "Slow on CPU-only PCs" },
    OllamaModelEntry { tag: "qwen2.5vl:7b", label: "Qwen2.5-VL 7B", category: "Vision & GUI", size_gb: 6.0, min_ram_gb: 12.0, min_vram_gb: 6.0, vision: true, note: "Top mid-tier desktop GUI grounding", con: "Needs 6+ GB GPU VRAM for snappy speed" },
    OllamaModelEntry { tag: "qwen3-vl:8b", label: "Qwen3-VL 8B", category: "Vision & GUI", size_gb: 6.1, min_ram_gb: 12.0, min_vram_gb: 8.0, vision: true, note: "Strong multi-step GUI reasoning", con: "Slow on CPU; best with 8+ GB GPU" },
    OllamaModelEntry { tag: "llama3.2-vision:11b", label: "Llama 3.2 Vision 11B", category: "Vision & GUI", size_gb: 7.9, min_ram_gb: 16.0, min_vram_gb: 8.0, vision: true, note: "Meta multimodal vision", con: "Heavy memory footprint; needs GPU" },
    OllamaModelEntry { tag: "gemma3:12b", label: "Gemma 3 12B", category: "Vision & GUI", size_gb: 8.1, min_ram_gb: 16.0, min_vram_gb: 10.0, vision: true, note: "High-accuracy multi-step planning", con: "Needs 10+ GB VRAM for real-time use" },
    OllamaModelEntry { tag: "gemma3:12b-it-qat", label: "Gemma 3 12B QAT", category: "Vision & GUI", size_gb: 8.9, min_ram_gb: 16.0, min_vram_gb: 10.0, vision: true, note: "Near-BF16 vision & planning", con: "Heavy download & VRAM requirement" },
    OllamaModelEntry { tag: "mistral-small3.1:24b", label: "Mistral Small 3.1 24B", category: "Vision & GUI", size_gb: 15.0, min_ram_gb: 24.0, min_vram_gb: 16.0, vision: true, note: "Fast 24B vision + tool calling", con: "Requires 16+ GB VRAM / 24+ GB RAM" },
    OllamaModelEntry { tag: "gemma3:27b", label: "Gemma 3 27B", category: "Vision & GUI", size_gb: 17.0, min_ram_gb: 32.0, min_vram_gb: 18.0, vision: true, note: "Workstation multimodal planning", con: "Workstation GPU required (18+ GB VRAM)" },
    OllamaModelEntry { tag: "qwen2.5vl:32b", label: "Qwen2.5-VL 32B", category: "Vision & GUI", size_gb: 21.0, min_ram_gb: 32.0, min_vram_gb: 24.0, vision: true, note: "Heavyweight GUI & agent reasoning", con: "Requires 24+ GB VRAM" },
    OllamaModelEntry { tag: "qwen2.5vl:72b", label: "Qwen2.5-VL 72B", category: "Vision & GUI", size_gb: 49.0, min_ram_gb: 64.0, min_vram_gb: 48.0, vision: true, note: "Flagship open vision model", con: "Server/workstation hardware only" },
    OllamaModelEntry { tag: "llama4:scout", label: "Llama 4 Scout (MoE)", category: "Vision & GUI", size_gb: 67.0, min_ram_gb: 64.0, min_vram_gb: 64.0, vision: true, note: "Native multimodal MoE flagship", con: "Requires 64+ GB RAM/VRAM" },

    // Text & Code (non-vision)
    OllamaModelEntry { tag: "qwen3:1.7b", label: "Qwen 3 1.7B", category: "Text & Code", size_gb: 1.4, min_ram_gb: 4.0, min_vram_gb: 2.0, vision: false, note: "Ultra-fast lightweight chat", con: "Text-only — cannot see screenshots" },
    OllamaModelEntry { tag: "smollm2:1.7b", label: "SmolLM2 1.7B", category: "Text & Code", size_gb: 1.8, min_ram_gb: 4.0, min_vram_gb: 2.0, vision: false, note: "Tiny CPU text assistant", con: "Text-only — cannot see screenshots" },
    OllamaModelEntry { tag: "llama3.2:3b", label: "Llama 3.2 3B", category: "Text & Code", size_gb: 2.0, min_ram_gb: 6.0, min_vram_gb: 3.0, vision: false, note: "Snappy general 3B assistant", con: "Text-only — cannot see screenshots" },
    OllamaModelEntry { tag: "phi4-mini:3.8b", label: "Phi-4 Mini 3.8B", category: "Text & Code", size_gb: 2.5, min_ram_gb: 6.0, min_vram_gb: 3.0, vision: false, note: "Strong logic & instructions", con: "Text-only — cannot see screenshots" },
    OllamaModelEntry { tag: "qwen3:4b", label: "Qwen 3 4B", category: "Text & Code", size_gb: 2.6, min_ram_gb: 8.0, min_vram_gb: 4.0, vision: false, note: "Punchy 4B with thinking mode", con: "Text-only — cannot see screenshots" },
    OllamaModelEntry { tag: "mistral:7b", label: "Mistral 7B", category: "Text & Code", size_gb: 4.1, min_ram_gb: 10.0, min_vram_gb: 6.0, vision: false, note: "Reliable fast 7B assistant", con: "Text-only — cannot see screenshots" },
    OllamaModelEntry { tag: "deepseek-r1:7b", label: "DeepSeek-R1 7B", category: "Text & Code", size_gb: 4.7, min_ram_gb: 10.0, min_vram_gb: 6.0, vision: false, note: "Chain-of-thought reasoning", con: "Text-only; slower thinking output" },
    OllamaModelEntry { tag: "qwen2.5-coder:7b", label: "Qwen2.5-Coder 7B", category: "Text & Code", size_gb: 4.7, min_ram_gb: 10.0, min_vram_gb: 6.0, vision: false, note: "Fast local code generation", con: "Text-only — cannot see screenshots" },
    OllamaModelEntry { tag: "llama3.1:8b", label: "Llama 3.1 8B", category: "Text & Code", size_gb: 4.9, min_ram_gb: 12.0, min_vram_gb: 6.0, vision: false, note: "Strong tool calling & 128K ctx", con: "Text-only — cannot see screenshots" },
    OllamaModelEntry { tag: "deepseek-r1:8b", label: "DeepSeek-R1 8B", category: "Text & Code", size_gb: 4.9, min_ram_gb: 12.0, min_vram_gb: 6.0, vision: false, note: "Llama-distilled reasoning", con: "Text-only — cannot see screenshots" },
    OllamaModelEntry { tag: "qwen3:8b", label: "Qwen 3 8B", category: "Text & Code", size_gb: 5.2, min_ram_gb: 12.0, min_vram_gb: 6.0, vision: false, note: "Great all-around 8B chat", con: "Text-only — cannot see screenshots" },
    OllamaModelEntry { tag: "deepseek-r1:14b", label: "DeepSeek-R1 14B", category: "Text & Code", size_gb: 9.0, min_ram_gb: 16.0, min_vram_gb: 10.0, vision: false, note: "Strong step-by-step reasoning", con: "Text-only; slow without 10+ GB GPU" },
    OllamaModelEntry { tag: "qwen2.5-coder:14b", label: "Qwen2.5-Coder 14B", category: "Text & Code", size_gb: 9.0, min_ram_gb: 16.0, min_vram_gb: 10.0, vision: false, note: "High-accuracy local coding", con: "Text-only; slow without 10+ GB GPU" },
    OllamaModelEntry { tag: "phi4:14b", label: "Phi-4 14B", category: "Text & Code", size_gb: 9.1, min_ram_gb: 16.0, min_vram_gb: 10.0, vision: false, note: "Microsoft 14B STEM reasoning", con: "Text-only; needs 10+ GB VRAM" },
    OllamaModelEntry { tag: "qwen3:14b", label: "Qwen 3 14B", category: "Text & Code", size_gb: 9.3, min_ram_gb: 16.0, min_vram_gb: 10.0, vision: false, note: "High-quality 14B assistant", con: "Text-only; needs 10+ GB VRAM" },
    OllamaModelEntry { tag: "devstral:24b", label: "Devstral 24B", category: "Text & Code", size_gb: 14.0, min_ram_gb: 24.0, min_vram_gb: 16.0, vision: false, note: "Agentic software engineering", con: "Text-only; 16+ GB VRAM needed" },
    OllamaModelEntry { tag: "qwen3:32b", label: "Qwen 3 32B", category: "Text & Code", size_gb: 20.0, min_ram_gb: 32.0, min_vram_gb: 24.0, vision: false, note: "Workstation dense 32B", con: "Text-only; 24+ GB VRAM needed" },
    OllamaModelEntry { tag: "deepseek-r1:32b", label: "DeepSeek-R1 32B", category: "Text & Code", size_gb: 20.0, min_ram_gb: 32.0, min_vram_gb: 24.0, vision: false, note: "Heavyweight local reasoning", con: "Text-only; 24+ GB VRAM needed" },
    OllamaModelEntry { tag: "llama3.3:70b", label: "Llama 3.3 70B", category: "Text & Code", size_gb: 43.0, min_ram_gb: 64.0, min_vram_gb: 48.0, vision: false, note: "Flagship 70B instruction model", con: "Text-only; server hardware only" },
    OllamaModelEntry { tag: "deepseek-r1:70b", label: "DeepSeek-R1 70B", category: "Text & Code", size_gb: 43.0, min_ram_gb: 64.0, min_vram_gb: 48.0, vision: false, note: "Flagship 70B reasoning", con: "Text-only; server hardware only" },
];

#[allow(dead_code)]
pub const OLLAMA_VISION_MODELS: &[(&str, &str, &str)] = &[
    // (ollama_tag, display_label, tier_note)
    ("moondream", "Moondream (1.8B · 1.7 GB)", "Light / CPU · fastest screen Q&A"),
    ("granite3.2-vision:2b", "Granite 3.2 Vision (2B · 2.4 GB)", "Light / CPU · compact document & UI OCR"),
    ("qwen2.5vl:3b", "Qwen2.5-VL (3B · 3.2 GB)", "Light / CPU · sharp UI & text reading"),
    ("qwen3-vl:4b", "Qwen3-VL (4B · 3.3 GB)", "Light / CPU · next-gen compact GUI vision"),
    ("gemma3:4b", "Gemma 3 (4B · 3.3 GB)", "Light / CPU · strong general vision"),
    ("gemma3:4b-it-qat", "Gemma 3 QAT (4B · 4.0 GB)", "Light / CPU · near-BF16 quality at 4-bit"),
    ("llava:7b", "LLaVA (7B · 4.7 GB)", "Mid GPU (6–8 GB) · classic open VLM"),
    ("qwen2.5vl:7b", "Qwen2.5-VL (7B · 6.0 GB)", "Mid GPU (6–8 GB) · strong desktop grounding"),
    ("qwen3-vl:8b", "Qwen3-VL (8B · 6.1 GB)", "Mid GPU (8 GB) · multi-step GUI reasoning"),
    ("minicpm-v:8b", "MiniCPM-V (8B · 5.5 GB)", "Mid GPU (6–8 GB) · high-res screenshot OCR"),
    ("llama3.2-vision:11b", "Llama 3.2 Vision (11B · 7.9 GB)", "Mid-High GPU (8–12 GB) · Meta multimodal"),
    ("gemma3:12b", "Gemma 3 (12B · 8.1 GB)", "Strong PC (12+ GB) · multi-step planning"),
    ("gemma3:12b-it-qat", "Gemma 3 QAT (12B · 8.9 GB)", "Strong PC (12+ GB) · near-BF16 vision & planning"),
    ("gemma3:27b", "Gemma 3 (27B · 17 GB)", "Strong PC (16–24 GB) · workstation vision"),
    ("gemma3:27b-it-qat", "Gemma 3 QAT (27B · 18 GB)", "Strong PC (18–24 GB) · near-BF16 workstation vision"),
    ("qwen2.5vl:32b", "Qwen2.5-VL (32B · 21 GB)", "Strong PC (24+ GB) · heavyweight GUI reasoning"),
    ("qwen2.5vl:72b", "Qwen2.5-VL (72B · 49 GB)", "Workstation (48+ GB) · flagship open VLM"),
    ("llama4:scout", "Llama 4 Scout (MoE · 67 GB)", "Workstation (64+ GB) · native multimodal MoE"),
];

/// Pick the best Vision Ollama model tag for the user's scanned RAM/VRAM.
pub fn recommend_ollama_tag(ram_gb: f32, vram_gb: f32) -> &'static str {
    if vram_gb >= 22.0 {
        "qwen2.5vl:32b"
    } else if vram_gb >= 16.0 {
        "gemma3:27b"
    } else if vram_gb >= 10.0 {
        "gemma3:12b"
    } else if vram_gb >= 6.0 {
        "qwen2.5vl:7b"
    } else if ram_gb >= 10.0 {
        "qwen3-vl:4b"
    } else if ram_gb >= 6.0 {
        "qwen2.5vl:3b"
    } else {
        "moondream"
    }
}

/// Hardware fit tier for an Ollama model: (badge_text, fits_comfortably, too_large).
pub fn ollama_fit(m: &OllamaModelEntry, ram_gb: f32, vram_gb: f32) -> (&'static str, bool, bool) {
    if ram_gb <= 0.1 && vram_gb <= 0.1 {
        return ("Unknown PC", true, false);
    }
    if vram_gb >= m.min_vram_gb {
        return ("GPU Fast", true, false);
    }
    if ram_gb >= m.min_ram_gb * 1.25 {
        return ("Fits CPU", true, false);
    }
    if ram_gb >= m.min_ram_gb {
        return ("Tight", false, false);
    }
    ("Too large", false, true)
}

pub fn find(id: &str) -> Option<&'static ProviderMeta> {
    CATALOG.iter().find(|p| p.id == id)
}

pub fn default_base_url(id: &str) -> &'static str {
    find(id).map_or("", |p| p.base_url)
}

pub fn is_local_server(id: &str) -> bool {
    matches!(find(id).map(|p| p.tier), Some(ProviderTier::Local))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_ids_are_unique_and_grouped() {
        let mut seen = std::collections::HashSet::new();
        let mut counts = (0usize, 0usize, 0usize, 0usize);
        for p in CATALOG {
            assert!(seen.insert(p.id), "duplicate provider id: {}", p.id);
            match p.tier {
                ProviderTier::Free => counts.0 += 1,
                ProviderTier::SignIn => counts.1 += 1,
                ProviderTier::Paid => counts.2 += 1,
                ProviderTier::Local => counts.3 += 1,
            }
        }
        assert!(counts.0 >= 10, "expected broad free API catalog");
        assert!(counts.1 >= 1, "expected sign-in provider");
        assert!(counts.2 >= 10, "expected paid provider catalog");
        assert!(counts.3 >= 4, "expected local provider catalog");
    }
}
