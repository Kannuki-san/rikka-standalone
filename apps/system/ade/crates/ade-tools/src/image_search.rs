use std::fmt::Write as _;
use std::fs::OpenOptions;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use ade_web::{Error as WebError, FoundPicture, Web};
use ade_works::{Works, names};
use rikka_agent::{Function, Reply};
use rikka_contact_sheet::{ContactSheet, Tile, tile_size};
use rikka_file_edit::Files;
use rikka_fs::Replace;
use rikka_llm::{Image, Picture, Schema, Tool, Value};
use rikka_prompt::{Facts, Prompt};
use serde::Deserialize;
use tokio::task::JoinSet;

use crate::error::{Error, Result};
use crate::web_search::KEYLESS;

const FOUND: &str = "found";
const SOURCES: &str = "sources.md";
const WIDEST: u32 = 320;
const ASPECT: f64 = 4.0 / 3.0;
const LONGEST_NAME: usize = 48;

type Told<T> = std::result::Result<T, String>;

#[derive(Debug, Deserialize)]
struct Args {
    query: String,
    #[serde(default)]
    keep: Vec<usize>,
}

pub(crate) fn declare(
    web: &Web,
    files: &Arc<Files>,
    prompt: &Prompt,
    facts: &Facts,
) -> Result<Function> {
    let numbers = Schema::array(Schema::integer()).describe(prompt.param("keep", facts)?);
    let tool = Tool::new(prompt.name())
        .description(prompt.body(facts)?)
        .string("query", prompt.param("query", facts)?)
        .param("keep", numbers)
        .optional("keep")
        .build()
        .map_err(|error| Error::Undeclarable {
            name: prompt.name().to_owned(),
            reason: error.to_string(),
        })?;

    let web = web.clone();
    let files = Arc::clone(files);
    Ok(Function::new(tool, move |input: Value| {
        let (web, files) = (web.clone(), Arc::clone(&files));
        async move { run(&web, &files, input).await }
    }))
}

async fn run(web: &Web, files: &Files, input: Value) -> Told<Reply> {
    let args: Args =
        serde_json::from_value(input).map_err(|error| format!("invalid arguments: {error}"))?;
    let found = web
        .search_pictures(&args.query)
        .await
        .map_err(|error| match error {
            WebError::Keyless => KEYLESS.to_owned(),
            error => error.to_string(),
        })?;
    if found.is_empty() {
        return Ok(Reply::new("No pictures were found."));
    }
    match args.keep.is_empty() {
        true => gallery(web, &found).await,
        false => keep(web, files, &found, &args.keep).await,
    }
}

async fn gallery(web: &Web, found: &[FoundPicture]) -> Told<Reply> {
    let layout = tile_size(found.len(), ASPECT, WIDEST);
    let mut fetching = JoinSet::new();
    for (index, picture) in found.iter().enumerate() {
        let (web, address) = (web.clone(), picture.thumbnail.clone());
        fetching.spawn(async move {
            let bytes = web
                .fetch(&address)
                .await
                .map_err(|error| error.to_string())?;
            let small = tokio::task::spawn_blocking(move || {
                rikka_image::read(&*bytes)
                    .decode()
                    .and_then(|picture| picture.thumbnail(layout.width, layout.height))
            });
            let small = small.await.map_err(|error| error.to_string())?;
            let small = small.map_err(|error| error.to_string())?;
            let (width, height) = small.dimensions();
            Ok::<_, String>((
                index,
                Tile {
                    width,
                    height,
                    rgba: small.into_rgba8(),
                    label: Some((index + 1).to_string()),
                },
            ))
        });
    }
    let mut tiles = Vec::with_capacity(found.len());
    while let Some(fetched) = fetching.join_next().await {
        match fetched.map_err(|error| error.to_string()).flatten() {
            Ok(tile) => tiles.push(tile),
            Err(error) => tracing::debug!(%error, "a small picture is missing"),
        }
    }
    tiles.sort_by_key(|(index, _)| *index);

    let shown: Vec<usize> = tiles.iter().map(|(index, _)| *index).collect();
    let mut told = String::new();
    for (index, picture) in found.iter().enumerate() {
        let _ = write!(told, "{}. {}", index + 1, picture.title);
        if let Some((width, height)) = picture.size {
            let _ = write!(told, " · {width}×{height}");
        }
        let _ = write!(told, " · {}", picture.page);
        if !shown.contains(&index) {
            told.push_str(" · not on the sheet");
        }
        told.push('\n');
    }
    let reply = Reply::new(told.trim_end());
    if tiles.is_empty() {
        return Ok(reply);
    }
    let tiles = tiles.into_iter().map(|(_, tile)| tile).collect();
    let sheet = ContactSheet::new(tiles, layout.columns)
        .png()
        .map_err(|error| error.to_string())?;
    Ok(reply.display(Image::png(sheet)))
}

async fn keep(web: &Web, files: &Files, found: &[FoundPicture], numbers: &[usize]) -> Told<Reply> {
    let folder = Works::of(files.root()).place(FOUND)?;
    let mut fetching = JoinSet::new();
    for (order, number) in numbers.iter().enumerate() {
        let picture = number.checked_sub(1).and_then(|index| found.get(index));
        let (web, picture, most) = (web.clone(), picture.cloned(), found.len());
        fetching.spawn(async move {
            let fetched = match picture {
                Some(picture) => fetch(&web, picture)
                    .await
                    .map_err(|reason| format!("not kept: {reason}")),
                None => Err(format!("there are only {most} pictures")),
            };
            (order, fetched)
        });
    }
    let mut fetched = fetching.join_all().await;
    fetched.sort_by_key(|(order, _)| *order);

    let saving = tokio::task::spawn_blocking(move || {
        let save = |fetched: Told<Fetched>| {
            let fetched = fetched?;
            let path = save(&fetched, &folder).map_err(|error| format!("not kept: {error}"))?;
            Ok((path, fetched))
        };
        let saved = fetched.into_iter().map(|(_, fetched)| save(fetched));
        saved.collect::<Vec<Told<(PathBuf, Fetched)>>>()
    });
    let saved = saving.await.map_err(|error| error.to_string())?;

    let lines = numbers
        .iter()
        .zip(&saved)
        .map(|(number, saved)| match saved {
            Ok((path, Fetched { picture, size, .. })) => format!(
                "{number}. {}, {}×{}, from {}",
                files.relative_path(path),
                size.0,
                size.1,
                picture.page
            ),
            Err(reason) => format!("{number}. {reason}"),
        });
    let told = lines.collect::<Vec<String>>().join("\n");
    match saved.iter().any(Result::is_ok) {
        true => Ok(Reply::new(told)),
        false => Err(told),
    }
}

/// A picture as it will be kept.
struct Fetched {
    picture: FoundPicture,
    size: (u32, u32),
    extension: &'static str,
    bytes: Vec<u8>,
}

async fn fetch(web: &Web, picture: FoundPicture) -> Told<Fetched> {
    let bytes = web
        .fetch(&picture.picture)
        .await
        .map_err(|error| error.to_string())?;
    let reading = tokio::task::spawn_blocking(move || {
        let unreadable = |error| format!("{} is no picture that opens: {error}", picture.picture);
        let probed = rikka_image::read(&*bytes).probe().map_err(unreadable)?;
        let size = probed.dimensions();
        let (extension, bytes) = match Picture::sniff(&bytes) {
            Some(known) => (known.media.extension(), bytes.to_vec()),
            None => {
                let decoded = rikka_image::read(&*bytes).decode().map_err(unreadable)?;
                let png = decoded.encode(rikka_image::Format::Png);
                ("png", png.map_err(unreadable)?)
            }
        };
        Ok(Fetched {
            picture,
            size,
            extension,
            bytes,
        })
    });
    reading.await.map_err(|error| error.to_string())?
}

fn save(fetched: &Fetched, folder: &Path) -> std::io::Result<PathBuf> {
    let Fetched {
        picture, extension, ..
    } = fetched;
    let stem = stem(&picture.title);
    let mut staged = Replace::new(folder.join(format!("{stem}.{extension}"))).stage()?;
    staged.write_all(&fetched.bytes)?;
    let path = staged.commit_unused(names(folder, &stem, extension))?;

    let mut sources = OpenOptions::new()
        .create(true)
        .append(true)
        .open(folder.join(SOURCES))?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let today = jiff::ZonedDateTime::now().strftime("%Y-%m-%d");
    writeln!(
        sources,
        "- {name}: \"{}\", {}, picture {}, taken {today}",
        picture.title, picture.page, picture.picture
    )?;
    Ok(path)
}

/// A file name in the words of the title.
fn stem(title: &str) -> String {
    let words: Vec<&str> = title
        .split(|one: char| !one.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let stem: String = words.join("-").chars().take(LONGEST_NAME).collect();
    match stem.trim_end_matches('-') {
        "" => "picture".to_owned(),
        stem => stem.to_owned(),
    }
}
