use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;

use ade_bench::make_room;
use ade_video_tools::{ExportOrder, ExportRange};
use rikka_tool::{Advance, Progress, Reply};
use rikka_video_export::{Job, Order, Phase, Range, Report, Resolution, Settings, Span, Summary};

use crate::activity::Activity;
use crate::desk::Desk;
use crate::{Told, words};

const LOOK_UP: Duration = Duration::from_millis(200);

impl Desk {
    pub(crate) fn export(&mut self, order: &ExportOrder, progress: &Progress) -> Told<Reply> {
        let (order, total) = self.ordered(order)?;
        let imaging = self.imaging()?;
        let (tell, reports) = channel();
        let mut job = Job::start(order, imaging, move |report| {
            let _ = tell.send(report);
        })
        .map_err(|error| format!("the export did not start: {error}"))?;
        loop {
            if self.closing.is_cancelled() {
                job.cancel();
            }
            let report = match reports.recv_timeout(LOOK_UP) {
                Ok(report) => report,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => {
                    return Err("the export stopped without a word".to_owned());
                }
            };
            let frame = match &report {
                Report::Previewed(frame) => Some(frame.clone()),
                _ => None,
            };
            let is_step = frame.is_some() || matches!(report, Report::Advanced { .. });
            job.hear(report);
            if is_step {
                progress.report(Advance::new(job.done() as f64, total as f64));
                self.tell(Activity::Renders {
                    done: job.done(),
                    total,
                    frame,
                });
            }
            match job.phase() {
                Phase::Done(summary) => return Ok(exported(summary)),
                Phase::Failed(error) => return Err(format!("the export failed: {error}")),
                Phase::Cancelled => return Err("the export was cancelled".to_owned()),
                Phase::Preparing | Phase::Rendering | Phase::Finishing | Phase::Cancelling => {}
            }
        }
    }

    fn ordered(&self, order: &ExportOrder) -> Told<(Order, u64)> {
        let held = self.held()?;
        let project = held.project();
        if project.is_empty() {
            return Err("the timeline is empty".to_owned());
        }
        let format = project.format();
        let mut settings = Settings {
            target: order.target,
            ..Settings::default()
        };
        if let Some(quality) = order.quality {
            settings.video = settings.video.with_preset(quality, format);
        }
        if let Some(side) = order.short_side {
            let resolution = Resolution::Short(side);
            if !resolution.fits(format) {
                return Err(format!(
                    "{side} px is more than four times the project's size"
                ));
            }
            settings.video.resolution = resolution;
            settings.still.resolution = resolution;
        }
        let extension = settings.extension();
        let path: PathBuf = match &order.path {
            Some(path) => rikka_fs::with_extension(path, extension),
            None => self
                .works
                .folder()
                .join(format!("{}.{extension}", held.name)),
        };
        self.works.ready()?;
        make_room(&path)?;
        let clock = self.clock()?;
        let span = match &order.range {
            ExportRange::Whole => Span::resolve(project, Range::Whole),
            ExportRange::Marks => Span::resolve(project, Range::Marks),
            ExportRange::Span(span) => {
                let frames = span.frames(&clock)?;
                Span::new(frames.start, frames.end)
            }
        };
        let at = match &order.at {
            Some(at) => at.frame(&clock)?,
            None => held.frame,
        };
        let job = Order::from_settings(Arc::clone(project), &settings, span, at, path)
            .ok_or("that range holds no frames")?;
        let total = job.total();
        Ok(match order.overwrite {
            true => (job.overwriting(), total),
            false => (job, total),
        })
    }
}

fn exported(summary: &Summary) -> Reply {
    let mut text = format!("Exported to {}", summary.path.display());
    if summary.frames > 1 {
        text.push_str(&format!(
            ": {} frames, {:.2} s{}",
            summary.frames,
            summary.duration.as_secs_f64(),
            match summary.sound {
                true => ", with sound",
                false => ", silent",
            }
        ));
    }
    if summary.offline > 0 {
        text.push_str(&format!(
            "; {} missing media file(s) rendered as gaps",
            words(summary.offline)
        ));
    }
    if summary.undecodable > 0 {
        text.push_str(&format!(
            "; {} sound(s) could not be decoded and are silent",
            summary.undecodable
        ));
    }
    text.push('.');
    Reply::new(text)
}
