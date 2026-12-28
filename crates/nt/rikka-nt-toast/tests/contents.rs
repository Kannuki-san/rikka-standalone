use rikka_nt_toast::{Action, Contents};

#[test]
fn generic_notification_is_read() {
    let xml = r#"<toast launch="open=5&amp;x" scenario="reminder"><visual>
        <binding template="ToastGeneric"><text>題名</text><text>one</text><text> two </text>
        <image src="file:///C:/a.png"/><image placement="appLogoOverride" src="file:///C:/logo.png"/>
        </binding></visual><actions><input id="reply" type="text"/>
        <action content="Yes" arguments="yes"/><action content="Later" arguments="snooze" activationType="system"/>
        <action content="More" arguments="more" placement="contextMenu"/></actions></toast>"#;
    let contents = Contents::read(xml).unwrap();
    let expected = Contents {
        title: "題名".to_owned(),
        body: "one\ntwo".to_owned(),
        launch: "open=5&x".to_owned(),
        picture: Some("file:///C:/logo.png".to_owned()),
        actions: vec![Action {
            label: "Yes".to_owned(),
            arguments: "yes".to_owned(),
        }],
        is_urgent: true,
    };
    assert_eq!(contents, expected);
}

#[test]
fn old_template_and_other_xml_are_told_apart() {
    let old = "<toast><visual><binding template='ToastText02'><text id='1'>head</text>\
               <text id='2'>line</text></binding></visual></toast>";
    let contents = Contents::read(old).unwrap();
    assert_eq!((&*contents.title, &*contents.body), ("head", "line"));
    assert!(!contents.is_urgent && contents.actions.is_empty() && contents.picture.is_none());
    assert_eq!(Contents::read("<tile/>"), None);
    assert_eq!(Contents::read("no xml"), None);
}
