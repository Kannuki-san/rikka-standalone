use rikka_nt_provision::service::{ACTION, SERVICE};
use rikka_xml::Element;

const USER: &str = "rikka-windows";

fn parsed(source: &str) -> Element<'_> {
    rikka_xml::parse(source).expect("shipped XML is valid")
}

fn values<'a>(unit: &'a str, key: &str) -> Vec<&'a str> {
    unit.lines()
        .filter_map(|line| line.split_once('='))
        .filter(|(known, _)| *known == key)
        .map(|(_, value)| value)
        .collect()
}

#[test]
fn only_its_own_user_owns_the_name() {
    let conf = parsed(include_str!("../os.rikka.WindowsSetup1.conf"));
    let owners: Vec<_> = conf
        .children_named("policy")
        .flat_map(|policy| {
            let allowed = policy.children_named("allow");
            allowed.filter_map(|allow| Some((policy.attribute("user"), allow.attribute("own")?)))
        })
        .collect();
    assert_eq!(owners, [(Some(USER), SERVICE)]);
}

#[test]
fn polkit_lets_its_user_check_the_callers() {
    let policy = parsed(include_str!("../os.rikka.windows-setup.policy"));
    let mut actions = policy.children_named("action");
    let action = actions.next().expect("there is an action");
    let owners: Vec<_> = action
        .children_named("annotate")
        .filter(|note| note.attribute("key") == Some("org.freedesktop.policykit.owner"))
        .map(|note| note.text().into_owned())
        .collect();
    assert_eq!(owners, [format!("unix-user:{USER}")]);
}

#[test]
fn whoever_sits_at_the_machine_may_ask() {
    let policy = parsed(include_str!("../os.rikka.windows-setup.policy"));
    let mut actions = policy.children_named("action");
    let action = actions.next().expect("there is an action");
    assert_eq!(action.attribute("id"), Some(ACTION));
    let answer = |tag: &str| {
        let mut nodes = action.descendants();
        let found = nodes.find(|node| node.name() == tag);
        found.map(|node| node.text().into_owned())
    };
    assert_eq!(answer("allow_any").as_deref(), Some("auth_admin"));
    assert_eq!(answer("allow_active").as_deref(), Some("yes"));
}

#[test]
fn it_writes_where_windows_is_looked_for() {
    let unit = include_str!("../rikka-windows-setup.service.in");
    assert_eq!(values(unit, "User"), [USER]);
    assert_eq!(values(unit, "BusName"), [SERVICE]);
    let shared = rikka_nt_home::Bases::shared();
    let state = std::path::Path::new("/var/lib").join(values(unit, "StateDirectory")[0]);
    assert_eq!(shared.folder(), state);
    let activation = include_str!("../os.rikka.WindowsSetup1.service.in");
    assert_eq!(values(activation, "Name"), [SERVICE]);
}
