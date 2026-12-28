use rikka_nt_kernel::subsystem::{DONE, Reply, User};

pub(crate) fn room(_display: u64, count: User<u32>) -> Reply {
    count.write(1)?;
    DONE
}

pub(crate) fn outputs(
    _display: u64,
    _meaning: u32,
    _room: u32,
    count: User<u32>,
    _outputs: u64,
) -> Reply {
    count.write(0)?;
    DONE
}
