const FRAGMENT_START: &str = "<!--StartFragment-->";
const FRAGMENT_END: &str = "<!--EndFragment-->";
const PAGE_START: &str = "<html><body>\r\n";
const PAGE_END: &str = "\r\n</body></html>";

fn header(places: [usize; 4]) -> String {
    let [page, page_end, fragment, fragment_end] = places;
    format!(
        "Version:0.9\r\nStartHTML:{page:010}\r\nEndHTML:{page_end:010}\r\n\
         StartFragment:{fragment:010}\r\nEndFragment:{fragment_end:010}\r\n"
    )
}

/// Wraps markup the way Windows programs want it.
#[must_use]
pub fn encode(markup: &str) -> Vec<u8> {
    let page = header([0; 4]).len();
    let fragment = page + PAGE_START.len() + FRAGMENT_START.len();
    let fragment_end = fragment + markup.len();
    let page_end = fragment_end + FRAGMENT_END.len() + PAGE_END.len();
    let header = header([page, page_end, fragment, fragment_end]);
    [
        &header,
        PAGE_START,
        FRAGMENT_START,
        markup,
        FRAGMENT_END,
        PAGE_END,
        "\0",
    ]
    .concat()
    .into_bytes()
}

/// The copied part of the markup, or all of it where that is not told.
#[must_use]
pub fn decode(bytes: &[u8]) -> Option<String> {
    let end = bytes.iter().position(|byte| *byte == 0);
    let bytes = &bytes[..end.unwrap_or(bytes.len())];
    let place = |key: &str| -> Option<usize> {
        let text = bytes.split(|byte| matches!(byte, b'\r' | b'\n'));
        let mut lines = text.take_while(|line| !line.starts_with(b"<"));
        let value = lines.find_map(|line| line.strip_prefix(key.as_bytes()))?;
        std::str::from_utf8(value).ok()?.trim().parse().ok()
    };
    let part = |from: &str, to: &str| bytes.get(place(from)?..place(to)?);
    let part = part("StartFragment:", "EndFragment:").or_else(|| part("StartHTML:", "EndHTML:"))?;
    Some(String::from_utf8_lossy(part).into_owned())
}
