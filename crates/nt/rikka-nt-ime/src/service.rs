use std::collections::HashMap;
use std::sync::Arc;

use rikka_nt_com::{
    Class, Guid, HResult, Held, Interface, Made, Outcome, Scratch, hand_out, sibling, status_of,
    this,
};
use rikka_nt_kernel::function_table;
use rikka_nt_kernel::subsystem::{User, Width, call_function, current_thread_id, library_import};
use rikka_nt_shared::Mutex;
use rikka_nt_win32k::{Field, arrived, attend, receive_compositions};

use crate::attribute::{self, ATTRIBUTES};
use crate::edit::{self, Purpose};
use crate::library::{CREATE_CATEGORIES, NAME};
use crate::names::{
    COMPARTMENTS, COMPOSITION_SINK, CONTEXT_IS_EMPTY, EDIT_SINK, KEYBOARD_IS_DISABLED, LAYOUT_SINK,
    SOURCE, THREAD_MANAGER_SINK,
};

const PROCESSOR: Interface = Interface {
    id: Guid::new("6e4e2102-f9cd-433d-b496-303ce03a6507"),
    extends: &[Guid::new("aa80e7f7-2021-11d2-93e0-0060b067b86e")],
    methods: || {
        function_table! {
            Activate => activate,
            Deactivate => deactivate,
            ActivateEx => activate_with,
        }
        .to_vec()
    },
};

const ATTRIBUTE_PROVIDER: Interface = Interface {
    id: Guid::new("fee47777-163c-4769-996a-6e9c50ad8f54"),
    extends: &[],
    methods: || {
        function_table! {
            EnumDisplayAttributeInfo => attributes,
            GetDisplayAttributeInfo => attribute,
        }
        .to_vec()
    },
};

const FOCUS_SINK: Interface = Interface {
    id: THREAD_MANAGER_SINK,
    extends: &[],
    methods: || {
        function_table! {
            OnInitDocumentMgr => ignored,
            OnUninitDocumentMgr => ignored,
            OnSetFocus => focused,
            OnPushContext => context_changed,
            OnPopContext => context_changed,
        }
        .to_vec()
    },
};

const TEXT_SINK: Interface = Interface {
    id: EDIT_SINK,
    extends: &[],
    methods: || function_table! { OnEndEdit => edited, }.to_vec(),
};

const PLACE_SINK: Interface = Interface {
    id: LAYOUT_SINK,
    extends: &[],
    methods: || function_table! { OnLayoutChange => layout_changed, }.to_vec(),
};

const END_SINK: Interface = Interface {
    id: COMPOSITION_SINK,
    extends: &[],
    methods: || function_table! { OnCompositionTerminated => terminated, }.to_vec(),
};

const GET_FOCUS: usize = 7;
const TOP_CONTEXT: usize = 6;
const ADVISE: usize = 3;
const UNADVISE: usize = 4;
const GET_COMPARTMENT: usize = 3;
const COMPARTMENT_VALUE: usize = 4;
const REGISTER_IDENTIFIER: usize = 14;

#[derive(Debug)]
struct Subscription {
    source: Held,
    cookie: u32,
}

impl Subscription {
    fn new(of: &Held, sink: &Guid, sink_at: u64) -> Outcome<Self> {
        let source = of.query(&SOURCE)?;
        let scratch = Scratch::new()?;
        let sink = scratch.put(&sink.0)?;
        let cookie = scratch.slot::<u32>(4);
        source.call(ADVISE, &[sink, sink_at, cookie.address()])?;
        Ok(Self {
            source,
            cookie: cookie.read()?,
        })
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Err(error) = self.source.call(UNADVISE, &[self.cookie.into()]) {
            tracing::debug!(?error, "failed to end subscription");
        }
    }
}

#[derive(Debug, Default)]
struct State {
    context: Option<Arc<Held>>,
    composition: Option<Arc<Held>>,
    field: Option<Field>,
    #[expect(dead_code, reason = "ends with the focus")]
    subscriptions: Vec<Subscription>,
}

#[derive(Debug)]
pub(crate) struct Service {
    manager: Held,
    pub(crate) client: u32,
    pub(crate) attributes: [u32; ATTRIBUTES.len()],
    state: Mutex<State>,
}

#[derive(Debug, Default)]
struct Processor {
    focus: Mutex<Option<Subscription>>,
}

impl Class for Processor {
    const INTERFACES: &'static [&'static Interface] =
        &[&PROCESSOR, &ATTRIBUTE_PROVIDER, &FOCUS_SINK];
}

#[derive(Debug)]
struct Listener(Arc<Service>);

impl Class for Listener {
    const INTERFACES: &'static [&'static Interface] = &[&TEXT_SINK, &PLACE_SINK, &END_SINK];
}

static SERVICES: Mutex<Option<HashMap<u32, Arc<Service>>>> = Mutex::new(None);

fn here() -> Option<Arc<Service>> {
    let services = SERVICES.lock();
    services.as_ref()?.get(&current_thread_id()).cloned()
}

pub(crate) fn make(id: &Guid, to: User<u64>) -> Outcome {
    hand_out(Arc::new(Processor::default()), id, to)
}

fn receive(
    _hook: u64,
    _event: u32,
    _window: u64,
    _object: u32,
    _child: u32,
    _thread: u32,
    _time: u32,
) -> u32 {
    let compositions = arrived();
    let Some(service) = here() else {
        return 0;
    };
    let context = service.state.lock().context.clone();
    let Some(context) = context else {
        return 0;
    };
    if let Err(error) = edit::request(&service, &context, Purpose::Write(compositions)) {
        tracing::debug!(?error, "program takes no text now");
    }
    0
}

fn number_of(id: &Guid) -> Outcome<u32> {
    let create = library_import(NAME, CREATE_CATEGORIES).ok_or(HResult::FAILED)?;
    let scratch = Scratch::new()?;
    let at = scratch.put(&[0; 8])?;
    let result = HResult(call_function(create, &[at])? as u32);
    if result.is_failure() {
        return Err(result);
    }
    let categories = Held::adopt(Width::of_process().read(at)?)?;
    let id = scratch.put(&id.0)?;
    let number = scratch.slot::<u32>(4);
    categories.call(REGISTER_IDENTIFIER, &[id, number.address()])?;
    Ok(number.read()?)
}

impl Service {
    pub(crate) fn composition(&self) -> Option<Arc<Held>> {
        self.state.lock().composition.clone()
    }

    pub(crate) fn set_composition(&self, open: Option<Arc<Held>>) -> Option<Arc<Held>> {
        std::mem::replace(&mut self.state.lock().composition, open)
    }

    pub(crate) fn composition_sink(self: &Arc<Self>) -> Outcome<Held> {
        const PLACE: usize = 2;
        let listener = Made::new(Arc::new(Listener(self.clone())))?;
        Held::new(listener.interface(PLACE))
    }

    fn follow_focus(self: &Arc<Self>, document: Option<u64>) -> Outcome {
        let document = match document {
            Some(document) => Held::new(document),
            None => self.manager.get(GET_FOCUS, &[]),
        };
        let context = document.and_then(|document| document.get(TOP_CONTEXT, &[]));
        tracing::debug!(?context, "focus");
        let field = context.as_ref().ok().and_then(field_of);
        let context = context.ok().filter(|_| field.is_some()).map(Arc::new);
        let subscriptions = context
            .as_ref()
            .map_or_else(Vec::new, |context| self.listen(context));
        let fresh = State {
            context: context.clone(),
            composition: None,
            field,
            subscriptions,
        };
        let before = std::mem::replace(&mut *self.state.lock(), fresh);
        drop(before);
        tracing::debug!(?field, "text has the focus");
        attend(field);
        match context {
            Some(context) => edit::request(self, &context, Purpose::Look),
            None => Ok(HResult::OK),
        }
    }

    pub(crate) fn describe(&self, field: Field) {
        let before = self.state.lock().field.replace(field);
        if before != Some(field) {
            attend(Some(field));
        }
    }

    fn listen(self: &Arc<Self>, context: &Held) -> Vec<Subscription> {
        const SINKS: [Guid; 2] = [EDIT_SINK, LAYOUT_SINK];
        let Ok(listener) = Made::new(Arc::new(Listener(self.clone()))) else {
            return Vec::new();
        };
        let subscribe = |(place, sink): (usize, &Guid)| {
            Subscription::new(context, sink, listener.interface(place))
                .inspect_err(|error| tracing::debug!(?error, "text does not tell of changes"))
                .ok()
        };
        SINKS.iter().enumerate().filter_map(subscribe).collect()
    }

    fn look(self: &Arc<Self>) -> Outcome {
        let context = self.state.lock().context.clone();
        match context {
            Some(context) => edit::request(self, &context, Purpose::Look),
            None => Ok(HResult::OK),
        }
    }
}

pub(crate) fn value_of(object: &Held, method: usize, arguments: &[u64]) -> Outcome<(u16, u64)> {
    const LEN: usize = 24;
    let scratch = Scratch::new()?;
    let at = scratch.put(&[0; LEN])?;
    object.call(method, &[arguments, &[at]].concat())?;
    Ok((User::new(at).read()?, User::new(at + 8).read()?))
}

fn says(context: &Held, what: &Guid) -> bool {
    let said = || {
        let scratch = Scratch::new()?;
        let what = scratch.put(&what.0)?;
        let compartments = context.query(&COMPARTMENTS)?;
        let compartment = compartments.get(GET_COMPARTMENT, &[what])?;
        value_of(&compartment, COMPARTMENT_VALUE, &[])
    };
    said().is_ok_and(|(_, value)| value as u32 != 0)
}

fn field_of(context: &Held) -> Option<Field> {
    let is_closed = says(context, &KEYBOARD_IS_DISABLED) || says(context, &CONTEXT_IS_EMPTY);
    (!is_closed).then(Field::default)
}

fn activate(processor: u64, manager: u64, client: u32) -> u32 {
    activate_with(processor, manager, client, 0)
}

fn activate_with(processor: u64, manager: u64, client: u32, _flags: u32) -> u32 {
    const FOCUS_PLACE: usize = 2;
    let done = || {
        let known = this::<Processor>(processor)?;
        let mut attributes = [0; ATTRIBUTES.len()];
        for (number, attribute) in attributes.iter_mut().zip(&ATTRIBUTES) {
            *number = number_of(&attribute.id)?;
        }
        let manager = Held::new(manager)?;
        let focus_sink = sibling(processor, FOCUS_PLACE);
        let focus = Subscription::new(&manager, &THREAD_MANAGER_SINK, focus_sink)?;
        let service = Arc::new(Service {
            manager,
            client,
            attributes,
            state: Mutex::default(),
        });
        let [receiver] = function_table! { ReceiveCompositions => receive, };
        receive_compositions(*receiver)?;
        SERVICES
            .lock()
            .get_or_insert_default()
            .insert(current_thread_id(), service.clone());
        *known.focus.lock() = Some(focus);
        service.follow_focus(None)?;
        Ok(HResult::OK)
    };
    status_of(done().inspect_err(|error| tracing::error!(?error, "failed to start text service")))
}

fn deactivate(processor: u64) -> u32 {
    let done = || {
        let focus = this::<Processor>(processor)?.focus.lock().take();
        drop(focus);
        let thread = current_thread_id();
        let service = SERVICES
            .lock()
            .as_mut()
            .and_then(|services| services.remove(&thread));
        if let Some(service) = service {
            let state = std::mem::take(&mut *service.state.lock());
            drop(state);
            attend(None);
        }
        Ok(HResult::OK)
    };
    status_of(done())
}

fn attributes(_processor: u64, to: User<u64>) -> u32 {
    status_of(attribute::all(to))
}

fn attribute(_processor: u64, id: User<Guid>, to: User<u64>) -> u32 {
    status_of(attribute::find(id, to))
}

fn ignored(_processor: u64, _document: u64) -> u32 {
    HResult::OK.0
}

fn follow(document: Option<u64>) -> u32 {
    let outcome = here().map_or(Ok(HResult::OK), |service| service.follow_focus(document));
    if let Err(error) = outcome {
        tracing::debug!(?error, "failed to follow focus");
    }
    HResult::OK.0
}

fn focused(_processor: u64, document: u64, _before: u64) -> u32 {
    follow(Some(document))
}

fn context_changed(_processor: u64, _context: u64) -> u32 {
    follow(None)
}

fn look(listener: u64) -> u32 {
    if let Ok(listener) = this::<Listener>(listener)
        && let Err(error) = listener.0.look()
    {
        tracing::debug!(?error, "failed to find caret");
    }
    HResult::OK.0
}

fn edited(listener: u64, _context: u64, _cookie: u32, _record: u64) -> u32 {
    look(listener)
}

fn layout_changed(listener: u64, _context: u64, _kind: u32, _view: u64) -> u32 {
    look(listener)
}

fn terminated(listener: u64, _cookie: u32, _composition: u64) -> u32 {
    if let Ok(listener) = this::<Listener>(listener) {
        let before = listener.0.set_composition(None);
        drop(before);
    }
    HResult::OK.0
}
