//! The marks of the companies behind model accounts, in their own colours.
//!
//! The pictures in `assets` come from Simple Icons 16.42.0 (CC0 1.0), filled with white because a
//! mask multiplies its picture's own colour. Antigravity's, whose colours are part of its shape,
//! comes from Lobe Icons (MIT), and OpenAI's from its own brand kit at <https://openai.com/brand/>.

use std::sync::{Arc, LazyLock};

use rikka_llm_accounts::Brand;
use rikka_ui::{
    BrandSymbol, Color, Element, IconSource, ImageSource, Length, View, palette, theme,
};
use rikka_widgets::{avatar, icon};

const CONTRAST: f32 = 2.0;
const STEPS: u8 = 10;

macro_rules! picture {
    ($file:literal) => {{
        static PICTURE: LazyLock<Arc<[u8]>> =
            LazyLock::new(|| Arc::from(*include_bytes!(concat!("../assets/", $file, ".svg"))));
        ImageSource::vector(Arc::clone(&PICTURE))
    }};
}

macro_rules! mark {
    ($file:literal) => {
        IconSource::Mask(picture!($file))
    };
}

/// The mark of `brand` in its colour, or the initials of `name` for an unknown maker.
#[must_use]
pub fn brand_mark(brand: Option<Brand>, name: &str, size: f32) -> Element {
    match brand {
        Some(brand) => icon(brand_icon(brand))
            .extent(Length::px(size))
            .color(brand_color(brand))
            .build(),
        None => avatar(name.to_owned())
            .extent(size)
            .tint(palette().text)
            .build(),
    }
}

/// The mark of `brand`, to be drawn in [`brand_color`] unless it brings its own colours.
#[must_use]
pub fn brand_icon(brand: Brand) -> IconSource {
    match brand {
        Brand::Anthropic => mark!("anthropic"),
        Brand::Antigravity => IconSource::Picture(picture!("antigravity")),
        Brand::Aws => BrandSymbol::AWS.into(),
        Brand::Claude => mark!("claude"),
        Brand::Cloudflare => mark!("cloudflare"),
        Brand::DeepSeek => mark!("deepseek"),
        Brand::Gemini => mark!("googlegemini"),
        Brand::GitHub => BrandSymbol::GITHUB.into(),
        Brand::HuggingFace => mark!("huggingface"),
        Brand::LmStudio => mark!("lmstudio"),
        Brand::Microsoft => BrandSymbol::MICROSOFT.into(),
        Brand::MiniMax => mark!("minimax"),
        Brand::Mistral => mark!("mistralai"),
        Brand::Moonshot => mark!("moonshotai"),
        Brand::Nvidia => mark!("nvidia"),
        Brand::Ollama => mark!("ollama"),
        Brand::OpenAi => mark!("openai"),
        Brand::OpenRouter => mark!("openrouter"),
        Brand::Perplexity => mark!("perplexity"),
        Brand::Proton => mark!("proton"),
        Brand::Qwen => mark!("qwen"),
        Brand::Vercel => mark!("vercel"),
    }
}

/// The colour of `brand` on the theme's surfaces: moved toward the text colour where it would
/// fade into them, and the text colour itself for brands that are black and white.
#[must_use]
pub fn brand_color(brand: Brand) -> Color {
    let ink = palette().text;
    let Some(color) = motif(brand).map(Color::hex) else {
        return ink;
    };
    let ground = theme().opaque_palette().surface;
    (0..STEPS)
        .map(|step| color.mix(ink, f32::from(step) / f32::from(STEPS)))
        .find(|color| color.contrast_ratio(ground) >= CONTRAST)
        .unwrap_or(ink)
}

fn motif(brand: Brand) -> Option<u32> {
    match brand {
        Brand::Antigravity => Some(0x31_86_FF),
        Brand::Aws => Some(0xFF_99_00),
        Brand::Claude => Some(0xD9_77_57),
        Brand::Cloudflare => Some(0xF3_80_20),
        Brand::DeepSeek => Some(0x57_86_FE),
        Brand::Gemini => Some(0x8E_75_B2),
        Brand::HuggingFace => Some(0xFF_D2_1E),
        Brand::Microsoft => Some(0x00_78_D4),
        Brand::MiniMax => Some(0xE7_35_62),
        Brand::Mistral => Some(0xFA_52_0F),
        Brand::Nvidia => Some(0x76_B9_00),
        Brand::OpenRouter => Some(0x94_A3_B8),
        Brand::Perplexity => Some(0x1F_B8_CD),
        Brand::Proton => Some(0x6D_4A_FF),
        Brand::Qwen => Some(0x08_2D_FF),
        Brand::Anthropic
        | Brand::GitHub
        | Brand::LmStudio
        | Brand::Moonshot
        | Brand::Ollama
        | Brand::OpenAi
        | Brand::Vercel => None,
    }
}
