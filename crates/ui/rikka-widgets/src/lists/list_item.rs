use std::hash::Hash;
use std::ops::Range;
use std::rc::Rc;
use std::time::Instant;

use rikka_symbols::MaterialSymbol;
use rikka_text::IconSpec;
use rikka_types::{Color, Key, Point, PointerButton, Rect};
use rikka_ui::text::{Label, TextRun};
use rikka_ui::{
    Action, Behavior, Element, Event, EventCtx, Handler, IconSource, IntoHandler, Layout, Length,
    PaintCtx, Styled, TextSpan, Tooltip, View, Widget, font, hash_of, motion,
};

use crate::control::ControlSize;
use crate::controls::checkbox::CheckState;
use crate::controls::mark::MarkMotion;
use crate::controls::{choice, spinner};
use crate::fade_in::fade_in;
use crate::lists::disclosure::paint_twistie;
use crate::navigation::context_area::context_area;
use crate::navigation::menu::MenuItem;
use crate::rows::{self, draw_cell};
use crate::swap::Swap;

const TWO_LINE: f32 = 1.5;
const HEADER_HEIGHT: f32 = 0.85;
const HEADER_FONT: f32 = 0.85;
const SECONDARY_FONT: f32 = 0.86;
const CHEVRON_GAP: f32 = 2.0;
const CHEVRON_TARGET: f32 = 4.0;
const ACTION_TARGET: f32 = 4.0;
const CHECK_TARGET: f32 = 5.0;
const TAG_GAP: f32 = 0.5;
const UNREAD_DOT: f32 = 0.45;

const ACTION: &str = "action";
const ACTION_LAYER: &str = "action.layer";
const ACTION_INK: &str = "action.ink";
const LEADING: &str = "leading";
const CHECK: &str = "check";
const CHECK_GUTTER: &str = "check.gutter";
const FOUND: &str = "found";

#[derive(Clone, Debug, PartialEq)]
struct Tag {
    tag_label: Label,
    color: Color,
}

#[derive(Clone, PartialEq)]
struct RowAction {
    symbol: MaterialSymbol,
    tooltip: Tooltip,
    press: Action,
}

#[must_use]
#[derive(Clone)]
pub struct ListItem {
    label: Label,
    found: Rc<[Range<usize>]>,
    secondary: Option<Label>,
    secondary_found: Rc<[Range<usize>]>,
    trailing: Option<Label>,
    tags: Vec<Tag>,
    action: Option<RowAction>,
    action_always_shown: bool,
    check: Option<CheckState>,
    icon: Option<IconSource>,
    busy: bool,
    unread: bool,
    tint: Option<Color>,
    ink: Option<Color>,
    depth: usize,
    expanded: Option<bool>,
    enabled: bool,
    header: bool,
    key: Option<u64>,
    on_check: Action<(bool,)>,
    on_expand: Action,
    menu: Option<Rc<dyn Fn() -> Vec<MenuItem>>>,
}

pub fn list_item(label: impl Into<Label>) -> ListItem {
    ListItem {
        label: label.into(),
        found: Rc::default(),
        secondary: None,
        secondary_found: Rc::default(),
        trailing: None,
        tags: Vec::new(),
        action: None,
        action_always_shown: false,
        check: None,
        icon: None,
        busy: false,
        unread: false,
        tint: None,
        ink: None,
        depth: 0,
        expanded: None,
        enabled: true,
        header: false,
        key: None,
        on_check: Action::default(),
        on_expand: Action::default(),
        menu: None,
    }
}

pub fn list_header(label: impl Into<Label>) -> ListItem {
    ListItem {
        header: true,
        ..list_item(label)
    }
}

impl ListItem {
    pub fn secondary(mut self, secondary: impl Into<Label>) -> Self {
        self.secondary = Some(secondary.into());
        self
    }

    /// Marks these byte ranges of the label as what a search found.
    pub fn found(mut self, ranges: impl Into<Rc<[Range<usize>]>>) -> Self {
        self.found = ranges.into();
        self
    }

    /// Marks these byte ranges of the secondary line as what a search found.
    pub fn secondary_found(mut self, ranges: impl Into<Rc<[Range<usize>]>>) -> Self {
        self.secondary_found = ranges.into();
        self
    }

    pub fn trailing(mut self, trailing: impl Into<Label>) -> Self {
        self.trailing = Some(trailing.into());
        self
    }

    pub fn tag(mut self, tag_label: impl Into<Label>, color: Color) -> Self {
        self.tags.push(Tag {
            tag_label: tag_label.into(),
            color,
        });
        self
    }

    pub fn check(mut self, state: impl Into<CheckState>) -> Self {
        self.check = Some(state.into());
        self
    }

    pub fn icon(mut self, icon: impl Into<IconSource>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }

    pub fn unread(mut self, unread: bool) -> Self {
        self.unread = unread;
        self
    }

    pub fn tint(mut self, color: Color) -> Self {
        self.tint = Some(color);
        self
    }

    pub fn color(mut self, color: Color) -> Self {
        self.ink = Some(color);
        self
    }

    pub fn depth(mut self, depth: usize) -> Self {
        self.depth = depth;
        self
    }

    pub fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = Some(expanded);
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn keyed(mut self, key: impl Hash) -> Self {
        self.key = Some(hash_of(key));
        self
    }

    pub fn on_check<Marker>(mut self, on_check: impl IntoHandler<(bool,), (), Marker>) -> Self {
        self.on_check = Action::new(on_check);
        self
    }

    pub fn on_expand<Marker>(mut self, on_expand: impl IntoHandler<(), (), Marker>) -> Self {
        self.on_expand = Action::new(on_expand);
        self
    }

    pub fn on_action<Marker>(
        mut self,
        symbol: MaterialSymbol,
        tooltip: impl Into<Tooltip>,
        on_action: impl IntoHandler<(), (), Marker>,
    ) -> Self {
        self.action = Some(RowAction {
            symbol,
            tooltip: tooltip.into(),
            press: Action::new(on_action),
        });
        self
    }

    pub fn action_always_shown(mut self) -> Self {
        self.action_always_shown = true;
        self
    }

    pub fn menu(mut self, items: impl Fn() -> Vec<MenuItem> + 'static) -> Self {
        self.menu = Some(Rc::new(items));
        self
    }

    pub(crate) fn name(&self) -> u64 {
        match self.key {
            Some(key) => key,
            None => hash_of((&self.label, &self.secondary, self.depth)),
        }
    }

    pub(crate) fn commanded(&self, key: Key) -> Option<Handler> {
        match key {
            Key::ArrowLeft | Key::ArrowRight => {
                let open = key == Key::ArrowRight;
                let toggle = self.on_expand.handler()?;
                (self.expanded == Some(!open)).then(|| toggle.clone())
            }
            Key::Space if self.check.is_some() && self.enabled => {
                let checked = self.check.unwrap_or_default().toggled();
                let check = self.on_check.handler()?.clone();
                Some(check.map(move |()| (checked,)))
            }
            _ => None,
        }
    }
    pub(crate) fn selectable(&self) -> bool {
        !self.header && self.enabled
    }

    pub(crate) fn is_header(&self) -> bool {
        self.header
    }

    fn leads(&self) -> bool {
        self.icon.is_some() || self.busy || self.unread
    }

    fn looks_like(&self, other: &ListItem) -> bool {
        self.label == other.label
            && self.found == other.found
            && self.secondary == other.secondary
            && self.secondary_found == other.secondary_found
            && self.trailing == other.trailing
            && self.tags == other.tags
            && self.action == other.action
            && self.action_always_shown == other.action_always_shown
            && self.check == other.check
            && self.icon == other.icon
            && self.busy == other.busy
            && self.unread == other.unread
            && self.tint == other.tint
            && self.ink == other.ink
            && self.depth == other.depth
            && self.expanded == other.expanded
            && self.enabled == other.enabled
            && self.header == other.header
            && self.key == other.key
            && self.on_check == other.on_check
            && self.on_expand == other.on_expand
    }
}

impl std::fmt::Debug for ListItem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ListItem")
            .field("label", &self.label)
            .field("depth", &self.depth)
            .field("header", &self.header)
            .finish_non_exhaustive()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Metrics {
    pub(crate) size: ControlSize,
    pub(crate) uniform: Option<f32>,
    two_line: bool,
    checks: bool,
    chevrons: bool,
}

impl Metrics {
    pub(crate) fn measure(items: &[ListItem], size: ControlSize) -> Self {
        let mut metrics = Self {
            size,
            ..Self::default()
        };
        for item in items {
            metrics.two_line |= item.secondary.is_some();
            metrics.chevrons |= item.expanded.is_some();
            metrics.checks |= item.check.is_some();
        }
        metrics
    }

    pub(crate) fn row_height(&self) -> f32 {
        self.uniform
            .unwrap_or_else(|| self.size.height() * if self.two_line { TWO_LINE } else { 1.0 })
    }

    pub(crate) fn header_height(&self) -> f32 {
        self.size.height() * HEADER_HEIGHT
    }

    fn height(&self, item: &ListItem) -> f32 {
        match item.header {
            true => self.header_height(),
            false => self.row_height(),
        }
    }

    fn indent(&self) -> f32 {
        self.size.icon_size()
    }

    fn check_x(&self, row: Rect) -> f32 {
        row.x() + choice::ROW_PADDING
    }

    fn check_gutter(&self) -> f32 {
        match self.checks {
            true => self.size.indicator() + self.size.gap(),
            false => 0.0,
        }
    }

    fn chevron_x(&self, row: Rect, item: &ListItem) -> f32 {
        self.check_x(row) + self.check_gutter() + item.depth as f32 * self.indent()
    }

    fn icon_x(&self, row: Rect, item: &ListItem) -> f32 {
        let gutter = match self.chevrons {
            true => self.size.icon_size() + CHEVRON_GAP,
            false => 0.0,
        };
        self.chevron_x(row, item) + gutter
    }

    fn content_x(&self, row: Rect, item: &ListItem) -> f32 {
        let gutter = match item.leads() {
            true => self.size.icon_size() + self.size.gap(),
            false => 0.0,
        };
        self.icon_x(row, item) + gutter
    }

    fn glyph_rect(&self, x: f32, row: Rect) -> Rect {
        rows::glyph_rect(x, row.center().y, self.size.icon_size())
    }

    fn check_box(&self, row: Rect) -> Rect {
        let side = self.size.indicator();
        Rect::new(self.check_x(row), row.center().y - side / 2.0, side, side)
    }

    fn check_rect(&self, row: Rect, item: &ListItem) -> Option<Rect> {
        item.check?;
        item.on_check
            .handler()
            .map(|_| self.check_box(row).inflate(CHECK_TARGET))
    }

    fn chevron_rect(&self, row: Rect, item: &ListItem) -> Option<Rect> {
        item.expanded?;
        let size = self.size.icon_size();
        let x = self.chevron_x(row, item);
        Some(Rect::new(x, row.center().y - size / 2.0, size, size).inflate(CHEVRON_TARGET))
    }

    fn action_glyph_rect(&self, row: Rect) -> Rect {
        let size = self.size.icon_size();
        rows::glyph_rect(row.max_x() - self.size.gap() - size, row.center().y, size)
    }

    fn action_rect(&self, row: Rect, item: &ListItem) -> Option<Rect> {
        item.action
            .as_ref()
            .map(|_| self.action_glyph_rect(row).inflate(ACTION_TARGET))
    }
}

pub(crate) struct Row {
    item: ListItem,
    metrics: Metrics,
    selected: bool,
}

pub(crate) fn row(mut item: ListItem, metrics: Metrics, selected: bool) -> Element {
    let name = item.name();
    let menu = item.menu.take();
    let row = Element::new(Row {
        item,
        metrics,
        selected,
    });
    match menu {
        Some(items) => context_area(row, move || items())
            .fill_width()
            .build()
            .keyed(name),
        None => row.keyed(name),
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Leading {
    Busy,
    Unread,
    Icon(IconSource),
}

#[derive(Debug, Default)]
pub(crate) struct RowState {
    hovered: bool,
    hot_action: bool,
    held_action: bool,
    spun: Option<Instant>,
    check: Option<CheckState>,
    mark: MarkMotion,
    leading: Swap<Leading>,
}

impl Row {
    fn shows_action(&self, state: &RowState) -> bool {
        self.item.action_always_shown || state.hovered || self.selected
    }

    fn is_on_action(&self, row: Rect, point: Point) -> bool {
        self.metrics
            .action_rect(row, &self.item)
            .is_some_and(|target| target.contains(point))
    }

    fn paint_action(
        &self,
        state: &RowState,
        ctx: &mut PaintCtx<'_>,
        row: Rect,
    ) -> Option<(Rect, f32)> {
        let glyph = self.item.action.as_ref()?.symbol;
        let target = self.metrics.action_rect(row, &self.item)?;
        let shows = self.shows_action(state);
        let shown = ctx.presence(ACTION, shows, motion::HOVER, motion::HOVER);
        let (layer, color) = {
            let theme = ctx.theme();
            let palette = theme.palette();
            let color = match state.hot_action {
                true => palette.text,
                false => palette.text_muted,
            };
            let layer = match (state.hot_action, state.held_action) {
                (true, true) => Some(theme.press_layer()),
                (true, false) => Some(theme.hover_layer()),
                (false, _) => None,
            };
            (layer, color)
        };
        let layer = fade_in(ctx, ACTION_LAYER, layer, motion::HOVER);
        let color = ctx.animate_curve(ACTION_INK, color, motion::COLOR);
        if shown <= 0.0 {
            return None;
        }
        ctx.with_opacity(shown, |ctx| {
            if let Some(layer) = layer {
                ctx.draw_circle(target.center(), target.width(), layer);
            }
            ctx.draw_icon(
                self.metrics.action_glyph_rect(row),
                IconSpec::new(glyph.codepoint(), self.metrics.size.icon_size()),
                color,
            );
        });
        Some((target, shown))
    }

    fn paint_check(&self, state: &mut RowState, ctx: &mut PaintCtx<'_>, row: Rect) {
        if self.item.check.is_some() {
            state.check = self.item.check;
        }
        let shown = ctx.presence(
            CHECK,
            self.item.check.is_some(),
            motion::POP,
            motion::POP_OUT,
        );
        let RowState { check, mark, .. } = state;
        let Some(check) = check.filter(|_| shown > 0.0) else {
            return;
        };
        let box_rect = self.metrics.check_box(row);
        ctx.popped(shown, box_rect.center(), |ctx| {
            mark.paint(ctx, check, box_rect, self.item.enabled);
        });
    }

    fn beside_check(&self, ctx: &mut PaintCtx<'_>, row: Rect) -> Rect {
        let gutter = self.metrics.check_gutter();
        let shift = ctx.animate_curve(CHECK_GUTTER, gutter, motion::MORPH) - gutter;
        Rect::new(row.x() + shift, row.y(), row.width() - shift, row.height())
    }

    fn marks(&self, ctx: &mut PaintCtx<'_>) -> [Vec<TextSpan>; 2] {
        let found = [&self.item.found, &self.item.secondary_found];
        if found.iter().all(|ranges| ranges.is_empty()) {
            return [Vec::new(), Vec::new()];
        }
        let theme = ctx.theme();
        let ink = match self.selected {
            true => theme.palette().on_selection,
            false => theme.palette().accent,
        };
        let ink = theme.dim(ink, !self.item.enabled);
        let ink = ctx.animate_curve(FOUND, ink, motion::COLOR);
        found.map(|ranges| {
            ranges
                .iter()
                .map(|range| TextSpan::new(range.clone()).weight(font::BOLD).color(ink))
                .collect()
        })
    }

    fn paint_leading(
        &self,
        state: &mut RowState,
        ctx: &mut PaintCtx<'_>,
        row: Rect,
        meta_color: Color,
    ) {
        let leading = match (self.item.busy, self.item.unread, &self.item.icon) {
            (true, _, _) => Leading::Busy,
            (false, true, _) => Leading::Unread,
            (false, false, Some(icon)) => Leading::Icon(icon.clone()),
            (false, false, None) => {
                state.leading.forget();
                return;
            }
        };
        let (accent, dimmed) = {
            let theme = ctx.theme();
            let dim = |color| theme.dim(color, !self.item.enabled);
            (
                dim(self.item.tint.unwrap_or(theme.palette().accent)),
                self.item.tint.map(dim),
            )
        };
        let track = meta_color.scale_alpha(spinner::TRACK_ALPHA);
        let tint = dimmed.unwrap_or(meta_color);
        let icon_size = self.metrics.size.icon_size();
        let rect = self
            .metrics
            .glyph_rect(self.metrics.icon_x(row, &self.item), row);
        let RowState {
            leading: swap,
            spun,
            ..
        } = state;
        for (shown_leading, shown) in swap.advance(ctx, LEADING, &leading) {
            ctx.popped(shown, rect.center(), |ctx| match shown_leading {
                Leading::Busy => spinner::spun(ctx, spun, rect, accent, track),
                Leading::Unread => ctx.draw_circle(rect.center(), icon_size * UNREAD_DOT, accent),
                Leading::Icon(icon) => ctx.draw_icon_source(rect, icon, icon_size, tint),
            });
        }
    }

    fn paint_ends(&self, ctx: &mut PaintCtx<'_>, row: Rect, x: f32, meta_color: Color) -> f32 {
        let inset = self.metrics.size.gap();
        let size = self.metrics.size.font_size(ctx.theme()) * SECONDARY_FONT;
        let mut edge = row.max_x();
        for (at, tag) in self.item.tags.iter().rev().enumerate() {
            let gap = match at {
                0 => inset,
                _ => inset * TAG_GAP,
            };
            let run = TextRun::new(tag.tag_label.clone(), size).medium().no_wrap();
            let color = ctx.theme().dim(tag.color, !self.item.enabled);
            let room = Rect::new(x, row.y(), (edge - gap - x).max(0.0), row.height());
            match rows::draw_tag(ctx, room, run, color) {
                Some(start) => edge = start,
                None => break,
            }
        }

        let before = Rect::new(row.x(), row.y(), (edge - row.x()).max(0.0), row.height());
        let width = (before.max_x() - inset - x).max(0.0);
        match &self.item.trailing {
            Some(trailing) => {
                let run = TextRun::new(trailing.clone(), size).no_wrap();
                rows::draw_trailing(ctx, before, inset, width, run, meta_color)
            }
            None => width,
        }
    }

    fn paint_header(&self, state: &RowState, ctx: &mut PaintCtx<'_>, row: Rect) {
        let palette = ctx.theme().palette();
        let inset = self.metrics.size.gap();
        let font_size = self.metrics.size.font_size(ctx.theme());
        let run = TextRun::new(self.item.label.clone(), font_size * HEADER_FONT)
            .medium()
            .no_wrap();
        let (edge, top) = match self.metrics.action_rect(row, &self.item) {
            Some(target) => (target.x(), row.center().y - run.line_height / 2.0),
            None => (row.max_x() - inset, row.max_y() - run.line_height),
        };
        self.paint_action(state, ctx, row);
        let x = row.x() + inset;
        let rect = Rect::new(x, top, (edge - x).max(0.0), run.line_height);
        draw_cell(ctx, rect, rect.x(), rect.width(), run, palette.text_muted);
    }
}

impl Widget for Row {
    type State = RowState;

    fn layout(&self) -> Layout {
        Layout::row()
            .size(Length::FILL, Length::px(self.metrics.height(&self.item)))
            .fixed()
    }

    fn behavior(&self, _state: &Self::State) -> Behavior {
        Behavior::TRACKS_HOVER
    }

    fn paint(&self, state: &mut RowState, ctx: &mut PaintCtx<'_>) {
        let row = ctx.bounds();
        if self.item.header {
            self.paint_header(state, ctx, row);
            return;
        }

        let palette = ctx.theme().palette();
        let theme_dim =
            |color: Color, ctx: &PaintCtx<'_>| ctx.theme().dim(color, !self.item.enabled);
        let ink = match self.selected {
            true => palette.on_selection,
            false => self.item.ink.unwrap_or(palette.text),
        };
        let label_color = ctx.animate_curve("label", theme_dim(ink, ctx), motion::COLOR);
        let meta_color = theme_dim(palette.text_muted, ctx);
        let font_size = self.metrics.size.font_size(ctx.theme());

        self.paint_check(state, ctx, row);
        let row = self.beside_check(ctx, row);
        if let Some(expanded) = self.item.expanded {
            let rect = self
                .metrics
                .glyph_rect(self.metrics.chevron_x(row, &self.item), row);
            paint_twistie(ctx, rect, expanded, meta_color);
        }
        self.paint_leading(state, ctx, row, meta_color);

        let x = self.metrics.content_x(row, &self.item);
        let width = match self.paint_action(state, ctx, row) {
            Some((occupied, _)) if self.item.action_always_shown => {
                let before = Rect::new(row.x(), row.y(), occupied.x() - row.x(), row.height());
                self.paint_ends(ctx, before, x, meta_color)
            }
            Some((occupied, shown)) if shown >= 1.0 => (occupied.min_x() - x).max(0.0),
            Some((occupied, shown)) => {
                let mut ends = 0.0;
                ctx.with_opacity(1.0 - shown, |ctx| {
                    ends = self.paint_ends(ctx, row, x, meta_color);
                });
                ends.min((occupied.min_x() - x).max(0.0))
            }
            None => self.paint_ends(ctx, row, x, meta_color),
        };

        let [found, secondary_found] = self.marks(ctx);
        let label = TextRun::new(self.item.label.clone(), font_size)
            .no_wrap()
            .spans(found);
        match &self.item.secondary {
            None => draw_cell(ctx, row, x, width, label, label_color),
            Some(secondary) => {
                let secondary = TextRun::new(secondary.clone(), font_size * SECONDARY_FONT)
                    .no_wrap()
                    .spans(secondary_found);
                let top = row.center().y - (label.line_height + secondary.line_height) / 2.0;
                let first = Rect::new(x, top, width, label.line_height);
                let second = Rect::new(x, top + label.line_height, width, secondary.line_height);
                draw_cell(ctx, first, x, width, label, label_color);
                draw_cell(ctx, second, x, width, secondary, meta_color);
            }
        }
    }

    fn event(&self, state: &mut RowState, event: &Event, ctx: &mut EventCtx<'_>) {
        match event {
            Event::PointerMoved(position) => {
                let hovered = ctx.bounds().contains(*position);
                let hot = self.is_on_action(ctx.bounds(), *position);
                if state.hovered != hovered || state.hot_action != hot {
                    state.hovered = hovered;
                    state.hot_action = hot;
                    ctx.request_paint();
                }
            }
            Event::PointerEntered => {
                state.hovered = true;
                ctx.request_paint();
            }
            Event::PointerExited => {
                state.hovered = false;
                state.hot_action = false;
                ctx.request_paint();
            }
            Event::PointerPressed {
                button: PointerButton::Primary,
                position,
                ..
            } => {
                let row = ctx.bounds();
                if let Some(target) = self.metrics.check_rect(row, &self.item)
                    && target.contains(*position)
                    && self.item.on_check.active(self.item.enabled)
                {
                    ctx.set_handled();
                    ctx.act(
                        &self.item.on_check,
                        (self.item.check.unwrap_or_default().toggled(),),
                    );
                    return;
                }
                if let Some(target) = self.metrics.chevron_rect(row, &self.item)
                    && target.contains(*position)
                    && self.item.on_expand.is_set()
                {
                    ctx.set_handled();
                    ctx.act(&self.item.on_expand, ());
                    return;
                }
                if self.is_on_action(row, *position) {
                    state.held_action = true;
                    ctx.set_handled();
                    ctx.capture_pointer();
                    ctx.request_paint();
                }
            }
            Event::PointerReleased {
                button: PointerButton::Primary,
                position,
                ..
            } if state.held_action => {
                state.held_action = false;
                ctx.set_handled();
                ctx.release_pointer();
                ctx.request_paint();
                if let Some(action) = &self.item.action
                    && self.is_on_action(ctx.bounds(), *position)
                {
                    ctx.act(&action.press, ());
                }
            }
            Event::PointerCancelled if state.held_action => {
                state.held_action = false;
                ctx.request_paint();
            }
            _ => {}
        }
    }

    fn tooltip_at(&self, _state: &RowState, bounds: Rect, point: Point) -> Option<(Tooltip, Rect)> {
        let action = self.item.action.as_ref()?;
        let target = self.metrics.action_rect(bounds, &self.item)?;
        target
            .contains(point)
            .then(|| (action.tooltip.clone(), target))
    }

    fn same(&self, other: &Self) -> bool {
        self.item.looks_like(&other.item)
            && self.metrics == other.metrics
            && self.selected == other.selected
    }

    fn debug_name(&self) -> &'static str {
        "ListRow"
    }
}

impl std::fmt::Debug for Row {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ListRow")
            .field("label", &self.item.label)
            .field("selected", &self.selected)
            .finish_non_exhaustive()
    }
}

pub(crate) struct EmptyRow;

impl Widget for EmptyRow {
    type State = ();

    fn layout(&self) -> Layout {
        Layout::row().size(Length::FILL, Length::px(0.0)).fixed()
    }

    fn paint(&self, (): &mut (), _ctx: &mut PaintCtx<'_>) {}

    fn same(&self, _other: &Self) -> bool {
        true
    }

    fn debug_name(&self) -> &'static str {
        "MissingRow"
    }
}
