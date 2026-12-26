use rikka_nt_shared::Private;
use tracing::span::{Attributes, Id, Record};
use tracing::subscriber::{Interest, set_global_default};
use tracing::{Event, Metadata, Subscriber};

struct Detached<S>(S);

impl<S: Subscriber> Subscriber for Detached<S> {
    fn register_callsite(&self, metadata: &'static Metadata<'static>) -> Interest {
        let _private = Private::enter();
        self.0.register_callsite(metadata)
    }

    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        let _private = Private::enter();
        self.0.enabled(metadata)
    }

    fn max_level_hint(&self) -> Option<tracing::level_filters::LevelFilter> {
        self.0.max_level_hint()
    }

    fn new_span(&self, span: &Attributes<'_>) -> Id {
        let _private = Private::enter();
        self.0.new_span(span)
    }

    fn record(&self, span: &Id, values: &Record<'_>) {
        let _private = Private::enter();
        self.0.record(span, values);
    }

    fn record_follows_from(&self, span: &Id, follows: &Id) {
        let _private = Private::enter();
        self.0.record_follows_from(span, follows);
    }

    fn event_enabled(&self, event: &Event<'_>) -> bool {
        let _private = Private::enter();
        self.0.event_enabled(event)
    }

    fn event(&self, event: &Event<'_>) {
        let _private = Private::enter();
        self.0.event(event);
    }

    fn enter(&self, span: &Id) {
        let _private = Private::enter();
        self.0.enter(span);
    }

    fn exit(&self, span: &Id) {
        let _private = Private::enter();
        self.0.exit(span);
    }

    fn clone_span(&self, span: &Id) -> Id {
        let _private = Private::enter();
        self.0.clone_span(span)
    }

    fn try_close(&self, span: Id) -> bool {
        let _private = Private::enter();
        self.0.try_close(span)
    }
}

pub(crate) fn install(default_filter: &str) {
    let detached = Detached(rikka_log::to_stderr(default_filter));
    if let Err(error) = set_global_default(detached) {
        eprintln!("failed to install logging: {error}");
    }
}
