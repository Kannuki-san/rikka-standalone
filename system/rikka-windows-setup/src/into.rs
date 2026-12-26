use std::path::Path;

use futures_util::StreamExt as _;
use rikka_nt_home::Bases;
use rikka_nt_provision::Step;
use rikka_nt_setup::{Job, Order, Release};

use crate::error::{Error, Result};

pub(crate) async fn install(folder: impl AsRef<Path>, language: &str) -> Result<()> {
    let job = Job::start(Order {
        release: Release::in_language(language),
        bases: Bases::new(folder.as_ref()),
    });
    let mut updates = Box::pin(job.updates());
    let mut shown = None;
    while let Some(status) = updates.next().await {
        match Step::from(&status) {
            Step::Running(progress) => {
                let percent = progress.fraction().map(|share| (share * 100.0) as u32);
                if percent != shown {
                    shown = percent;
                    println!("{}%", percent.unwrap_or_default());
                }
            }
            Step::Done => return Ok(()),
            Step::Failed(failure) => return Err(Error::Install(failure)),
        }
    }
    Ok(())
}
