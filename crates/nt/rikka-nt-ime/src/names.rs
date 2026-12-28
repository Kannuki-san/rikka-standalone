use rikka_nt_com::Guid;

pub(crate) const SERVICE: &str = "7d5e5b0c-3a57-4e0e-9d5b-52696b6b6101";
pub(crate) const PROFILE: &str = "7d5e5b0c-3a57-4e0e-9d5b-52696b6b6102";

pub(crate) const KEYBOARDS: &str = "34745c63-b2f0-4784-8b67-5e12c8701a31";

pub(crate) const ABILITIES: [&str; 6] = [
    "046b8c80-1647-40f7-9b21-b93b81aabc1b",
    "13a016df-560b-46cd-947a-4c3af1e0e35d",
    "25504fb4-7bab-4bc1-9c69-cf81890f0ef5",
    "364215d9-75bc-11d7-a6ef-00065b84435c",
    "49d2f9cf-1f5e-11d7-a6d3-00065b84435c",
    "ccf05dd7-4a87-11d7-a6e2-00065b84435c",
];

pub(crate) const THREAD_MANAGER_SINK: Guid = Guid::new("aa80e80e-2021-11d2-93e0-0060b067b86e");
pub(crate) const EDIT_SINK: Guid = Guid::new("8127d409-ccd3-4683-967a-b43d5b482bf7");
pub(crate) const LAYOUT_SINK: Guid = Guid::new("2af2d06a-dd5b-4927-a0b4-54f19c91fade");
pub(crate) const COMPOSITION_SINK: Guid = Guid::new("a781718c-579a-4b15-a280-32b8577acc5e");

pub(crate) const SOURCE: Guid = Guid::new("4ea48a35-60ae-446f-8fd6-e6a8d82459f7");
pub(crate) const CONTEXT_COMPOSITION: Guid = Guid::new("d40c8aae-ac92-4fc7-9a11-0ee0e23aa39b");
pub(crate) const INSERT_AT_SELECTION: Guid = Guid::new("55ce16ba-3014-41c1-9ceb-fade1446ac6c");
pub(crate) const COMPARTMENTS: Guid = Guid::new("7dcf57ac-18ad-438b-824d-979bffb74b7c");
pub(crate) const INPUT_SCOPE: Guid = Guid::new("fde1eaee-6924-4cdf-91e7-da38cff5559d");

pub(crate) const ATTRIBUTE_PROPERTY: Guid = Guid::new("34b45670-7526-11d2-a147-00105a2799b5");
pub(crate) const INPUT_SCOPE_PROPERTY: Guid = Guid::new("1713dd5a-68e7-4a5b-9af6-592a595c778d");
pub(crate) const KEYBOARD_IS_DISABLED: Guid = Guid::new("71a5b253-1951-466b-9fbc-9c8808fa84f2");
pub(crate) const CONTEXT_IS_EMPTY: Guid = Guid::new("d7487dbf-804e-41c5-894d-ad96fd4eea13");
