use std::fmt::Write;
use std::hint::black_box;
use std::path::Path;
use std::time::{Duration, Instant};

use rikka_html::Article;
use rikka_test_bench::{Arguments, Timings};
use url::Url;

const SAMPLE_TIME: Duration = Duration::from_millis(500);
const ADDRESS: &str = "https://example.com/page";
const SECTIONS: [usize; 3] = [10, 100, 1000];
const SENTENCE: &str = "The quick brown fox jumps over the <em>lazy</em> dog &amp; keeps \
    <a href=\"/busy?a=1&amp;b=2\">every typesetter busy</a>, whatever the weather. ";

fn main() {
    let arguments = Arguments::read();
    let mut pages: Vec<(String, String)> = arguments
        .words()
        .map(|page| {
            let html = std::fs::read_to_string(page).expect("page should be readable UTF-8");
            let name = Path::new(page).file_stem().unwrap_or_default();
            (name.to_string_lossy().into_owned(), html)
        })
        .collect();
    if pages.is_empty() {
        pages = SECTIONS
            .map(|sections| (format!("{sections} sections"), article(sections)))
            .to_vec();
    }
    let address = Url::parse(ADDRESS).expect("address should parse");
    println!("| page | HTML bytes | Markdown bytes | median MB/s |");
    println!("|---|---:|---:|---:|");
    for (name, html) in &pages {
        let read = || Article::read(black_box(html), &address).into_markdown();
        let markdown = read().len();
        println!(
            "| {name} | {} | {markdown} | {:.0} |",
            html.len(),
            html.len() as f64 / 1e6 / timed(read).median().as_secs_f64()
        );
    }
}

fn timed<R>(mut run: impl FnMut() -> R) -> Timings {
    let begun = Instant::now();
    std::iter::from_fn(|| {
        (begun.elapsed() < SAMPLE_TIME).then(|| {
            let started = Instant::now();
            black_box(run());
            started.elapsed()
        })
    })
    .collect()
}

fn article(sections: usize) -> String {
    let mut page = String::from(
        "<!doctype html><html><head><title>Benchmark</title><style>p{margin:0}</style></head>\
         <body><nav><ul><li><a href=\"/\">Home</a></li></ul></nav><main><article><h1>Benchmark</h1>",
    );
    for section in 0..sections {
        let paragraph = SENTENCE.repeat(6);
        write!(
            page,
            "<section class=\"part\"><h2 id=\"part-{section}\">Part {section}</h2>\
             <p>{paragraph}</p><p>{paragraph}</p>\
             <ul><li>First</li><li>Second <code>item</code></li></ul>\
             <pre><code class=\"language-rust\">let answer = {section};\nprintln!(\"{{answer}}\");</code></pre>\
             <table><tr><th>Name</th><th>Value</th></tr><tr><td>part</td><td>{section}</td></tr></table>\
             </section>"
        )
        .expect("a string takes any text");
    }
    page.push_str("</article></main><footer>The end</footer></body></html>");
    page
}
