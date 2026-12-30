use super::{Chart, Page, group};

pub(super) const SHAPING: Page = Page {
    suite: "text-shaping",
    title: "Text shaping",
    about: "Turning characters into positioned glyphs. A test requires the same glyphs in the same \
        places from Rikka and HarfBuzz for every text here except the Korean one, where they are \
        known to differ.",
    charts: &[Chart {
        key: "shape",
        title: "Shape one text",
        about: "A label of a few words or a paragraph of one or two sentences, with the font \
            already open.",
        groups: &[
            group("latin-label", "Latin label"),
            group("cjk-label", "Japanese label"),
            group("latin", "Latin"),
            group("latin-bold", "Latin, variable bold"),
            group("latin-serif", "Latin serif"),
            group("cyrillic", "Cyrillic"),
            group("arabic", "Arabic"),
            group("urdu", "Urdu (Nastaliq)"),
            group("hebrew", "Hebrew with points"),
            group("thai", "Thai"),
            group("hangul", "Korean"),
            group("cjk", "Japanese and Chinese"),
            group("devanagari", "Hindi"),
            group("bengali", "Bengali"),
            group("tamil", "Tamil"),
            group("khmer", "Khmer"),
            group("myanmar", "Burmese"),
            group("tibetan", "Tibetan"),
            group("javanese", "Javanese"),
        ],
    }],
};

pub(super) const PARAGRAPHS: Page = Page {
    suite: "text-paragraphs",
    title: "Paragraphs",
    about: "Whole paragraphs of about 2,000 characters, from text to lines of glyphs, with the \
        same fonts in every engine.",
    charts: &[
        Chart {
            key: "shape-and-lay",
            title: "Shape and break into lines",
            about: "From a string to finished lines.",
            groups: &[
                group("shape-and-lay/latin", "English"),
                group("shape-and-lay/japanese", "Japanese"),
                group("shape-and-lay/arabic-english", "Arabic and English"),
                group("shape-and-lay/label", "Label"),
            ],
        },
        Chart {
            key: "relayout",
            title: "Break again at another width",
            about: "What resizing a window costs: the text is already shaped and only its lines \
                change.",
            groups: &[
                group("relayout/latin", "English"),
                group("relayout/japanese", "Japanese"),
                group("relayout/arabic-english", "Arabic and English"),
                group("relayout/label", "Label"),
            ],
        },
    ],
};

pub(super) const RASTER: Page = Page {
    suite: "text-raster",
    title: "Glyph rasterization",
    about: "Drawing glyphs into coverage masks on one thread. fontdue flattens every outline when \
        it opens a font, so it is compared with Rikka drawing outlines it prepared beforehand.",
    charts: &[
        Chart {
            key: "font",
            title: "From the font",
            about: "Read each outline from the font, scale it and draw it.",
            groups: &[
                group("font/inter-16", "Inter, 16 px"),
                group("font/inter-48", "Inter, 48 px"),
                group("font/inter-700-16", "Inter Bold, 16 px"),
                group("font/inter-700-48", "Inter Bold, 48 px"),
                group("font/noto-sans-cjk-16", "Noto Sans CJK, 16 px"),
                group("font/noto-sans-cjk-48", "Noto Sans CJK, 48 px"),
            ],
        },
        Chart {
            key: "prepared",
            title: "From prepared outlines",
            about: "Only scale and draw.",
            groups: &[
                group("prepared/inter-16", "Inter, 16 px"),
                group("prepared/inter-48", "Inter, 48 px"),
                group("prepared/noto-sans-cjk-16", "Noto Sans CJK, 16 px"),
                group("prepared/noto-sans-cjk-48", "Noto Sans CJK, 48 px"),
            ],
        },
    ],
};

pub(super) const FONTS: Page = Page {
    suite: "text-fonts",
    title: "Reading fonts",
    about: "Opening fonts and reading what text needs from them, for the 94 printable ASCII \
        characters and 400 ideographs.",
    charts: &[
        Chart {
            key: "parse",
            title: "Open a font",
            about: "From the bytes of the file to a font that can be asked.",
            groups: &[
                group("parse/inter", "Inter"),
                group("parse/noto-sans-cjk", "Noto Sans CJK"),
            ],
        },
        Chart {
            key: "characters",
            title: "Find the glyphs of characters",
            about: "Look every character up in the font.",
            groups: &[
                group("characters/inter", "Inter"),
                group("characters/noto-sans-cjk", "Noto Sans CJK"),
            ],
        },
        Chart {
            key: "outlines",
            title: "Read outlines",
            about: "Read the curves of every glyph, at the weight of the font.",
            groups: &[
                group("outlines/inter", "Inter"),
                group("outlines/inter-700", "Inter Bold"),
                group("outlines/noto-sans-cjk", "Noto Sans CJK"),
            ],
        },
        Chart {
            key: "advances",
            title: "Read advances",
            about: "Read how far every glyph moves the pen.",
            groups: &[
                group("advances/inter", "Inter"),
                group("advances/inter-700", "Inter Bold"),
                group("advances/noto-sans-cjk", "Noto Sans CJK"),
            ],
        },
    ],
};

pub(super) const UNICODE: Page = Page {
    suite: "text-unicode",
    title: "Unicode algorithms",
    about: "Segmentation, normalization and bidirectional order over 2,000 characters. unicode-rs \
        splits Thai without a dictionary, so it does less work there.",
    charts: &[
        Chart {
            key: "graphemes",
            title: "Grapheme clusters",
            about: "Find what a reader sees as one character.",
            groups: &[
                group("graphemes/latin", "English"),
                group("graphemes/japanese", "Japanese"),
                group("graphemes/arabic-english", "Arabic and English"),
                group("graphemes/thai", "Thai"),
                group("graphemes/hindi", "Hindi"),
                group("graphemes/emoji", "Emoji"),
                group("graphemes/decomposed", "Decomposed letters"),
            ],
        },
        Chart {
            key: "words",
            title: "Words",
            about: "Find the ends of words.",
            groups: &[
                group("words/latin", "English"),
                group("words/japanese", "Japanese"),
                group("words/arabic-english", "Arabic and English"),
                group("words/thai", "Thai"),
                group("words/hindi", "Hindi"),
                group("words/emoji", "Emoji"),
                group("words/decomposed", "Decomposed letters"),
            ],
        },
        Chart {
            key: "line-breaks",
            title: "Line breaks",
            about: "Find where lines may break.",
            groups: &[
                group("line-breaks/latin", "English"),
                group("line-breaks/japanese", "Japanese"),
                group("line-breaks/arabic-english", "Arabic and English"),
                group("line-breaks/thai", "Thai"),
                group("line-breaks/hindi", "Hindi"),
                group("line-breaks/emoji", "Emoji"),
                group("line-breaks/decomposed", "Decomposed letters"),
            ],
        },
        Chart {
            key: "nfc",
            title: "Normalize to NFC",
            about: "Compose letters and their marks.",
            groups: &[
                group("nfc/latin", "English"),
                group("nfc/japanese", "Japanese"),
                group("nfc/arabic-english", "Arabic and English"),
                group("nfc/thai", "Thai"),
                group("nfc/hindi", "Hindi"),
                group("nfc/emoji", "Emoji"),
                group("nfc/decomposed", "Decomposed letters"),
            ],
        },
        Chart {
            key: "nfd",
            title: "Normalize to NFD",
            about: "Take letters and their marks apart.",
            groups: &[
                group("nfd/latin", "English"),
                group("nfd/japanese", "Japanese"),
                group("nfd/arabic-english", "Arabic and English"),
                group("nfd/thai", "Thai"),
                group("nfd/hindi", "Hindi"),
                group("nfd/emoji", "Emoji"),
                group("nfd/decomposed", "Decomposed letters"),
            ],
        },
        Chart {
            key: "bidi",
            title: "Bidirectional order",
            about: "Give every character its embedding level.",
            groups: &[
                group("bidi/latin", "English"),
                group("bidi/japanese", "Japanese"),
                group("bidi/arabic-english", "Arabic and English"),
                group("bidi/thai", "Thai"),
                group("bidi/hindi", "Hindi"),
                group("bidi/emoji", "Emoji"),
                group("bidi/decomposed", "Decomposed letters"),
            ],
        },
    ],
};
