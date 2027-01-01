use rikka_llm_providers::{Backend, Endpoint};
use url::Url;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Brand {
    Anthropic,
    Antigravity,
    Aws,
    Claude,
    Cloudflare,
    DeepSeek,
    Gemini,
    GitHub,
    HuggingFace,
    LmStudio,
    Microsoft,
    MiniMax,
    Mistral,
    Moonshot,
    Nvidia,
    Ollama,
    OpenAi,
    OpenRouter,
    Perplexity,
    Proton,
    Qwen,
    Vercel,
}

const DOMAINS: [(&str, Brand); 25] = [
    ("aliyuncs.com", Brand::Qwen),
    ("amazonaws.com", Brand::Aws),
    ("anthropic.com", Brand::Anthropic),
    ("azure.com", Brand::Microsoft),
    ("cloudflare.com", Brand::Cloudflare),
    ("deepseek.com", Brand::DeepSeek),
    ("github.ai", Brand::GitHub),
    ("githubcopilot.com", Brand::GitHub),
    ("googleapis.com", Brand::Gemini),
    ("huggingface.co", Brand::HuggingFace),
    ("lmstudio.ai", Brand::LmStudio),
    ("minimax.io", Brand::MiniMax),
    ("minimaxi.com", Brand::MiniMax),
    ("mistral.ai", Brand::Mistral),
    ("moonshot.ai", Brand::Moonshot),
    ("moonshot.cn", Brand::Moonshot),
    ("nvidia.com", Brand::Nvidia),
    ("ollama.com", Brand::Ollama),
    ("openai.com", Brand::OpenAi),
    ("openrouter.ai", Brand::OpenRouter),
    ("perplexity.ai", Brand::Perplexity),
    ("proton.me", Brand::Proton),
    ("vercel.ai", Brand::Vercel),
    ("vercel.app", Brand::Vercel),
    ("vercel.sh", Brand::Vercel),
];

const LOCAL_PORTS: [(u16, Brand); 2] = [(11434, Brand::Ollama), (1234, Brand::LmStudio)];

impl Brand {
    #[must_use]
    pub fn of_backend(backend: Backend) -> Option<Brand> {
        match backend.id() {
            "anthropic" => Some(Brand::Anthropic),
            "antigravity" => Some(Brand::Antigravity),
            "claude-code" => Some(Brand::Claude),
            "codex" => Some(Brand::OpenAi),
            "lumo" => Some(Brand::Proton),
            "openrouter" => Some(Brand::OpenRouter),
            _ => None,
        }
    }

    #[must_use]
    pub fn of_endpoint(endpoint: &Endpoint) -> Option<Brand> {
        let address = Url::parse(endpoint.base()).ok()?;
        let host = address.host_str()?;
        DOMAINS
            .into_iter()
            .find(|(domain, _)| is_within(host, domain))
            .map(|(_, brand)| brand)
            .or_else(|| {
                let port = address.port()?;
                LOCAL_PORTS
                    .into_iter()
                    .find(|(local, _)| *local == port)
                    .map(|(_, brand)| brand)
            })
    }
}

fn is_within(host: &str, domain: &str) -> bool {
    host.strip_suffix(domain)
        .is_some_and(|under| under.is_empty() || under.ends_with('.'))
}
