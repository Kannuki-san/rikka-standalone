use std::future::Future;
use std::path::PathBuf;

use ade_turns::Turns;
use rikka_sync::Mutex;
use rikka_tool::Reply;

#[derive(Debug, Default)]
pub(crate) struct Usage {
    pub(crate) starting: tokio::sync::Mutex<()>,
    pub(crate) turns: Turns,
    rested: Mutex<Option<Vec<PathBuf>>>,
}

impl Usage {
    pub(crate) fn rested(&self, files: Vec<PathBuf>) {
        *self.rested.lock() = Some(files);
    }

    pub(crate) async fn attend(
        &self,
        kit: &str,
        call: impl Future<Output = Result<Reply, String>>,
    ) -> Result<Reply, String> {
        let _at_work = self.turns.at_work();
        let answer = call.await;
        let Some(files) = self.rested.lock().take() else {
            return answer;
        };
        Reply::append_to(answer, &format!("\n\n{}", closed(kit, &files)))
    }
}

fn closed(kit: &str, files: &[PathBuf]) -> String {
    let closed = format!("{kit} had closed since your last call, since nobody used it for a while");
    match files {
        [] => format!("({closed})"),
        files => {
            let files: Vec<String> = files
                .iter()
                .map(|file| file.display().to_string())
                .collect();
            format!("({closed}; open were {})", files.join(", "))
        }
    }
}
