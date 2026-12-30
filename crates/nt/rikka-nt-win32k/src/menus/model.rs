use std::collections::HashMap;

use crate::geometry::Rect;
use crate::handles::{HandleKind, Handles};
use crate::heap::Heap;
use crate::layout::{menu as field, menu_item};
use crate::session::DESKTOP_IDENTITY;
use crate::worlds::Worlds;

pub(crate) const TYPE_BAR_BREAK: u32 = 0x0020;
pub(crate) const TYPE_BREAK: u32 = 0x0040;
pub(crate) const TYPE_OWNER_DRAWN: u32 = 0x0100;
pub(crate) const TYPE_RADIO: u32 = 0x0200;
pub(crate) const TYPE_SEPARATOR: u32 = 0x0800;
pub(crate) const TYPE_RIGHT: u32 = 0x4000;
pub(crate) const STATE_GRAYED: u32 = 0x0003;
pub(crate) const STATE_CHECKED: u32 = 0x0008;
pub(crate) const STATE_SELECTED: u32 = 0x0080;
pub(crate) const STATE_DEFAULT: u32 = 0x1000;
const IS_POPUP: u32 = 1;

#[derive(Clone, Debug, Default)]
pub(crate) struct Item {
    pub(crate) kind: u32,
    pub(crate) state: u32,
    pub(crate) identifier: u32,
    pub(crate) submenu: u32,
    pub(crate) checked: u64,
    pub(crate) unchecked: u64,
    pub(crate) text: Option<String>,
    text_at: Option<usize>,
    pub(crate) data: u64,
    pub(crate) bitmap: u64,
    pub(crate) rect: Rect,
}

impl Item {
    pub(crate) fn is_separator(&self) -> bool {
        self.kind & TYPE_SEPARATOR != 0
    }

    pub(crate) fn separate_if_empty(&mut self) {
        let is_empty = self.text.as_ref().is_none_or(|text| text.is_empty())
            && self.bitmap == 0
            && self.submenu == 0
            && self.identifier == 0
            && self.kind & TYPE_OWNER_DRAWN == 0;
        if is_empty {
            self.kind |= TYPE_SEPARATOR;
        }
    }

    pub(crate) fn is_enabled(&self) -> bool {
        self.state & STATE_GRAYED == 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Position {
    Index(u32),
    Identifier(u32),
}

impl Position {
    pub(crate) fn new(value: u32, is_index: bool) -> Self {
        if is_index {
            Self::Index(value)
        } else {
            Self::Identifier(value)
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Menu {
    pub(crate) items: Vec<Item>,
    pub(crate) is_popup: bool,
    pub(crate) style: u32,
    pub(crate) background: u64,
    pub(crate) data: u64,
    pub(crate) help: u32,
    pub(crate) highest: u32,
    pub(crate) width: i32,
    pub(crate) height: i32,
    pub(crate) at: usize,
    items_at: Option<usize>,
}

#[derive(Debug, Default)]
pub(crate) struct Menus {
    all: HashMap<u32, Menu>,
}

impl Menus {
    pub(crate) fn create(
        &mut self,
        (shared, desktop): (&Worlds, &Worlds),
        handles: &mut Handles,
        heap: &mut Heap,
        is_popup: bool,
    ) -> Option<u32> {
        let at = heap.allocate(field::LEN)?;
        desktop.clear(at, field::LEN);
        let handle = handles.insert(shared, HandleKind::Menu, at as u64, 0, DESKTOP_IDENTITY)?;
        let menu = Menu {
            items: Vec::new(),
            is_popup,
            style: 0,
            background: 0,
            data: 0,
            help: 0,
            highest: 0,
            width: 0,
            height: 0,
            at,
            items_at: None,
        };
        self.all.insert(handle, menu);
        self.publish(desktop, heap, handle);
        Some(handle)
    }

    pub(crate) fn get(&self, handle: u32) -> Option<&Menu> {
        self.all.get(&handle)
    }

    pub(crate) fn get_mut(&mut self, handle: u32) -> Option<&mut Menu> {
        self.all.get_mut(&handle)
    }

    pub(crate) fn find(&self, handle: u32, position: Position) -> Option<(u32, usize)> {
        let menu = self.all.get(&handle)?;
        let identifier = match position {
            Position::Index(index) => {
                let index = index as usize;
                return (index < menu.items.len()).then_some((handle, index));
            }
            Position::Identifier(identifier) => identifier,
        };
        let own = menu
            .items
            .iter()
            .position(|item| item.identifier == identifier && item.submenu == 0);
        own.map(|index| (handle, index))
            .or_else(|| {
                menu.items
                    .iter()
                    .filter(|item| item.submenu != 0)
                    .find_map(|item| self.find(item.submenu, position))
            })
            .or_else(|| {
                let index = menu
                    .items
                    .iter()
                    .position(|item| item.identifier == identifier)?;
                Some((handle, index))
            })
    }

    pub(crate) fn destroy(
        &mut self,
        shared: &Worlds,
        handles: &mut Handles,
        heap: &mut Heap,
        handle: u32,
    ) -> bool {
        let Some(menu) = self.all.remove(&handle) else {
            return false;
        };
        for item in &menu.items {
            if let Some(text) = item.text_at {
                heap.free(text);
            }
            if item.submenu != 0 {
                self.destroy(shared, handles, heap, item.submenu);
            }
        }
        if let Some(items) = menu.items_at {
            heap.free(items);
        }
        handles.remove(shared, handle);
        heap.free(menu.at);
        true
    }

    pub(crate) fn publish(&mut self, desktop: &Worlds, heap: &mut Heap, handle: u32) {
        let offsets: HashMap<u32, u64> = match self.all.get(&handle) {
            Some(menu) => menu
                .items
                .iter()
                .filter_map(|item| Some((item.submenu, self.all.get(&item.submenu)?.at as u64)))
                .collect(),
            None => return,
        };
        let Some(menu) = self.all.get_mut(&handle) else {
            return;
        };
        if let Some(old) = menu.items_at.take() {
            heap.free(old);
        }
        let items_at = if menu.items.is_empty() {
            None
        } else {
            heap.allocate(menu.items.len() * menu_item::LEN)
        };
        menu.items_at = items_at;
        let at = menu.at;
        desktop.put(at + field::HANDLE, u64::from(handle));
        desktop.put(at + field::SELF, at as u64);
        desktop.put(at + field::DATA, menu.data);
        desktop.put(at + field::BACKGROUND, menu.background);
        desktop.put(at + field::ITEMS, items_at.unwrap_or_default() as u64);
        let popup = if menu.is_popup { IS_POPUP } else { 0 };
        desktop.put(at + field::STYLE, menu.style | popup);
        let count = items_at.map_or(0, |_| menu.items.len() as u32);
        desktop.put(at + field::ITEM_COUNT, count);
        desktop.put(at + field::HELP, menu.help);
        desktop.put(at + field::HIGHEST, menu.highest);
        let Some(items_at) = items_at else {
            return;
        };
        for (index, item) in menu.items.iter_mut().enumerate() {
            let at = items_at + index * menu_item::LEN;
            desktop.clear(at, menu_item::LEN);
            if let Some(old) = item.text_at.take() {
                heap.free(old);
            }
            if let Some(text) = &item.text {
                let units: Vec<u16> = text.encode_utf16().chain([0]).collect();
                item.text_at = heap.allocate(units.len() * 2);
                if let Some(text_at) = item.text_at {
                    for (index, unit) in units.iter().enumerate() {
                        desktop.put(text_at + index * 2, *unit);
                    }
                    desktop.put(at + menu_item::TEXT, text_at as u64);
                    desktop.put(at + menu_item::TEXT_LEN, units.len() as u32 - 1);
                }
            }
            desktop.put(at + menu_item::KIND, item.kind);
            desktop.put(at + menu_item::STATE, item.state);
            desktop.put(at + menu_item::IDENTIFIER, item.identifier);
            let submenu = offsets.get(&item.submenu).copied().unwrap_or_default();
            desktop.put(at + menu_item::SUBMENU, submenu);
            desktop.put(at + menu_item::CHECKED, item.checked);
            desktop.put(at + menu_item::UNCHECKED, item.unchecked);
            desktop.put(at + menu_item::DATA, item.data);
            let size = [
                item.rect.left,
                item.rect.top,
                item.rect.width(),
                item.rect.height(),
            ];
            desktop.put(at + menu_item::PLACE, size);
            desktop.put(at + menu_item::BITMAP, item.bitmap);
        }
    }
}
