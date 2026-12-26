use rikka_xml::Element;

use crate::error::{Error, Result};

const BYTE_ORDER_MARK: u16 = 0xfeff;

/// What a file of Windows images says of one of them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImageDescription {
    pub index: u32,
    pub name: String,
    /// The length of all files together.
    pub total_bytes: u64,
    pub windows: Option<WindowsDescription>,
}

/// The Windows an image holds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WindowsDescription {
    /// `PROCESSOR_ARCHITECTURE_*`.
    pub architecture: u16,
    /// The name programs know the edition by, such as `Professional`.
    pub edition: String,
    pub installation: String,
    pub language: String,
    pub build: u32,
    pub revision: u32,
}

pub(crate) fn decode(xml: &[u8]) -> Result<String> {
    let (units, rest) = xml.as_chunks::<2>();
    let units: Vec<u16> = units.iter().map(|unit| u16::from_le_bytes(*unit)).collect();
    let text = match units.as_slice() {
        [BYTE_ORDER_MARK, text @ ..] => text,
        text => text,
    };
    if !rest.is_empty() {
        return Err(Error::Damaged("length of the description"));
    }
    String::from_utf16(text).map_err(|_| Error::Damaged("text of the description"))
}

pub(crate) fn encode(text: &str) -> Vec<u8> {
    let units = [BYTE_ORDER_MARK].into_iter().chain(text.encode_utf16());
    units.flat_map(u16::to_le_bytes).collect()
}

fn child<'e, 'a>(element: &'e Element<'a>, name: &str) -> Option<&'e Element<'a>> {
    element.children().find(|child| child.name() == name)
}

fn text(element: &Element<'_>, name: &str) -> String {
    child(element, name).map_or_else(String::new, |child| child.text().trim().to_owned())
}

fn number<T: std::str::FromStr + Default>(element: &Element<'_>, name: &str) -> T {
    text(element, name).parse().unwrap_or_default()
}

impl WindowsDescription {
    fn read(element: &Element<'_>) -> Self {
        let version = child(element, "VERSION");
        let languages = child(element, "LANGUAGES");
        let of_version = |name: &str| version.map_or(0, |version| number(version, name));
        Self {
            architecture: number(element, "ARCH"),
            edition: text(element, "EDITIONID"),
            installation: text(element, "INSTALLATIONTYPE"),
            language: languages.map_or_else(String::new, |languages| text(languages, "DEFAULT")),
            build: of_version("BUILD"),
            revision: of_version("SPBUILD"),
        }
    }
}

impl ImageDescription {
    pub(crate) fn read_all(xml: &[u8]) -> Result<Vec<Self>> {
        let source = decode(xml)?;
        let root = rikka_xml::parse(&source).map_err(|_| Error::Damaged("description"))?;
        let mut images: Vec<Self> = root
            .children()
            .filter(|child| child.name() == "IMAGE")
            .map(|image| Self {
                index: image
                    .attribute("INDEX")
                    .and_then(|index| index.parse().ok())
                    .unwrap_or_default(),
                name: text(image, "NAME"),
                total_bytes: number(image, "TOTALBYTES"),
                windows: child(image, "WINDOWS").map(WindowsDescription::read),
            })
            .collect();
        images.sort_by_key(|image| image.index);
        Ok(images)
    }
}
