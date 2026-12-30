use browser_model::{Closed, Layout, Saved, TabId, WindowId};
use browser_store::CLOSED_TABS_KEPT;

#[test]
fn private_window_keeps_only_its_latest_closed_tabs() {
    let mut layout = Layout::new(WindowId(1), true, None);
    let extra = 3;
    let tabs: Vec<TabId> = (1..)
        .map(TabId::from_raw)
        .take(CLOSED_TABS_KEPT + extra)
        .collect();
    for tab in &tabs {
        layout.remember_closed(Closed {
            tab: *tab,
            space: None,
            saved: Saved::default(),
            session: None,
        });
    }
    let reopened: Vec<TabId> = std::iter::from_fn(|| layout.take_closed())
        .map(|closed| closed.tab)
        .collect();
    let latest: Vec<TabId> = tabs.into_iter().skip(extra).rev().collect();
    assert_eq!(reopened, latest);
}
