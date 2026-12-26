use rikka_nt_kernel::subsystem::User;

use crate::handles::Display;
use crate::machine::Gpu;
use crate::status::{Answer, Status};
use crate::structures::{DisplayDriver, DriverInfo, Lent, ShortText, short_text};

pub(crate) fn error_message(number: i32, to: User<ShortText>) -> Answer {
    let known = Status::name_of(number).map(str::to_owned);
    let text = known.unwrap_or_else(|| format!("NVAPI status {number}"));
    Ok(to.write(short_text(&text))?)
}

pub(crate) fn interface_version(to: User<ShortText>) -> Answer {
    Ok(to.write(short_text("Rikka NVAPI 1.0"))?)
}

pub(crate) fn driver_and_branch(version: User<u32>, branch: User<ShortText>) -> Answer {
    let driver = Gpu::first()?.driver_version();
    version.write(driver.0)?;
    Ok(branch.write(short_text(&driver.branch()))?)
}

pub(crate) fn display_driver(display: Display, to: User<DisplayDriver>) -> Answer {
    let gpu = if display.raw() == 0 {
        Gpu::first()?
    } else {
        display.gpu()?
    };
    let driver = gpu.driver_version();
    let mut lent = Lent::take(to)?;
    lent.value.version = driver.0;
    lent.value.change = 0;
    lent.value.branch = short_text(&driver.branch());
    lent.value.adapter = short_text(&gpu.card.name);
    lent.give_back()
}

pub(crate) fn driver_info(to: User<DriverInfo>) -> Answer {
    const IS_DECLARATIVE: u32 = 1 << 0;
    const IS_FOR_GAMES: u32 = 1 << 2;
    let driver = Gpu::first()?.driver_version();
    let mut lent = Lent::take(to)?;
    lent.value.version = driver.0;
    lent.value.branch = short_text(&driver.branch());
    lent.value.flags = IS_DECLARATIVE | IS_FOR_GAMES;
    lent.value.base_branch = short_text(&driver.branch());
    lent.give_back()
}
