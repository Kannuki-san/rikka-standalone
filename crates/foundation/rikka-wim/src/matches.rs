use crate::error::Damaged;

#[inline(always)]
pub(crate) fn repeat(
    output: &mut [u8],
    at: usize,
    offset: usize,
    len: usize,
) -> Result<(), Damaged> {
    const STEP: usize = 16;
    if offset == 0 || offset > at || len > output.len() - at {
        return Err(Damaged);
    }
    let from = at - offset;
    if offset >= STEP && len + STEP <= output.len() - at {
        let (before, after) = output.split_at_mut(at);
        if offset >= len + STEP {
            let source = &before[from..from + len.next_multiple_of(STEP)];
            for (to, from) in after
                .as_chunks_mut::<STEP>()
                .0
                .iter_mut()
                .zip(source.as_chunks::<STEP>().0)
            {
                *to = *from;
            }
            return Ok(());
        }
        for done in (0..len).step_by(STEP) {
            let mut step = [0; STEP];
            step.copy_from_slice(&output[from + done..][..STEP]);
            output[at + done..][..STEP].copy_from_slice(&step);
        }
        return Ok(());
    }
    if offset == 1 {
        let byte = output[from];
        output[at..at + len].fill(byte);
        return Ok(());
    }
    for index in 0..len {
        output[at + index] = output[from + index];
    }
    Ok(())
}
