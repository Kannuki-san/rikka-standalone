use std::fmt;

use rikka_android_binder::{Binder, Error, Parcelable, Reader, Result, Writer};

use crate::codec::{Codec, parcelables};
use crate::codecs::{
    Address, Always, Bool, Extras, Int, Items, List, Long, Marked, Maybe, Object, Styled, Text,
    Text8,
};
use crate::{ActivityInfo, Bundle, Rect};

const NO_ADDRESS: i32 = 0;
const TEXT_ADDRESS: i32 = 1;

/// An address, as Android's `Uri` holds it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Uri(pub String);

impl Uri {
    pub(crate) fn write_optional(uri: Option<&Self>, parcel: &mut Writer) {
        match uri {
            Some(uri) => uri.write(parcel),
            None => parcel.i32(NO_ADDRESS),
        }
    }

    pub(crate) fn read_optional(parcel: &mut Reader) -> Result<Option<Self>> {
        match parcel.i32()? {
            NO_ADDRESS => Ok(None),
            _ => Ok(parcel.string8()?.map(Self)),
        }
    }

    /// What stands before the colon.
    pub fn scheme(&self) -> Option<&str> {
        self.0.split_once(':').map(|(scheme, _)| scheme)
    }

    /// What stands behind the colon.
    pub fn scheme_specific_part(&self) -> Option<&str> {
        self.0.split_once(':').map(|(_, rest)| rest)
    }

    /// The host and what belongs to it, or the name of a provider.
    pub fn authority(&self) -> Option<&str> {
        let rest = self.scheme_specific_part()?.strip_prefix("//")?;
        rest.split(['/', '?', '#']).next()
    }

    /// The same address without the user Android puts before the name of a
    /// provider when it hands one from user to user.
    #[must_use]
    pub fn without_user(self) -> Self {
        let named = self.0.strip_prefix("content://").and_then(|rest| {
            let (user, rest) = rest.split_once('@')?;
            user.bytes()
                .all(|letter| letter.is_ascii_digit())
                .then(|| format!("content://{rest}"))
        });
        named.map_or(self, Self)
    }

    /// The host, without the name of a user or a port.
    pub fn host(&self) -> Option<&str> {
        let authority = self.authority()?;
        let host = authority.rsplit('@').next()?;
        host.split(':').next()
    }

    /// The path, still with its escapes.
    pub fn path(&self) -> Option<&str> {
        let rest = self.scheme_specific_part()?;
        let path = match self.authority() {
            Some(authority) => &rest[2 + authority.len()..],
            None => rest,
        };
        path.split(['?', '#']).next()
    }
}

impl Parcelable for Uri {
    fn write(&self, parcel: &mut Writer) {
        parcel.i32(TEXT_ADDRESS);
        parcel.string8(Some(&self.0));
    }

    fn read(parcel: &mut Reader) -> Result<Self> {
        Self::read_optional(parcel)?.ok_or(Error::Parcel)
    }
}

/// The name of a part of an app.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ComponentName {
    pub package: String,
    pub class: String,
}

impl fmt::Display for ComponentName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}/{}", self.package, self.class)
    }
}

impl Parcelable for ComponentName {
    fn write(&self, parcel: &mut Writer) {
        parcel.string(&self.package);
        parcel.string(&self.class);
    }

    fn read(parcel: &mut Reader) -> Result<Self> {
        Ok(Self {
            package: parcel.string()?,
            class: parcel.string()?,
        })
    }
}

/// A component whose missing package means that there is none.
struct Component;

impl Codec for Component {
    type Value = Option<ComponentName>;

    fn write(value: &Self::Value, parcel: &mut Writer) {
        match value {
            Some(name) => name.write(parcel),
            None => parcel.i32(-1),
        }
    }

    fn read(parcel: &mut Reader) -> Result<Self::Value> {
        let Some(package) = parcel.optional_string()? else {
            return Ok(None);
        };
        let class = parcel.string()?;
        Ok(Some(ComponentName { package, class }))
    }
}

/// A box, for an intent that holds others.
struct Nested;

impl Codec for Nested {
    type Value = Option<Box<Intent>>;

    fn write(value: &Self::Value, parcel: &mut Writer) {
        parcel.optional(value.as_ref(), |parcel, value| value.write(parcel));
    }

    fn read(parcel: &mut Reader) -> Result<Self::Value> {
        parcel.optional(|parcel| Intent::read(parcel).map(Box::new))
    }
}

parcelables! {
    /// What an app may do with something another one offers.
    UriPermission {
        uri: Maybe<Uri>,
        modes: Int,
        kept_at: Long,
    }

    /// Where an intent inside another one came from.
    NestedKey {
        kind: Int,
        key: Text8,
        index: Int,
    }

    CreatorToken {
        token: Object,
        nested: Items<Always<NestedKey>>,
    }

    /// What somebody wants done.
    Intent {
        action: Text8,
        data: Address,
        mime_type: Text8,
        identifier: Text8,
        flags: Int,
        extended_flags: Int,
        package: Text8,
        component: Component,
        source_bounds: Maybe<Rect>,
        categories: Items<Text8>,
        selector: Nested,
        clip: Maybe<ClipData>,
        content_user: Int,
        extras: Extras,
        original: Nested,
        creator: Maybe<CreatorToken>,
    }

    PatternMatcher {
        pattern: Text,
        kind: Int,
        parsed: List<Int>,
    }

    Host {
        original: Text,
        host: Text,
        is_wild: Bool,
        port: Int,
    }

    /// Which intents a part of an app answers.
    IntentFilter {
        actions: Items<Text>,
        categories: Marked<Text>,
        schemes: Marked<Text>,
        static_types: Marked<Text>,
        types: Marked<Text>,
        type_groups: Marked<Text>,
        scheme_specific_parts: Items<Always<PatternMatcher>>,
        hosts: Items<Always<Host>>,
        paths: Items<Always<PatternMatcher>>,
        priority: Int,
        has_static_partial_types: Bool,
        has_dynamic_partial_types: Bool,
        is_verified: Bool,
        instant_visibility: Int,
        order: Int,
        extras: Maybe<PersistableExtras>,
        relative_groups: Items<Never>,
    }

    /// What is copied or dragged.
    ClipData {
        description: Always<ClipDescription>,
        icon: Maybe<Unknown>,
        items: Items<Always<ClipItem>>,
    }

    /// What kind of thing is copied.
    ClipDescription {
        label: Styled,
        types: Items<Text>,
        extras: Extras,
        time: Long,
        is_styled: Bool,
        classification: Int,
        confidences: Extras,
    }

    ClipItem {
        text: Styled,
        html: Text8,
        intent: Nested,
        sender: Maybe<IntentSender>,
        uri: Maybe<Uri>,
        activity: Maybe<ActivityInfo>,
        links: Maybe<Unknown>,
    }

    /// How somebody who prepared an intent is told of something.
    IntentSender {
        target: Object,
    }
}

type PersistableExtras = Bundle;

/// An object nobody here can take apart.
#[derive(Clone, Debug, Default)]
pub struct Unknown;

impl Parcelable for Unknown {
    fn write(&self, _: &mut Writer) {}

    fn read(_: &mut Reader) -> Result<Self> {
        Err(Error::Parcel)
    }
}

type Never = Always<Unknown>;

impl Intent {
    /// The user of the content, when nobody has said which.
    const ANY_USER: i32 = -2;

    /// An intent with an action.
    #[must_use]
    pub fn new(action: impl Into<String>) -> Self {
        Self {
            action: Some(action.into()),
            content_user: Self::ANY_USER,
            ..Self::default()
        }
    }

    /// An intent that only carries something.
    #[must_use]
    pub fn blank() -> Self {
        Self {
            content_user: Self::ANY_USER,
            ..Self::default()
        }
    }

    /// Adds a category.
    #[must_use]
    pub fn category(mut self, category: impl Into<String>) -> Self {
        self.categories.push(Some(category.into()));
        self
    }

    /// Names the part of an app that is meant.
    #[must_use]
    pub fn component(mut self, component: ComponentName) -> Self {
        self.component = Some(component);
        self
    }

    /// Whether the intent has a category.
    pub fn has_category(&self, category: &str) -> bool {
        self.categories
            .iter()
            .flatten()
            .any(|known| known == category)
    }
}

impl ClipDescription {
    /// Describes something of these types that nobody has looked into.
    pub fn of_types(types: impl IntoIterator<Item = String>) -> Self {
        Self {
            types: types.into_iter().map(Some).collect(),
            confidences: Some(Bundle::new()),
            ..Self::default()
        }
    }
}

impl From<Binder> for IntentSender {
    fn from(target: Binder) -> Self {
        Self {
            target: Some(target),
        }
    }
}
