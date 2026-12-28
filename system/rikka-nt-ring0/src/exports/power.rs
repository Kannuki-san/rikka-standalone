use core::mem::transmute;

use super::system::invoke;
use crate::exports;
use crate::exports::zw;
use crate::level::{self, PASSIVE, Spin};
use crate::status::{INSUFFICIENT_RESOURCES, INVALID_PARAMETER, SUCCESS};

const MOST: usize = 64;

type Name = [u8; 16];
type Routine = unsafe extern "win64" fn(*const Name, *const u8, u32, u64) -> u32;

const fn name(first: u32, second: u16, third: u16, rest: u64) -> Name {
    let whole = first.swap_bytes() as u128;
    let whole = whole << 16 | second.swap_bytes() as u128;
    let whole = whole << 16 | third.swap_bytes() as u128;
    (whole << 64 | rest as u128).to_be_bytes()
}

const SOURCE: Name = name(0x5d3e_9a59, 0xe9d5, 0x4b00, 0xa6bd_ff34_ff51_6548);
const CHARGE: Name = name(0xa7ad_8041, 0xb45a, 0x4cae, 0x87a3_eecb_b468_a9e1);
const SAVING: Name = name(0xe009_58c0, 0xc213, 0x4ace, 0xac77_fecc_ed2e_eea5);
const PERSONALITY: Name = name(0x245d_8541, 0x3943, 0x4422, 0xb025_13a7_84f6_79b7);
const BALANCED: Name = name(0x381b_4222, 0xf694, 0x41f0, 0x9685_ff5b_b260_df2e);
const DISPLAYS: [Name; 3] = [
    name(0x6fe6_9556, 0x704a, 0x47a0, 0x8f24_c28d_936f_da47),
    name(0x0273_1015, 0x4510, 0x4526, 0x99e6_e5a1_7ebd_1aea),
    name(0x2b84_c20e, 0xad23, 0x4ddf, 0x93db_05ff_bd7e_fca5),
];

#[derive(Clone, Copy)]
struct Wish {
    setting: Name,
    routine: u64,
    context: u64,
    cookie: u64,
}

impl Wish {
    fn is_about_supply(&self) -> bool {
        matches!(self.setting, SOURCE | CHARGE)
    }
}

struct Wishes {
    known: [Option<Wish>; MOST],
    last: u64,
}

static WISHES: Spin<Wishes> = Spin::new(Wishes {
    known: [None; MOST],
    last: 0,
});

struct Supply {
    is_on_battery: bool,
    percentage: u32,
}

fn supply() -> Supply {
    const BATTERY_STATE: u64 = 5;
    const FULL: u32 = 100;
    let mut state = [0_u32; 8];
    let len = size_of_val(&state) as u64;
    let to = state.as_mut_ptr() as u64;
    invoke(zw!("ZwPowerInformation"), &[BATTERY_STATE, 0, 0, to, len]);
    let [is_on_mains, has_battery, ..] = state[0].to_le_bytes();
    let (capacity, remaining) = (state[2], state[3]);
    let percentage = if has_battery == 0 || capacity == 0 {
        FULL
    } else {
        (u64::from(remaining) * u64::from(FULL) / u64::from(capacity)) as u32
    };
    Supply {
        is_on_battery: has_battery != 0 && is_on_mains == 0,
        percentage: percentage.min(FULL),
    }
}

fn tell(wish: &Wish) {
    const IS_ON: u32 = 1;
    const IS_OFF: u32 = 0;
    let number = match wish.setting {
        SOURCE => Some(supply().is_on_battery.into()),
        CHARGE => Some(supply().percentage),
        SAVING => Some(IS_OFF),
        setting if DISPLAYS.contains(&setting) => Some(IS_ON),
        _ => None,
    };
    let number = number.map(u32::to_le_bytes);
    let value = match &number {
        Some(number) => &number[..],
        None if wish.setting == PERSONALITY => &BALANCED[..],
        None => return,
    };
    unsafe {
        let routine: Routine = transmute(wish.routine);
        let setting = &raw const wish.setting;
        routine(setting, value.as_ptr(), value.len() as u32, wish.context);
    }
}

pub(super) unsafe extern "win64" fn want(
    _device: *mut u8,
    setting: *const Name,
    routine: u64,
    context: u64,
    to: *mut u64,
) -> u32 {
    if setting.is_null() || routine == 0 {
        return INVALID_PARAMETER;
    }
    let wish = {
        let mut wishes = WISHES.lock();
        wishes.last += 1;
        let wish = Wish {
            setting: unsafe { setting.read() },
            routine,
            context,
            cookie: wishes.last,
        };
        let Some(free) = wishes.known.iter_mut().find(|wish| wish.is_none()) else {
            return INSUFFICIENT_RESOURCES;
        };
        *free = Some(wish);
        wish
    };
    if let Some(to) = unsafe { to.as_mut() } {
        *to = wish.cookie;
    }
    exports::tell_wanted();
    if level::current() == PASSIVE {
        tell(&wish);
    }
    SUCCESS
}

pub(super) unsafe extern "win64" fn unwant(cookie: u64) -> u32 {
    {
        let mut wishes = WISHES.lock();
        let is_it = |wish: &&mut Option<Wish>| wish.is_some_and(|wish| wish.cookie == cookie);
        let Some(found) = wishes.known.iter_mut().find(is_it) else {
            return INVALID_PARAMETER;
        };
        *found = None;
    }
    exports::tell_wanted();
    SUCCESS
}

pub(super) fn is_wanted() -> bool {
    let wishes = WISHES.lock();
    wishes.known.iter().flatten().any(Wish::is_about_supply)
}

pub(super) fn tell_of_change() {
    let known = WISHES.lock().known;
    let known = known.iter().flatten();
    known.filter(|wish| wish.is_about_supply()).for_each(tell);
}
