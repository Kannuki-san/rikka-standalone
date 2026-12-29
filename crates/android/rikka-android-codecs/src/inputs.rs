use rikka_android_binder::Result;
use rikka_android_codec_params::params;
use rikka_android_interfaces::android::hardware::common::NativeHandle;
use rikka_android_interfaces::android::hardware::media::c2::{
    BaseBlock, Block, Buffer, FrameData, WorkBundle,
};
use rustix::fd::OwnedFd;
use rustix::io::{Errno, pread};
use rustix::mm::{MapFlags, ProtFlags, mmap, munmap};

use crate::failure::corrupted;
use crate::pool::Pools;

fn read(handle: &NativeHandle, start: usize, len: usize) -> Result<Vec<u8>> {
    let file = handle
        .fds
        .first()
        .ok_or_else(|| corrupted("block has no memory"))?;
    let whole = rustix::fs::seek(&file.0, rustix::fs::SeekFrom::End(0));
    let whole = whole.map_err(std::io::Error::from)?;
    let end = start.checked_add(len);
    let end = end
        .filter(|end| *end as u64 <= whole)
        .ok_or_else(|| corrupted("block ends behind its memory"))?;
    match read_file(&file.0, start, len) {
        Err(Errno::INVAL | Errno::SPIPE) => read_device_memory(&file.0, start, end),
        read => Ok(read.map_err(std::io::Error::from)?),
    }
}

fn read_file(file: &OwnedFd, start: usize, len: usize) -> rustix::io::Result<Vec<u8>> {
    let mut bytes = vec![0; len];
    let mut at = 0;
    while at < len {
        match pread(file, &mut bytes[at..], (start + at) as u64) {
            Ok(0) => return Err(Errno::IO),
            Ok(read) => at += read,
            Err(Errno::INTR) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(bytes)
}

fn read_device_memory(file: &OwnedFd, start: usize, end: usize) -> Result<Vec<u8>> {
    unsafe {
        let memory = mmap(
            std::ptr::null_mut(),
            end,
            ProtFlags::READ,
            MapFlags::SHARED,
            file,
            0,
        )
        .map_err(std::io::Error::from)?;
        let bytes =
            std::slice::from_raw_parts(memory.cast::<u8>().add(start), end - start).to_vec();
        if let Err(error) = munmap(memory, end) {
            tracing::warn!(%error, "failed to let go of a block");
        }
        Ok(bytes)
    }
}

fn range(block: &Block) -> Result<(usize, usize)> {
    let meta = block.meta.as_ref().and_then(|meta| meta.params.as_deref());
    let found = params(meta.unwrap_or_default());
    match found.first().map(|range| range.words.as_slice()) {
        Some([start, len, ..]) => Ok((*start as usize, *len as usize)),
        _ => Err(corrupted("block has no range")),
    }
}

fn block(pools: &Pools, bases: &[BaseBlock], block: &Block) -> Result<Vec<u8>> {
    let (start, len) = range(block)?;
    let base = usize::try_from(block.index).ok();
    match base.and_then(|index| bases.get(index)) {
        Some(BaseBlock::NativeBlock(Some(handle))) => read(handle, start, len),
        Some(BaseBlock::PooledBlock(Some(lent))) => {
            pools.with_lent(lent, |handle| read(handle, start, len))
        }
        _ => Err(corrupted("block is of another kind")),
    }
}

pub(crate) fn taken(pools: &Pools, bundle: &WorkBundle) -> Result<Vec<Vec<u8>>> {
    let of_input = |input: Option<&FrameData>| -> Result<Vec<u8>> {
        let buffers = input.map(|input| input.buffers.as_slice());
        let blocks = buffers.unwrap_or_default().iter();
        let blocks = blocks.flat_map(|buffer: &Buffer| &buffer.blocks);
        let read = blocks.map(|own| block(pools, &bundle.base_blocks, own));
        Ok(read.collect::<Result<Vec<_>>>()?.concat())
    };
    let works = bundle.works.iter();
    works.map(|work| of_input(work.input.as_ref())).collect()
}
