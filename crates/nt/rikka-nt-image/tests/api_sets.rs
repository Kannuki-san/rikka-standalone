use rikka_nt_image::ApiSets;

fn schema(entries: &[(&str, usize, &str)]) -> Vec<u8> {
    const HEADER_LEN: usize = 28;
    const ENTRY_LEN: usize = 24;
    const VALUE_LEN: usize = 20;
    let values_at = HEADER_LEN + entries.len() * ENTRY_LEN;
    let mut texts = Vec::new();
    let texts_at = values_at + entries.len() * VALUE_LEN;
    let mut place = |text: &str| {
        let at = texts_at + texts.len();
        texts.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        [at, text.len() * 2]
    };
    let (mut heads, mut values) = (Vec::new(), Vec::new());
    for (index, (name, hashed, host)) in entries.iter().enumerate() {
        let [name_at, name_len] = place(name);
        let [host_at, host_len] = place(host);
        let value = values_at + index * VALUE_LEN;
        let count = usize::from(!host.is_empty());
        heads.extend([0, name_at, name_len, hashed * 2, value, count]);
        values.extend([0, 0, 0, host_at, host_len]);
    }
    let header = [6, 0, 0, entries.len(), HEADER_LEN, 0, 31];
    let words = header.into_iter().chain(heads).chain(values);
    let words = words.flat_map(|word| (word as u32).to_le_bytes());
    words.chain(texts).collect()
}

#[test]
fn interfaces_lead_to_their_libraries() {
    let bytes = schema(&[
        ("api-ms-win-crt-heap-l1-1-0", 24, "ucrtbase.dll"),
        ("ext-ms-win-missing-l1-1-0", 23, ""),
    ]);
    let sets = ApiSets::parse(&bytes).unwrap();
    for (interface, host) in [
        ("api-ms-win-crt-heap-l1-1-0.dll", Some("ucrtbase.dll")),
        ("API-MS-Win-crt-heap-l1-1-3", Some("ucrtbase.dll")),
        ("ext-ms-win-missing-l1-1-0.dll", None),
        ("api-ms-win-unknown-l1-1-0.dll", None),
        ("plain.dll", None),
    ] {
        assert_eq!(sets.host(interface), host, "{interface}");
    }
    assert!(ApiSets::is_interface("API-MS-Win-crt-heap-l1-1-0.dll"));
    assert!(!ApiSets::is_interface("apphelp.dll"));
}
