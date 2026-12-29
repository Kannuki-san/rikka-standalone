use rikka_android_binder::Binder;
use rikka_android_types::{
    ActivityInfo, ActivityWindowInfo, Configuration, MergedConfiguration, Rect, SizeBuckets,
    TransactionItem,
};

use crate::System;
use crate::activities::{Activity, Stage};
use crate::activity_task_manager::{resume, schedule};
use crate::system::State;

const LOCALE: i32 = 1 << 2;
const ORIENTATION: i32 = 1 << 7;
const SCREEN_LAYOUT: i32 = 1 << 8;
const UI_MODE: i32 = 1 << 9;
const SCREEN_SIZE: i32 = 1 << 10;
const SMALLEST_SCREEN_SIZE: i32 = 1 << 11;
const DENSITY: i32 = 1 << 12;
const LAYOUT_DIRECTION: i32 = 1 << 13;
const NO_RESOURCES: i32 = 1 << 27;
const FONT_SCALE: i32 = 1 << 30;
const OF_SIZE: i32 = ORIENTATION | SCREEN_LAYOUT | SCREEN_SIZE | SMALLEST_SCREEN_SIZE;
const SIZES_COUNT_SDK: i32 = 13;
const LAYOUT_SIZE: i32 = 0xf;
const DISPLAY: i32 = 0;

fn differences(before: &Configuration, now: &Configuration, buckets: Option<&SizeBuckets>) -> i32 {
    let is_width_crossed = before.screen_width_dp != now.screen_width_dp
        && buckets.is_none_or(|buckets| {
            crosses(&buckets.widths, before.screen_width_dp, now.screen_width_dp)
        });
    let is_height_crossed = before.screen_height_dp != now.screen_height_dp
        && buckets.is_none_or(|buckets| {
            crosses(
                &buckets.heights,
                before.screen_height_dp,
                now.screen_height_dp,
            )
        });
    let smallest = [before, now].map(|side| side.smallest_screen_width_dp);
    let is_smallest_crossed = smallest[0] != smallest[1]
        && buckets.is_none_or(|buckets| crosses(&buckets.smallest, smallest[0], smallest[1]));
    let layouts = [before, now].map(|side| side.screen_layout & LAYOUT_SIZE);
    let is_layout_crossed = layouts[0] != layouts[1]
        && buckets.is_none_or(|buckets| {
            layouts[1] < layouts[0] || crosses(&buckets.layouts, layouts[0], layouts[1])
        });
    let changes = [
        (before.locales != now.locales, LOCALE | LAYOUT_DIRECTION),
        (before.orientation != now.orientation, ORIENTATION),
        (is_layout_crossed, SCREEN_LAYOUT),
        (before.ui_mode != now.ui_mode, UI_MODE),
        (is_width_crossed || is_height_crossed, SCREEN_SIZE),
        (is_smallest_crossed, SMALLEST_SCREEN_SIZE),
        (before.density_dpi != now.density_dpi, DENSITY),
        (before.font_scale != now.font_scale, FONT_SCALE),
    ];
    let changes = changes.iter().filter(|(is_other, _)| *is_other);
    changes.fold(0, |all, (_, change)| all | change)
}

fn crosses(thresholds: &[i32], before: i32, now: i32) -> bool {
    let mut thresholds = thresholds.iter();
    thresholds.any(|threshold| (before < *threshold) != (now < *threshold))
}

fn begins_anew(info: &ActivityInfo, changes: i32) -> bool {
    let of_old_apps = match info.component.application.target_sdk < SIZES_COUNT_SDK {
        true => SCREEN_SIZE | SMALLEST_SCREEN_SIZE,
        false => 0,
    };
    let handled = info.config_changes | of_old_apps;
    handled & NO_RESOURCES == 0 && changes & !handled != 0
}

impl System {
    pub(crate) fn reconfigure(&self, state: &mut State, token: &Binder) -> Vec<TransactionItem> {
        let task = state.tasks.activity(token).map(|activity| activity.task);
        let Some(task) = task.and_then(|task| state.tasks.task(task)) else {
            return Vec::new();
        };
        let bounds = Rect::of_size(task.width, task.height);
        let now = self.task_configuration(task);
        let Some(activity) = state.tasks.activity_mut(token) else {
            return Vec::new();
        };
        let Some(before) = activity.configuration.replace(now.clone()) else {
            return Vec::new();
        };
        if before == now {
            return Vec::new();
        }
        let changes = differences(&before, &now, activity.sizes.as_ref());
        let window = ActivityWindowInfo {
            is_embedded: false,
            task_bounds: bounds.clone(),
            fragment_bounds: bounds,
        };
        let token = token.clone();
        vec![match begins_anew(&activity.info, changes) {
            true => TransactionItem::Relaunch {
                activity: token,
                configuration: Box::new(MergedConfiguration {
                    global: now.clone(),
                    override_: now.clone(),
                    merged: now,
                }),
                window,
                changes,
                keeps_window: changes & !OF_SIZE == 0,
                display: DISPLAY,
            },
            false => TransactionItem::ActivityConfiguration {
                activity: token,
                configuration: Box::new(now),
                window,
                display: DISPLAY,
            },
        }]
    }

    pub(crate) fn reconfigure_shown(&self, state: &mut State, task: i32) {
        let activities = state.tasks.task(task).map(|task| task.activities.clone());
        let is_shown = |activity: &Activity| {
            let stages = [Stage::Launched, Stage::Resumed, Stage::Paused];
            stages.contains(&activity.stage) && !activity.is_finishing
        };
        let activities = activities.into_iter().flatten().filter(is_shown);
        for activity in activities {
            let mut items = self.reconfigure(state, &activity.token);
            if let [TransactionItem::Relaunch { .. }] = items.as_slice() {
                items.push(match activity.stage {
                    Stage::Paused => TransactionItem::Pause {
                        activity: activity.token.clone(),
                        is_finishing: false,
                    },
                    _ => resume(&activity),
                });
            }
            if !items.is_empty() {
                schedule(state, &activity, items);
            }
        }
    }
}
