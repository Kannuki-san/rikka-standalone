use std::sync::Arc;

use ade_video_tools::{KIT, Order, ToolHost, ToolResponse, functions};
use ade_video_workshop::Workshop;
use rikka_app::Sender;
use rikka_app::prelude::*;
use rikka_assist::ToolRegistration;
use rikka_tool::Progress;

use crate::ground::ask;
use crate::video::watching::Watching;

struct WorkshopHost {
    workshop: Workshop,
}

impl ToolHost for WorkshopHost {
    fn handle(&self, order: Order, progress: Progress) -> ToolResponse {
        Box::pin(ask(|answer| self.workshop.order(order, progress, answer)))
    }
}

pub(crate) fn seat(sender: Sender<Watching>, workshop: Workshop) -> Option<ToolRegistration> {
    let host: Arc<dyn ToolHost> = Arc::new(WorkshopHost { workshop });
    let title = tr!("video.title");
    let seat = KIT.seat(title.as_str(), title.as_str(), functions(&host))?;
    Some(seat.with_documents(move |answer| {
        sender.send(move |watching: &mut Watching| {
            let _ = answer.send(watching.documents());
            skip_view();
        })
    }))
}
