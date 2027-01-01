use std::time::{Duration, Instant};

use rikka_llm::{Error, Result, wire};
use rikka_net::{Client, RetryPolicy, header};
use rikka_sync::Mutex;

const MANIFEST: &str = "https://antigravity-hub-auto-updater-974169037036.us-central1.run.app/manifest/latest-arm64-mac.yml";
const MANIFEST_LIMIT: usize = 4096;
const MANIFEST_TIMEOUT: Duration = Duration::from_secs(5);
const FRESH_FOR: Duration = Duration::from_secs(6 * 60 * 60);
const RETRY_AFTER: Duration = Duration::from_secs(15 * 60);
const FALLBACK: &str = "2.43.1";

struct Known {
    version: String,
    due: Instant,
}

static KNOWN: Mutex<Option<Known>> = Mutex::new(None);
static REFRESHING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub(crate) fn agent() -> String {
    let arch = match std::env::consts::ARCH {
        "x86_64" => "amd64",
        "aarch64" => "arm64",
        arch => arch,
    };
    format!(
        "antigravity/hub/{} (aidev_client; os_type={}; arch={arch})",
        version(),
        std::env::consts::OS
    )
}

pub(crate) async fn refresh() {
    renew(REFRESHING.lock().await).await;
}

fn version() -> String {
    if is_due()
        && let Ok(runtime) = tokio::runtime::Handle::try_current()
        && let Ok(turn) = REFRESHING.try_lock()
    {
        runtime.spawn(renew(turn));
    }
    KNOWN
        .lock()
        .as_ref()
        .map_or_else(|| FALLBACK.to_owned(), |known| known.version.clone())
}

fn is_due() -> bool {
    KNOWN
        .lock()
        .as_ref()
        .is_none_or(|known| known.due <= Instant::now())
}

async fn renew(_turn: tokio::sync::MutexGuard<'static, ()>) {
    if !is_due() {
        return;
    }
    let latest = latest().await;
    let mut known = KNOWN.lock();
    *known = Some(match latest {
        Ok(version) => Known {
            version,
            due: Instant::now() + FRESH_FOR,
        },
        Err(error) => {
            tracing::warn!("failed to read the latest Antigravity release: {error}");
            Known {
                version: known
                    .take()
                    .map_or_else(|| FALLBACK.to_owned(), |kept| kept.version),
                due: Instant::now() + RETRY_AFTER,
            }
        }
    });
}

async fn latest() -> Result<String> {
    let manifest = Client::builder()
        .timeout(MANIFEST_TIMEOUT)
        .retry(RetryPolicy::never())
        .cookies(false)
        .build()
        .map_err(wire::translate)?
        .get(MANIFEST)
        .header(header::CACHE_CONTROL, "no-cache")
        .send()
        .await
        .map_err(wire::translate)?
        .error_for_status()
        .await
        .map_err(wire::translate)?
        .bytes_limited(MANIFEST_LIMIT)
        .await
        .map_err(wire::translate)?;
    released(&String::from_utf8_lossy(&manifest))
        .ok_or_else(|| Error::Malformed("the release manifest names no version".to_owned()))
}

fn released(manifest: &str) -> Option<String> {
    manifest
        .lines()
        .find_map(|line| line.strip_prefix("version:"))
        .map(|version| version.trim().trim_matches(['"', '\'']))
        .filter(|version| is_release(version))
        .map(str::to_owned)
}

fn is_release(version: &str) -> bool {
    let parts: Vec<&str> = version.split('.').collect();
    parts.len() == 3
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
}
