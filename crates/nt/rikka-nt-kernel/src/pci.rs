use std::fs;

pub(crate) mod vendor {
    pub(crate) const AMD: u16 = 0x1002;
    pub(crate) const NVIDIA: u16 = 0x10de;
    pub(crate) const REALTEK: u16 = 0x10ec;
    pub(crate) const BROADCOM: u16 = 0x14e4;
    pub(crate) const MEDIATEK: u16 = 0x14c3;
    pub(crate) const ATHEROS: u16 = 0x168c;
    pub(crate) const QUALCOMM: u16 = 0x17cb;
    pub(crate) const INTEL: u16 = 0x8086;
}

pub(crate) fn model_of(slot: &str) -> Option<String> {
    let known = fs::read_to_string(format!("/run/udev/data/+pci:{slot}")).ok()?;
    let mut lines = known.lines();
    let model = lines.find_map(|line| line.strip_prefix("E:ID_MODEL_FROM_DATABASE="))?;
    Some(model.to_owned())
}
