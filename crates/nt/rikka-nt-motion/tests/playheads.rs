use rikka_nt_motion::{Orders, Playhead};

use crate::assert_near;

const SECOND: i64 = 10_000_000;

fn at_progress(progress: f32) -> Orders {
    Orders {
        progress: Some(progress),
        ..Orders::NONE
    }
}

#[test]
fn stands_still_while_paused_and_goes_on_from_there() {
    let mut playhead = Playhead::default();
    let mut step = |second: i64, is_playing: bool| {
        playhead.advance(second * SECOND, is_playing, Orders::NONE, |_| 0.0)
    };
    assert_near(step(5, true), 0.0);
    assert_near(step(6, true), 1.0);
    assert_near(step(9, false), 1.0);
    assert_near(step(10, true), 2.0);
}

#[test]
fn goes_where_a_controller_sends_it_once() {
    let whole = |progress: f32| progress * 8.0;
    let mut playhead = Playhead::default();
    assert_near(playhead.advance(0, false, at_progress(0.5), whole), 4.0);
    assert_near(playhead.advance(SECOND, true, at_progress(0.5), whole), 5.0);
    assert_near(
        playhead.advance(SECOND, true, at_progress(0.25), whole),
        2.0,
    );
    let backwards = Orders {
        progress: Some(0.25),
        rate: -2.0,
    };
    assert_near(
        playhead.advance(SECOND * 3 / 2, true, backwards, whole),
        1.0,
    );
    assert_near(playhead.advance(SECOND * 9, true, backwards, whole), 0.0);
}
