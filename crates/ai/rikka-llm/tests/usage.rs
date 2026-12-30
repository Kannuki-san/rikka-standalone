use rikka_llm::wire::{remaining, window};
use rikka_llm::{Price, Scope, Span, Usage, Window};

#[test]
fn the_tightest_window_runs_out_first() {
    let used = |span, percent| window(Scope::Everything, span, percent, None);
    let left = |part: &str, count| remaining(Scope::Part(part.to_owned()), Span::Unnamed, count);
    let cases = [
        (Vec::new(), None),
        (
            vec![used(Span::Session, 0.0), used(Span::Weekly, 62.0)],
            Some(1),
        ),
        (
            vec![used(Span::Session, 10.0), used(Span::Weekly, 10.0)],
            Some(0),
        ),
        (vec![left("Lite", 69), left("Max", 20)], Some(1)),
        (vec![used(Span::Weekly, 60.0), left("Max", 0)], Some(1)),
    ];
    for (windows, tightest) in cases {
        assert_eq!(
            Window::tightest(&windows),
            tightest.map(|at: usize| &windows[at]),
            "{windows:?}"
        );
    }
}

#[test]
fn token_kinds_use_their_own_rate() {
    let usage = Usage {
        input: 1_000_000,
        output: 1_000_000,
        cache_read: 1_000_000,
        cache_write: 1_000_000,
        reasoning: 500_000,
    };

    assert!((Price::new(5.0, 25.0).cost(usage) - (5.0 + 25.0 + 0.5 + 6.25)).abs() < 1e-9);
}
