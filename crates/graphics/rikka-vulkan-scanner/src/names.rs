const VENDORS: [&str; 26] = [
    "KHR",
    "EXT",
    "NVX",
    "NV",
    "AMDX",
    "AMD",
    "ARM",
    "QCOM",
    "QNX",
    "INTEL",
    "GOOGLE",
    "GGP",
    "VALVE",
    "LUNARG",
    "HUAWEI",
    "ANDROID",
    "FUCHSIA",
    "IMG",
    "MESA",
    "MSFT",
    "NN",
    "MVK",
    "SEC",
    "OHOS",
    "MTK",
    "BYTEDANCE",
];

const KEYWORDS: [&str; 5] = ["type", "ref", "match", "move", "fn"];

/// The name without the vendor at its end, and that vendor.
pub(crate) fn split_vendor(name: &str) -> (&str, &str) {
    let vendor = VENDORS.iter().find(|vendor| name.ends_with(**vendor));
    vendor.map_or((name, ""), |vendor| {
        name.split_at(name.len() - vendor.len())
    })
}

/// The Rust name of a type.
pub(crate) fn type_name(name: &str) -> String {
    let short = name
        .strip_prefix("StdVideo")
        .or_else(|| name.strip_prefix("Vk"))
        .unwrap_or(name);
    short.replace("FlagBits", "Flags")
}

/// `pNext` as `p_next`, `image2DView` as `image_2d_view`.
pub(crate) fn snake(name: &str) -> String {
    let mut plain = name.to_owned();
    for (from, to) in [("SPSs", "Spss"), ("PPSs", "Ppss"), ("VPSs", "Vpss")] {
        plain = plain.replace(from, to);
    }
    let letters: Vec<char> = plain.chars().collect();
    let mut out = String::with_capacity(plain.len() + 8);
    for (at, letter) in letters.iter().copied().enumerate() {
        let before = at.checked_sub(1).map(|at| letters[at]);
        let after = letters.get(at + 1).copied();
        let is_dimension = |at: usize| {
            letters.get(at).is_some_and(char::is_ascii_digit)
                && letters.get(at + 1) == Some(&'D')
                && letters
                    .get(at + 2)
                    .is_none_or(|next| !next.is_ascii_lowercase())
        };
        let starts = match before {
            None | Some('_') => false,
            Some(_) if is_dimension(at) => true,
            Some(before) if letter == 'D' && before.is_ascii_digit() => !is_dimension(at - 1),
            Some(before) if letter.is_ascii_uppercase() => {
                !before.is_ascii_uppercase()
                    || after.is_some_and(|after| after.is_ascii_lowercase())
            }
            Some(_) => false,
        };
        if starts {
            out.push('_');
        }
        out.push(letter.to_ascii_lowercase());
    }
    out
}

/// The name of a member or parameter.
pub(crate) fn member_name(name: &str) -> String {
    match name {
        "type" => "ty".to_owned(),
        name if KEYWORDS.contains(&name) => format!("{name}_"),
        name => snake(name),
    }
}

/// The name a pointer has where it is a slice or reference.
pub(crate) fn pointee_name(name: &str) -> String {
    let mut short = name;
    while let Some(rest) = short
        .strip_prefix('p')
        .filter(|rest| rest.starts_with(|next: char| next.is_ascii_uppercase() || next == 'p'))
    {
        short = rest;
    }
    let mut letters = short.chars();
    let lowered = letters.next().map(|first| {
        let mut name = first.to_ascii_lowercase().to_string();
        name.push_str(letters.as_str());
        name
    });
    match short.len() == name.len() {
        true => member_name(name),
        false => member_name(&lowered.unwrap_or_default()),
    }
}

/// The name of a command as a method.
pub(crate) fn method_name(name: &str) -> String {
    let (name, _) = split_vendor(name);
    let short = name.strip_prefix("vk").unwrap_or(name);
    snake(short).trim_start_matches('_').to_owned()
}

/// The name of a value inside its enumeration.
pub(crate) fn value_name(enumeration: &str, value: &str, is_flags: bool) -> String {
    let (owner, vendor) = split_vendor(enumeration);
    let owner = owner.replace("FlagBits", "");
    let (plain, value_vendor) = split_vendor(value);
    let (value, value_vendor) = match plain.strip_suffix('_') {
        Some(plain) => (plain, value_vendor),
        None => (value, ""),
    };
    let mut short = without_prefix(&owner, value);
    if is_flags {
        short = short.strip_suffix("_BIT").unwrap_or(short);
    }
    let mut name = String::new();
    if short.starts_with(|first: char| first.is_ascii_digit()) {
        name.push_str("TYPE_");
    }
    name.push_str(&short.to_uppercase());
    if !value_vendor.is_empty() && value_vendor != vendor {
        name.push('_');
        name.push_str(value_vendor);
    }
    name
}

/// What is left of `value` behind the words of the name of its enumeration.
fn without_prefix<'a>(owner: &str, value: &'a str) -> &'a str {
    let mut letters = owner.chars().map(|letter| letter.to_ascii_uppercase());
    let mut expected = letters.next();
    let mut boundary = 0;
    for (at, letter) in value.char_indices() {
        if letter == '_' {
            boundary = at + 1;
            if expected.is_none() {
                return &value[boundary..];
            }
            continue;
        }
        if expected != Some(letter) {
            break;
        }
        expected = letters.next();
    }
    &value[boundary..]
}

/// The variant of `Extension` for `VK_EXT_descriptor_heap`.
pub(crate) fn extension_name(name: &str) -> String {
    let words = name.strip_prefix("VK_").unwrap_or(name).split('_');
    words
        .flat_map(|word| {
            let mut letters = word.chars();
            let first = letters.next().map(|first| first.to_ascii_uppercase());
            first
                .into_iter()
                .chain(letters.map(|letter| letter.to_ascii_lowercase()))
        })
        .collect()
}
