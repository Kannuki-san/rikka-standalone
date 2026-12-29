use rikka_nt_hazards::{Access, Hazards, Marks, Phase};
use rikka_vulkan::vk::{AccessFlags2 as A, MemoryBarrier2, PipelineStageFlags2 as S};

fn run(hazards: &mut Hazards, uses: &[(&Marks, Access)]) -> Option<MemoryBarrier2<'static>> {
    let mut needed = rikka_nt_hazards::Phases::default();
    for (marks, access) in uses {
        needed |= hazards.needed(marks, *access);
    }
    let barrier = (!needed.is_empty()).then(|| hazards.show(needed));
    for (marks, access) in uses {
        hazards.note(marks, *access);
    }
    barrier
}

#[test]
fn a_barrier_reaches_only_who_waits_and_comes_from_who_wrote() {
    let (mut hazards, target) = (Hazards::default(), Marks::default());
    let drawn = run(&mut hazards, &[(&target, Access::writing(Phase::Colors))]);
    assert!(drawn.is_none());
    let barrier = run(&mut hazards, &[(&target, Access::reading(Phase::Kernels))]).unwrap();
    assert_eq!(barrier.src_stage_mask, S::COLOR_ATTACHMENT_OUTPUT);
    assert_eq!(barrier.src_access_mask, A::COLOR_ATTACHMENT_WRITE);
    assert_eq!(barrier.dst_stage_mask, S::COMPUTE_SHADER);
    assert_eq!(barrier.dst_access_mask, A::SHADER_READ | A::SHADER_WRITE);
}

#[test]
fn each_phase_is_shown_a_write_once() {
    let (mut hazards, buffer) = (Hazards::default(), Marks::default());
    run(&mut hazards, &[(&buffer, Access::writing(Phase::Kernels))]);
    for phase in [Phase::Pixels, Phase::Arguments, Phase::Inputs] {
        let reads = [(&buffer, Access::reading(phase))];
        let barrier = run(&mut hazards, &reads).unwrap();
        assert!(
            barrier.src_stage_mask.contains(S::COMPUTE_SHADER),
            "{phase:?}"
        );
        assert_eq!(barrier.src_access_mask, A::SHADER_WRITE, "{phase:?}");
        assert!(run(&mut hazards, &reads).is_none(), "{phase:?}");
    }
}

#[test]
fn writes_wait_for_reads_in_other_phases() {
    let (mut hazards, texture) = (Hazards::default(), Marks::default());
    run(&mut hazards, &[(&texture, Access::reading(Phase::Pixels))]);
    let writes = [(&texture, Access::writing(Phase::Transfers))];
    let barrier = run(&mut hazards, &writes).unwrap();
    assert_eq!(barrier.src_stage_mask, S::FRAGMENT_SHADER);
    assert_eq!(barrier.src_access_mask, A::empty());
    assert_eq!(barrier.dst_stage_mask, S::ALL_TRANSFER);
}

#[test]
fn what_one_barrier_left_out_the_next_one_shows() {
    let mut hazards = Hazards::default();
    let (first, second) = (Marks::default(), Marks::default());
    run(&mut hazards, &[(&first, Access::writing(Phase::Colors))]);
    run(&mut hazards, &[(&second, Access::writing(Phase::Kernels))]);
    assert!(run(&mut hazards, &[(&first, Access::reading(Phase::Pixels))]).is_some());
    assert!(run(&mut hazards, &[(&second, Access::reading(Phase::Pixels))]).is_none());
    let barrier = run(&mut hazards, &[(&second, Access::reading(Phase::Inputs))]).unwrap();
    assert!(barrier.src_stage_mask.contains(S::COMPUTE_SHADER));
    assert_eq!(barrier.dst_stage_mask, S::VERTEX_INPUT);
}

#[test]
fn consecutive_writes_of_a_phase_stay_in_order() {
    let (mut hazards, shared) = (Hazards::default(), Marks::default());
    let writes = [(&shared, Access::writing(Phase::Kernels))];
    assert!(run(&mut hazards, &writes).is_none());
    for _ in 0..2 {
        assert!(run(&mut hazards, &writes).is_some());
    }
}

#[test]
fn everything_is_seen_behind_a_full_barrier() {
    let (mut hazards, texture) = (Hazards::default(), Marks::default());
    run(&mut hazards, &[(&texture, Access::writing(Phase::Streams))]);
    let barrier = hazards.show_everything();
    assert_eq!(barrier.src_stage_mask, S::ALL_COMMANDS);
    for phase in [Phase::Arguments, Phase::Constants, Phase::Depths] {
        assert!(hazards.needed(&texture, Access::writing(phase)).is_empty());
    }
}
