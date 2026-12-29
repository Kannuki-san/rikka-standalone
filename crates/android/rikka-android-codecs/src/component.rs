use std::sync::Arc;
use std::time::Duration;

use rikka_android_binder::{Binder, Caller, Error, Result};
use rikka_android_interfaces::android::hardware::media::c2::i_component::{
    BlockPool, BlockPoolAllocator,
};
use rikka_android_interfaces::android::hardware::media::c2::i_component_listener::InputBuffer;
use rikka_android_interfaces::android::hardware::media::c2::{
    IComponent, IComponentInterfaceServer, IComponentListenerProxy, IConfigurableServer, WorkBundle,
};
use rikka_sync::Mutex;
use rikka_worker::{CommandSender, Worker, command_channel};

use crate::failure::{not_ready, wrong_state};
use crate::graphics::{Images, Machine};
use crate::inputs::taken;
use crate::interface::{Interface, NothingToSet, Settings};
use crate::kinds::Kind;
use crate::outputs::Outlets;
use crate::pool::Pools;
use crate::store::VERSION;
use crate::work::Task;
use crate::worker::{Decoding, Order, Told};

const PATIENCE: Duration = Duration::from_secs(10);

pub(crate) struct Component {
    kind: &'static Kind,
    settings: Settings,
    listener: IComponentListenerProxy,
    machine: Arc<Machine>,
    pools: Arc<Pools>,
    outlets: Arc<Outlets>,
    worker: Mutex<Option<Worker<CommandSender<Order>>>>,
}

impl Component {
    pub(crate) fn new(
        kind: &'static Kind,
        settings: Settings,
        listener: Binder,
        machine: Arc<Machine>,
        images: Arc<dyn Images>,
        pools: Arc<Pools>,
    ) -> Result<Arc<Self>> {
        let component = Arc::new(Self {
            kind,
            settings,
            listener: IComponentListenerProxy(listener.clone()),
            machine,
            pools,
            outlets: Arc::new(Outlets::new(images)),
            worker: Mutex::default(),
        });
        if let Binder::Remote(listener) = listener {
            let of_dead = Arc::downgrade(&component);
            listener.when_dead(move || {
                if let Some(component) = of_dead.upgrade() {
                    component.release();
                }
            })?;
        }
        Ok(component)
    }

    fn start(&self) -> Result<()> {
        let mut worker = self.worker.lock();
        if worker.is_some() {
            return Err(wrong_state());
        }
        let (sender, orders) = command_channel(|| Order::Wake)?;
        let told = Told {
            kind: self.kind,
            settings: self.settings.clone(),
            listener: self.listener.clone(),
            outlets: Arc::clone(&self.outlets),
        };
        let machine = Arc::clone(&self.machine);
        let begun = Worker::spawn("android-video", sender, move || {
            let decoding = Decoding::new(told, &machine)?;
            Ok::<_, Error>(move || decoding.run(&orders))
        });
        *worker = Some(begun.map_err(|error| {
            tracing::warn!(%error, component = self.kind.name, "failed to start");
            not_ready(error)
        })?);
        Ok(())
    }

    fn stop(&self) {
        drop(self.worker.lock().take());
    }

    fn release(&self) {
        self.stop();
        self.outlets.clear();
    }

    fn order(&self, order: Order) -> Result<()> {
        let worker = self.worker.lock();
        let worker = worker.as_ref().ok_or_else(wrong_state)?;
        worker.handle().send(order).map_err(not_ready)
    }
}

pub(crate) struct Served(pub(crate) Arc<Component>);

impl IComponent for Served {
    const INTERFACE_VERSION: i32 = VERSION;

    fn create_block_pool(
        &self,
        _: Caller,
        allocator: Option<BlockPoolAllocator>,
    ) -> Result<Option<BlockPool>> {
        let allocator = allocator.and_then(|allocator| allocator.gb_allocator);
        let id = self.0.outlets.add(allocator)? as i64;
        Ok(Some(BlockPool {
            block_pool_id: id,
            configurable: Some(Binder::new(IConfigurableServer(NothingToSet(id)))),
        }))
    }

    fn destroy_block_pool(&self, _: Caller, id: i64) -> Result<()> {
        self.0.outlets.remove(id as u64);
        Ok(())
    }

    fn get_interface(&self, _: Caller) -> Result<Option<Binder>> {
        let interface = IComponentInterfaceServer(Interface(self.0.settings.clone()));
        Ok(Some(Binder::new(interface)))
    }

    fn queue(&self, _: Caller, bundle: Option<WorkBundle>) -> Result<()> {
        let bundle = bundle.ok_or(Error::Parcel)?;
        let data = taken(&self.0.pools, &bundle)?;
        let works = bundle.works.into_iter().zip(data);
        let tasks: Vec<_> = works
            .map(|(work, data)| Task::new(work.input, data))
            .collect();
        let released = tasks.iter().filter(|task| !task.data.is_empty());
        let released: Vec<_> = released
            .map(|task| InputBuffer {
                frame_index: task.number(),
                array_index: 0,
            })
            .collect();
        self.0.order(Order::Decode(tasks))?;
        if !released.is_empty() {
            self.0.listener.on_input_buffers_released(&released)?;
        }
        Ok(())
    }

    fn drain(&self, _: Caller, _: bool) -> Result<()> {
        self.0.order(Order::Drain)
    }

    fn flush(&self, _: Caller) -> Result<Option<WorkBundle>> {
        let worker = self.0.worker.lock();
        let worker = worker.as_ref().ok_or_else(wrong_state)?;
        let tasks = worker.handle().request(Order::Flush, PATIENCE);
        let tasks: Vec<Task> = tasks.map_err(not_ready)?;
        Ok(Some(WorkBundle {
            works: tasks.iter().map(Task::untouched).collect(),
            base_blocks: Vec::new(),
        }))
    }

    fn start(&self, _: Caller) -> Result<()> {
        self.0.start()
    }

    fn stop(&self, _: Caller) -> Result<()> {
        self.0.stop();
        Ok(())
    }

    fn reset(&self, _: Caller) -> Result<()> {
        self.0.stop();
        Ok(())
    }

    fn release(&self, _: Caller) -> Result<()> {
        self.0.release();
        Ok(())
    }
}
