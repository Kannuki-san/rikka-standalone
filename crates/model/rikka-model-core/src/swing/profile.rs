use serde::{Deserialize, Serialize};

/// A value along a strand, from 0 at its root to 1 at its tip: `value` times the share the keys
/// give there, or `value` everywhere without keys.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub value: f32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<ProfileKey>,
}

/// A share at a place along the strand. Shares between two keys lie on a straight line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileKey {
    pub at: f32,
    pub share: f32,
}

impl From<f32> for Profile {
    fn from(value: f32) -> Profile {
        Profile {
            value,
            keys: Vec::new(),
        }
    }
}

impl Profile {
    /// `root` at the root, changing evenly to `tip`.
    #[must_use]
    pub fn between(root: f32, tip: f32) -> Profile {
        Profile::through(&[root, tip])
    }

    /// The profile that has these values at even steps from the root to the tip.
    #[must_use]
    pub fn through(values: &[f32]) -> Profile {
        let most = values
            .iter()
            .copied()
            .max_by(|one, other| one.abs().total_cmp(&other.abs()))
            .unwrap_or_default();
        if most == 0.0 || values.iter().all(|value| *value == most) {
            return Profile::from(most);
        }
        let last = (values.len() - 1) as f32;
        let keys = values.iter().enumerate().map(|(index, value)| ProfileKey {
            at: index as f32 / last,
            share: value / most,
        });
        Profile {
            value: most,
            keys: keys.collect(),
        }
    }

    #[must_use]
    pub fn at(&self, along: f32) -> f32 {
        self.value * self.share(along)
    }

    fn share(&self, along: f32) -> f32 {
        let after = self.keys.partition_point(|key| key.at <= along);
        match (
            after
                .checked_sub(1)
                .and_then(|before| self.keys.get(before)),
            self.keys.get(after),
        ) {
            (Some(before), Some(after)) => {
                let across = (along - before.at) / (after.at - before.at);
                before.share + (after.share - before.share) * across
            }
            (Some(only), None) | (None, Some(only)) => only.share,
            (None, None) => 1.0,
        }
    }

    /// Whether the keys rise from 0 to 1 and every value lies in the range.
    #[must_use]
    pub fn is_within(&self, range: std::ops::RangeInclusive<f32>) -> bool {
        self.keys.is_sorted_by(|one, other| one.at < other.at)
            && self.keys.iter().all(|key| (0.0..=1.0).contains(&key.at))
            && match self.keys.is_empty() {
                true => range.contains(&self.value),
                false => self
                    .keys
                    .iter()
                    .all(|key| range.contains(&(self.value * key.share))),
            }
    }
}

/// Where a bone lies between the root and the tip of a strand of `count` swinging bones.
#[must_use]
pub fn along_strand(level: usize, count: usize) -> f32 {
    match count {
        0 | 1 => 0.0,
        count => level as f32 / (count - 1) as f32,
    }
}
