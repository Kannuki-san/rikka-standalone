use ade_tools::{IMAGE_SEARCH, WEB_FETCH};
use ade_web::{SearchKey, Web};
use rikka_image::Image;
use rikka_llm::json;
use rikka_net::{Client, Url};
use rikka_test_keyring::TestKeyring;
use rikka_test_llm::{Reply, Server};

use crate::support::Project;

fn project() -> Project {
    Project::fitted(|setup| setup.web(Web::builder().client(Client::builder()).build()))
}

fn site(body: String) -> Server {
    Server::routed(move |_| Reply::text(200, &body))
}

#[tokio::test]
async fn long_page_costs_its_start_and_leaves_the_rest_in_a_file() {
    let line = "A fact that nobody asked about yet.\n".repeat(20);
    let page = format!(
        "# Manual\n\n{line}{}",
        (1..=60)
            .map(|chapter| format!("\n## Chapter {chapter}\n\n{line}"))
            .collect::<String>()
    );
    let site = site(page.clone());
    let project = project();
    let address = format!("{}/manual.md", site.url());

    let reply = project
        .call(WEB_FETCH, json!({ "url": address }))
        .await
        .expect("page should be read");
    let told = reply.text();
    assert!(told.starts_with(&address), "{told}");
    assert!(told.len() < 8_000, "{} bytes", told.len());

    let saved = told
        .lines()
        .find_map(|line| line.strip_prefix("Whole text: ")?.split(' ').next())
        .expect("reply should name the saved text");
    assert!(saved.starts_with(".rikka/tmp/web/"), "{saved}");
    assert_eq!(project.read(saved), page);
    assert_eq!(project.read(".rikka/tmp/web/.gitignore"), "*\n");

    assert!(told.contains("\n… and 1 more\n"), "{told}");
    let (line, heading) = told
        .lines()
        .find(|line| line.ends_with("## Chapter 40"))
        .and_then(|line| line.split_once(": "))
        .expect("outline should list the chapter");
    let line: usize = line.parse().expect("outline should number its lines");
    assert_eq!(page.lines().nth(line - 1), Some(heading));
}

#[tokio::test]
async fn short_page_is_told_whole() {
    let site = site("fn main() {}\n".to_owned());
    let project = project();
    let address = format!("{}/main.rs", site.url());
    let reply = project
        .call(WEB_FETCH, json!({ "url": address }))
        .await
        .expect("page should be read");
    assert_eq!(reply.text(), format!("{address}\n\nfn main() {{}}\n"));
}

#[tokio::test(flavor = "multi_thread")]
async fn found_pictures_are_kept_with_their_page() {
    let Some(_keyring) = tokio::task::block_in_place(TestKeyring::unlocked) else {
        return;
    };
    SearchKey::new("brave-key")
        .expect("a key")
        .keep()
        .await
        .expect("the key is kept");
    let red = Image::from_rgba8(40, 30, [200, 30, 20, 255].repeat(1200)).expect("a picture");
    let png = red.encode(rikka_image::Format::Png).expect("its bytes");
    let pictures = Server::routed(move |_| Reply::file("image/png", &png));
    let address = pictures.url().to_owned();
    let search = Server::routed(move |_| {
        Reply::text(
            200,
            &json!({ "results": [{
                "title": "Red / fox!", "url": "https://foxes.example/red",
                "thumbnail": { "src": format!("{address}/small") },
                "properties": { "url": format!("{address}/large"), "width": 40, "height": 30 },
            }] })
            .to_string(),
        )
    });
    let project = Project::fitted(|setup| {
        let endpoint = Url::parse(search.url()).expect("an address");
        let web = Web::builder().client(Client::builder());
        setup.web(web.picture_endpoint(endpoint).build())
    });

    let sheet = project
        .call(IMAGE_SEARCH, json!({ "query": "fox" }))
        .await
        .expect("found");
    assert_eq!(
        sheet.text(),
        "1. Red / fox! · 40×30 · https://foxes.example/red"
    );
    assert_eq!(sheet.displayed_images().len(), 1);

    let kept = project
        .call(IMAGE_SEARCH, json!({ "query": "fox", "keep": [1, 7] }))
        .await
        .expect("kept");
    assert!(
        kept.text().contains(".rikka/works/found/Red-fox.png"),
        "{}",
        kept.text()
    );
    assert!(
        kept.text().contains("7. there are only 1"),
        "{}",
        kept.text()
    );
    let sources = project.read(".rikka/works/found/sources.md");
    assert!(sources.contains("Red-fox.png") && sources.contains("https://foxes.example/red"));
    assert_eq!(project.read(".rikka/works/.gitignore"), "*\n");
}
