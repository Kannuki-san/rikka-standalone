use rikka_xml::Element;

/// A button of a notification.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Action {
    pub label: String,
    /// What the program is told when somebody presses it.
    pub arguments: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Contents {
    pub title: String,
    pub body: String,
    /// What the program is told when somebody presses the notification.
    pub launch: String,
    /// The address of a picture.
    pub picture: Option<String>,
    pub actions: Vec<Action>,
    /// Whether it stays until somebody does something about it.
    pub is_urgent: bool,
}

impl Contents {
    /// Reads the `toast` element programs write.
    #[must_use]
    pub fn read(xml: &str) -> Option<Self> {
        let toast = rikka_xml::parse_lenient(xml).filter(|toast| toast.name() == "toast")?;
        let attribute = |element: &Element<'_>, name: &str| {
            element.attribute(name).unwrap_or_default().to_owned()
        };
        let binding = toast
            .descendants()
            .find(|element| element.name() == "binding");
        let shown = || binding.into_iter().flat_map(Element::descendants);
        let texts = shown().filter(|element| element.name() == "text");
        let mut texts = texts
            .map(|text| text.text().trim().to_owned())
            .filter(|text| !text.is_empty());
        let title = texts.next().unwrap_or_default();
        let body = texts.collect::<Vec<_>>().join("\n");
        let pictures = || shown().filter(|element| element.name() == "image");
        let logo = pictures().find(|image| image.attribute("placement") == Some("appLogoOverride"));
        let picture = logo
            .or_else(|| pictures().next())
            .map(|image| attribute(image, "src"))
            .filter(|address| !address.is_empty());
        let actions = toast
            .descendants()
            .filter(|element| element.name() == "action")
            .filter(|action| {
                let placement = action.attribute("placement");
                let kind = action.attribute("activationType");
                placement != Some("contextMenu") && kind != Some("system")
            });
        let actions = actions.map(|action| Action {
            label: attribute(action, "content"),
            arguments: attribute(action, "arguments"),
        });
        let actions = actions.collect();
        Some(Self {
            title,
            body,
            launch: attribute(&toast, "launch"),
            picture,
            actions,
            is_urgent: matches!(
                toast.attribute("scenario"),
                Some("alarm" | "reminder" | "incomingCall" | "urgent")
            ),
        })
    }
}
