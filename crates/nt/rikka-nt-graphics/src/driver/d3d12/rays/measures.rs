use ash::vk;

use crate::gpu::{Device, Error};

const POOL_LEN: u32 = 256;

#[derive(Debug)]
struct Pool {
    raw: vk::QueryPool,
    kind: vk::QueryType,
    len: u32,
    used: u32,
}

#[derive(Debug, Default)]
pub(in crate::driver::d3d12) struct Measures {
    pools: Vec<Pool>,
}

impl Measures {
    pub(in crate::driver::d3d12) fn take(
        &mut self,
        device: &Device,
        kind: vk::QueryType,
        count: u32,
    ) -> Result<(vk::QueryPool, u32), Error> {
        let has_room = |pool: &Pool| pool.kind == kind && pool.used + count <= pool.len;
        let index = match self.pools.iter().position(has_room) {
            Some(index) => index,
            None => {
                let len = count.max(POOL_LEN);
                let information = vk::QueryPoolCreateInfo::default()
                    .query_type(kind)
                    .query_count(len);
                let raw = unsafe { device.raw.create_query_pool(&information, None)? };
                self.pools.push(Pool {
                    raw,
                    kind,
                    len,
                    used: 0,
                });
                self.pools.len() - 1
            }
        };
        let pool = &mut self.pools[index];
        let first = pool.used;
        pool.used += count;
        Ok((pool.raw, first))
    }

    pub(in crate::driver::d3d12) fn reset(&mut self) {
        for pool in &mut self.pools {
            pool.used = 0;
        }
    }

    pub(in crate::driver::d3d12) fn destroy(self, device: &Device) {
        for pool in self.pools {
            unsafe { device.raw.destroy_query_pool(pool.raw, None) };
        }
    }
}
