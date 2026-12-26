use rikka_nt_taskbar::{Balloon, Order, OrderKind, Severity};

const LEN: usize = 8 + 956;

fn sent(kind: u32, flags: u32, change: impl FnOnce(&mut dyn FnMut(usize, &[u8]))) -> Vec<u8> {
    let mut bytes = vec![0; LEN];
    let mut put = |at: usize, part: &[u8]| bytes[8 + at..][..part.len()].copy_from_slice(part);
    put(0, &956u32.to_le_bytes());
    put(4, &0x1_0020u32.to_le_bytes());
    put(8, &7u32.to_le_bytes());
    put(12, &flags.to_le_bytes());
    change(&mut put);
    bytes[..4].copy_from_slice(&0x3475_3423u32.to_le_bytes());
    bytes[4..8].copy_from_slice(&kind.to_le_bytes());
    bytes
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

#[test]
fn icon_with_all_its_parts_is_read() {
    let bytes = sent(0, 0x1f, |put| {
        put(16, &0x8001u32.to_le_bytes());
        put(20, &0x2_0044u32.to_le_bytes());
        put(24, &wide("接続済み"));
        put(280, &1u32.to_le_bytes());
        put(284, &1u32.to_le_bytes());
        put(288, &wide("text"));
        put(804, &wide("title"));
        put(932, &2u32.to_le_bytes());
    });
    let order = Order::read(&bytes).unwrap();
    assert_eq!(order.kind, OrderKind::Add);
    assert_eq!((order.window, order.number), (0x1_0020, 7));
    assert_eq!(order.callback, Some(0x8001));
    assert_eq!(order.icon, Some(0x2_0044));
    assert_eq!(order.tip.as_deref(), Some("接続済み"));
    assert_eq!(order.is_hidden, Some(true));
    assert_eq!(order.identifier, None);
    let balloon = Balloon {
        title: "title".to_owned(),
        text: "text".to_owned(),
        severity: Severity::Warning,
        icon: None,
    };
    assert_eq!(order.balloon, Some(balloon));
}

#[test]
fn parts_left_out_say_nothing() {
    let bytes = sent(1, 0x02, |put| put(24, &wide("not meant")));
    let order = Order::read(&bytes).unwrap();
    assert_eq!(order.kind, OrderKind::Modify);
    assert_eq!(order.icon, Some(0));
    assert_eq!((order.tip, order.callback), (None, None));
    assert_eq!((order.is_hidden, order.balloon), (None, None));
}

#[test]
fn versions_and_foreign_data_are_told_apart() {
    let version = sent(4, 0, |put| put(800, &4u32.to_le_bytes()));
    assert_eq!(
        Order::read(&version).unwrap().kind,
        OrderKind::SetVersion(4)
    );
    let mut foreign = version.clone();
    foreign[0] ^= 1;
    assert_eq!(Order::read(&foreign), None);
    assert_eq!(Order::read(&version[..100]), None);
}
