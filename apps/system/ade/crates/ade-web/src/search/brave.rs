use std::time::Duration;

use rikka_format::truncate;
use rikka_html::Document;
use rikka_net::{Client, HeaderMap, Response, RetryPolicy, StatusCode, Url, header};
use serde::Deserialize;
use serde::de::DeserializeOwned;

use super::{Found, FoundPicture, Query, SearchKey};
use crate::error::{Error, Result};

const PAGES: &str = "https://api.search.brave.com/res/v1/web/search";
const PICTURES: &str = "https://api.search.brave.com/res/v1/images/search";
const TOKEN: &str = "x-subscription-token";
const RESET: &str = "x-ratelimit-reset";
const RESULTS: &str = "10";
const PICTURE_RESULTS: &str = "24";
const LONGEST_EXCERPT: usize = 300;
const LONGEST_QUERY: usize = 600;
const MOST_WORDS: usize = 75;
const LONGEST_PICTURE_QUERY: usize = 400;
const MOST_PICTURE_WORDS: usize = 50;
const ATTEMPTS: u32 = 4;
const SHORTEST_PAUSE: Duration = Duration::from_millis(500);
const LONGEST_PAUSE: Duration = Duration::from_secs(5);
const QUOTA_CODE: &str = "QUOTA_LIMITED";
const PLAN_CODE: &str = "OPTION_NOT_IN_PLAN";
const TOKEN_CODE: &str = "SUBSCRIPTION_TOKEN_INVALID";
const CHECKED_WITH: &str = "brave search";

#[derive(Debug)]
pub(crate) struct Brave {
    client: Client,
    pages: Url,
    pictures: Url,
}

#[derive(Debug, Deserialize)]
struct Answer {
    #[serde(default)]
    web: Option<Section>,
}

#[derive(Debug, Deserialize)]
struct Section {
    #[serde(default)]
    results: Vec<Entry>,
}

#[derive(Debug, Deserialize)]
struct Entry {
    url: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    page_age: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Gallery {
    #[serde(default)]
    results: Vec<Hung>,
}

#[derive(Debug, Deserialize)]
struct Hung {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    thumbnail: Option<Place>,
    #[serde(default)]
    properties: Option<Properties>,
}

#[derive(Debug, Deserialize)]
struct Place {
    #[serde(default)]
    src: Option<String>,
}

#[derive(Debug, Deserialize)]
struct Properties {
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    width: Option<u32>,
    #[serde(default)]
    height: Option<u32>,
}

#[derive(Debug, Default, Deserialize)]
struct Refusal {
    #[serde(default)]
    error: Reason,
}

#[derive(Debug, Default, Deserialize)]
struct Reason {
    #[serde(default)]
    code: String,
    #[serde(default)]
    detail: String,
}

enum Failure {
    Final(Error),
    Passing(Error, Duration),
}

impl Brave {
    pub(crate) fn new(client: Client, pages: Option<Url>, pictures: Option<Url>) -> Brave {
        let known = |address: &str| Url::parse(address).expect("Brave's endpoint parses");
        Brave {
            client,
            pages: pages.unwrap_or_else(|| known(PAGES)),
            pictures: pictures.unwrap_or_else(|| known(PICTURES)),
        }
    }

    pub(crate) async fn check(&self, key: &SearchKey) -> Result<()> {
        let checked = Query::new(CHECKED_WITH);
        let answer: Answer = self
            .ask(&self.pages, &page_parameters(&checked, "1"), key)
            .await?;
        drop(answer);
        Ok(())
    }

    pub(crate) async fn search(&self, query: &Query, key: &SearchKey) -> Result<Vec<Found>> {
        fits(&query.words, LONGEST_QUERY, MOST_WORDS)?;
        let answer: Answer = self
            .ask(&self.pages, &page_parameters(query, RESULTS), key)
            .await?;
        let results = answer.web.map(|web| web.results).unwrap_or_default();
        Ok(results.into_iter().map(Found::from).collect())
    }

    pub(crate) async fn pictures(&self, words: &str, key: &SearchKey) -> Result<Vec<FoundPicture>> {
        fits(words, LONGEST_PICTURE_QUERY, MOST_PICTURE_WORDS)?;
        let parameters = [("q", words), ("count", PICTURE_RESULTS), ("country", "ALL")];
        let gallery: Gallery = self.ask(&self.pictures, &parameters, key).await?;
        Ok(gallery.results.into_iter().filter_map(hung).collect())
    }

    async fn ask<T: DeserializeOwned>(
        &self,
        endpoint: &Url,
        parameters: &[(&str, &str)],
        key: &SearchKey,
    ) -> Result<T> {
        let mut attempt = 1;
        loop {
            let (error, pause) = match self.once(endpoint, parameters, key).await {
                Ok(answer) => return Ok(answer),
                Err(Failure::Final(error)) => return Err(error),
                Err(Failure::Passing(error, pause)) => (error, pause),
            };
            if attempt == ATTEMPTS {
                return Err(error);
            }
            let pause = pause.max(SHORTEST_PAUSE * attempt).min(LONGEST_PAUSE);
            tracing::debug!(%error, attempt, ?pause, "searching again");
            tokio::time::sleep(pause).await;
            attempt += 1;
        }
    }

    async fn once<T: DeserializeOwned>(
        &self,
        endpoint: &Url,
        parameters: &[(&str, &str)],
        key: &SearchKey,
    ) -> Result<T, Failure> {
        let response = self
            .client
            .get(endpoint.clone())
            .query(parameters)
            .header(header::ACCEPT, "application/json")
            .header(TOKEN, key.expose())
            .retry(RetryPolicy::never())
            .send()
            .await
            .map_err(unreached)?;
        if !response.is_success() {
            return Err(refused(response).await);
        }
        response.json().await.map_err(unreached)
    }
}

fn page_parameters<'a>(query: &'a Query, count: &'a str) -> Vec<(&'a str, &'a str)> {
    let mut parameters = vec![
        ("q", query.words.as_str()),
        ("count", count),
        ("result_filter", "web"),
        ("text_decorations", "false"),
    ];
    if let Some(freshness) = query.freshness {
        parameters.push(("freshness", freshness.code()));
    }
    parameters
}

fn fits(words: &str, characters: usize, most: usize) -> Result<()> {
    if words.is_empty() {
        return Err(Error::Query("it is empty".to_owned()));
    }
    if words.chars().count() > characters || words.split(' ').count() > most {
        return Err(Error::Query(format!(
            "it is over {characters} characters or {most} words"
        )));
    }
    Ok(())
}

/// A result that names both the picture and a small copy to choose it by.
fn hung(entry: Hung) -> Option<FoundPicture> {
    let properties = entry.properties?;
    Some(FoundPicture {
        title: plain(&entry.title.unwrap_or_default()),
        page: entry.url?,
        picture: properties.url?,
        thumbnail: entry.thumbnail?.src?,
        size: properties.width.zip(properties.height),
    })
}

impl From<Entry> for Found {
    fn from(entry: Entry) -> Found {
        Found {
            title: plain(&entry.title),
            address: entry.url,
            published: entry
                .page_age
                .and_then(|age| age.get(..10).map(str::to_owned)),
            excerpt: truncate(
                &plain(&entry.description.unwrap_or_default()),
                LONGEST_EXCERPT,
            )
            .into_owned(),
        }
    }
}

fn unreached(error: rikka_net::Error) -> Failure {
    let failed = Error::Search(error.to_string());
    match error.is_transient() {
        true => Failure::Passing(failed, Duration::ZERO),
        false => Failure::Final(failed),
    }
}

async fn refused(response: Response) -> Failure {
    let status = response.status();
    let resets = resets(response.headers());
    let body = response.bytes().await.unwrap_or_default();
    let reason = serde_json::from_slice::<Refusal>(&body)
        .unwrap_or_default()
        .error;
    match status {
        StatusCode::TOO_MANY_REQUESTS if reason.code == QUOTA_CODE => {
            Failure::Final(Error::QuotaSpent {
                resets: resets.get(1).copied(),
            })
        }
        StatusCode::TOO_MANY_REQUESTS => {
            Failure::Passing(Error::Limited, resets.first().copied().unwrap_or_default())
        }
        _ if reason.code == PLAN_CODE => Failure::Final(Error::NotInPlan),
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => Failure::Final(Error::KeyRefused),
        _ if reason.code == TOKEN_CODE => Failure::Final(Error::KeyRefused),
        _ if status.is_server_error() => Failure::Passing(
            Error::Search(format!("Brave answered {status}")),
            Duration::ZERO,
        ),
        _ if reason.detail.is_empty() => {
            Failure::Final(Error::Search(format!("Brave answered {status}")))
        }
        _ => Failure::Final(Error::Query(reason.detail)),
    }
}

fn resets(headers: &HeaderMap) -> Vec<Duration> {
    headers
        .get(RESET)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .split(',')
        .filter_map(|seconds| seconds.trim().parse().ok())
        .map(Duration::from_secs)
        .collect()
}

fn plain(markup: &str) -> String {
    Document::parse(markup)
        .text()
        .flat_map(str::split_whitespace)
        .collect::<Vec<_>>()
        .join(" ")
}
