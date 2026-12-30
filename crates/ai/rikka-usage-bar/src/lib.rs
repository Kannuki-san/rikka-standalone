mod usage_bar;

pub use usage_bar::{UsageBar, usage_bar, usage_glance};

pub static CATALOGS: &[(&str, &str)] = rikka_i18n::catalogs!();
