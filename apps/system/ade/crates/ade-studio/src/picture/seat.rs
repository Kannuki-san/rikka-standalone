use std::sync::Arc;

use ade_picture_tools::{KIT, Order, ToolHost, ToolResponse, functions};
use ade_picture_workshop::Workshop;
use rikka_app::Sender;
use rikka_app::prelude::*;
use rikka_assist::ToolRegistration;

use crate::ground::ask;
use crate::picture::watching::Watching;

struct WorkshopHost {
    workshop: Workshop,
}

impl ToolHost for WorkshopHost {
    fn handle(&self, order: Order) -> ToolResponse {
        Box::pin(ask(|answer| self.workshop.order(order, answer)))
    }
}

pub(crate) fn seat(sender: Sender<Watching>, workshop: Workshop) -> Option<ToolRegistration> {
    let host: Arc<dyn ToolHost> = Arc::new(WorkshopHost { workshop });
    let title = tr!("picture.title");
    let seat = KIT.seat(title.as_str(), title.as_str(), functions(&host))?;
    Some(seat.with_documents(move |answer| {
        sender.send(move |watching: &mut Watching| {
            let _ = answer.send(watching.documents());
            skip_view();
        })
    }))
}
