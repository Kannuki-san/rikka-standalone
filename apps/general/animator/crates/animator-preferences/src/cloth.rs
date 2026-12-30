use rikka_physics_tailor::Quality;
use rikka_settings::{Key, Schema};

use super::Preferences;

const QUALITY: &str = "cloth-quality";
const USUAL: Quality = Quality::High;

impl Preferences {
    pub fn cloth_quality(&self) -> Quality {
        let stored = self.0.borrow().get::<String>(QUALITY);
        Quality::named(&stored).unwrap_or(USUAL)
    }

    pub fn keep_cloth_quality(&self, quality: Quality) {
        self.0.borrow_mut().set(QUALITY, quality.name());
    }
}

pub(super) fn keys(schema: Schema) -> Schema {
    schema.key(
        Key::string(QUALITY, USUAL.name())
            .choices(Quality::ALL.map(Quality::name))
            .summary("Detail of the simulated cloth and hair"),
    )
}
