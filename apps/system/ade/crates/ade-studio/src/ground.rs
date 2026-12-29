use std::time::Duration;

use ade_works::Works;
use rikka_image_edit::Imaging;
use rikka_picture::SharedGpu;
use rikka_tool::Reply;

const GPU_PATIENCE: Duration = Duration::from_secs(10);

/// The working files of the folder the workshop is started in.
pub(crate) fn works() -> Result<Works, String> {
    let folder = std::env::current_dir().map_err(|error| error.to_string())?;
    Ok(Works::of(&folder))
}

pub(crate) fn imaging() -> Result<Imaging, String> {
    let compute = SharedGpu::compute(GPU_PATIENCE).ok_or("no GPU can compute here")?;
    Ok(Imaging::shared(&compute))
}

type Answer = Result<Reply, String>;

/// Hands an order in through `order` and waits for what the workshop answers.
pub(crate) fn ask(
    order: impl FnOnce(Box<dyn FnOnce(Answer) + Send>),
) -> impl Future<Output = Answer> + Send + 'static {
    let asked = rikka_assist::ask(
        |answer| {
            order(Box::new(move |reply| {
                let _ = answer.send(reply);
            }));
            Ok::<(), rikka_assist::Unanswered>(())
        },
        None,
    );
    async move { asked.await.map_err(|unanswered| unanswered.to_string())? }
}
