use std::time::{Duration, Instant};

use iced::advanced::layout::{self, Layout};
use iced::advanced::renderer::{self, Renderer as _};
use iced::advanced::widget::{Operation, Tree, Widget, tree};
use iced::advanced::{Clipboard, Shell, overlay};
use iced::{
    Border, Color, Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Vector, mouse,
    window,
};
use sdw_core::SlideBox;

use crate::editor::canvas::{
    DOUBLE_CLICK_DIST, DOUBLE_CLICK_MS, HANDLE_HIT, HANDLE_SIZE, Handle, PRIMARY_HANDLE_COLOR,
    SNAP_GUIDE_COLOR, apply_move, apply_resize,
};
use crate::style;

#[derive(Clone, Copy)]
enum DragKind {
    Move,
    Resize(Handle),
}

#[derive(Clone, Copy)]
struct DragState {
    id: u32,
    kind: DragKind,
    start_cursor: Point,
    start_box: SlideBox,
    moved: bool,
}

#[derive(Default)]
struct State {
    drag: Option<DragState>,
    last_click: Option<(Instant, Point, u32)>,
    hovered: Option<u32>,
    hovered_handle: Option<(u32, Handle)>,
    snap_x: bool,
    snap_y: bool,
}

#[derive(Clone, Copy)]
pub(super) struct ElementItem {
    pub id: u32,
    pub bounds: SlideBox,
    pub editable_text: bool,
}

pub(super) struct ElementCanvas<'a, Message> {
    children: Vec<Element<'a, Message>>,
    has_editor: bool,
    canvas_size: Size,
    elements: Vec<ElementItem>,
    selected: Option<u32>,
    editing: Option<u32>,
    on_select: Box<dyn Fn(Option<u32>) -> Message + 'a>,
    on_edit: Box<dyn Fn(u32) -> Message + 'a>,
    on_change: Box<dyn Fn(u32, SlideBox) -> Message + 'a>,
    on_commit: Message,
}

impl<'a, Message> ElementCanvas<'a, Message> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        content: Element<'a, Message>,
        inline_editor: Option<Element<'a, Message>>,
        canvas_size: Size,
        elements: Vec<ElementItem>,
        selected: Option<u32>,
        editing: Option<u32>,
        on_select: impl Fn(Option<u32>) -> Message + 'a,
        on_edit: impl Fn(u32) -> Message + 'a,
        on_change: impl Fn(u32, SlideBox) -> Message + 'a,
        on_commit: Message,
    ) -> Self {
        let has_editor = inline_editor.is_some();
        let mut children = Vec::with_capacity(2);
        children.push(content);
        if let Some(editor) = inline_editor {
            children.push(editor);
        }
        Self {
            children,
            has_editor,
            canvas_size,
            elements,
            selected,
            editing,
            on_select: Box::new(on_select),
            on_edit: Box::new(on_edit),
            on_change: Box::new(on_change),
            on_commit,
        }
    }

    fn item(&self, id: u32) -> Option<ElementItem> {
        self.elements.iter().copied().find(|item| item.id == id)
    }

    fn pixel_rect(&self, origin: Point, rect: SlideBox) -> Rectangle {
        Rectangle {
            x: origin.x + rect.x * self.canvas_size.width,
            y: origin.y + rect.y * self.canvas_size.height,
            width: rect.width * self.canvas_size.width,
            height: rect.height * self.canvas_size.height,
        }
    }

    fn hit_handle(&self, origin: Point, pos: Point) -> Option<(u32, Handle)> {
        let id = self.selected?;
        let item = self.item(id)?;
        let rect = self.pixel_rect(origin, item.bounds);
        Handle::ALL.into_iter().find_map(|handle| {
            let center = handle.point(rect);
            let hit = Rectangle {
                x: center.x - HANDLE_HIT,
                y: center.y - HANDLE_HIT,
                width: HANDLE_HIT * 2.0,
                height: HANDLE_HIT * 2.0,
            };
            hit.contains(pos).then_some((id, handle))
        })
    }

    fn hit_target(&self, origin: Point, pos: Point) -> Option<ElementItem> {
        self.elements
            .iter()
            .rev()
            .copied()
            .find(|item| self.pixel_rect(origin, item.bounds).contains(pos))
    }

    fn draw_chrome(
        &self,
        renderer: &mut Renderer,
        state: &State,
        origin: Point,
        item: ElementItem,
        selected: bool,
    ) {
        let rect = self.pixel_rect(origin, item.bounds);
        let engaged = state.drag.is_some_and(|drag| drag.id == item.id)
            || self.editing == Some(item.id)
            || state.hovered == Some(item.id);
        let (border_color, border_width) = if !selected {
            if !engaged {
                return;
            }
            (Color::from_rgba(0.76, 0.78, 0.84, 0.55), 1.0)
        } else if engaged {
            (style::INVERSE, 1.25)
        } else {
            (Color::from_rgba(1.0, 1.0, 1.0, 0.50), 1.0)
        };
        renderer.fill_quad(
            renderer::Quad {
                bounds: rect,
                border: Border {
                    color: border_color,
                    width: border_width,
                    ..Border::default()
                },
                ..renderer::Quad::default()
            },
            Color::TRANSPARENT,
        );
        if !selected {
            return;
        }
        let handle_border = if engaged {
            Color::BLACK
        } else {
            Color::from_rgba(0.0, 0.0, 0.0, 0.50)
        };
        for &handle in &Handle::ALL {
            let hovered = state.drag.is_some_and(|drag| {
                matches!(drag.kind, DragKind::Resize(h) if drag.id == item.id && h == handle)
            }) || state.hovered_handle == Some((item.id, handle));
            let size = if hovered {
                HANDLE_SIZE + 1.5
            } else {
                HANDLE_SIZE
            };
            let fill = if handle == Handle::TopLeft {
                Color {
                    a: if engaged { 1.0 } else { 0.55 },
                    ..PRIMARY_HANDLE_COLOR
                }
            } else {
                Color::from_rgba(1.0, 1.0, 1.0, if engaged { 1.0 } else { 0.55 })
            };
            let center = handle.point(rect);
            renderer.fill_quad(
                renderer::Quad {
                    bounds: Rectangle {
                        x: center.x - size * 0.5,
                        y: center.y - size * 0.5,
                        width: size,
                        height: size,
                    },
                    border: Border {
                        color: handle_border,
                        width: 1.0,
                        ..Border::default()
                    },
                    ..renderer::Quad::default()
                },
                fill,
            );
        }
    }
}

impl<Message: Clone> Widget<Message, Theme, Renderer> for ElementCanvas<'_, Message> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        self.children.iter().map(Tree::new).collect()
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(&self.children);
    }

    fn size(&self) -> Size<Length> {
        Size::new(
            Length::Fixed(self.canvas_size.width),
            Length::Fixed(self.canvas_size.height),
        )
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        _limits: &layout::Limits,
    ) -> layout::Node {
        let content_limits = layout::Limits::new(self.canvas_size, self.canvas_size);
        let content_node = self.children[0].as_widget_mut().layout(
            &mut tree.children[0],
            renderer,
            &content_limits,
        );
        let mut nodes = vec![content_node];

        if self.has_editor
            && let Some(id) = self.editing
            && let Some(item) = self.item(id)
        {
            let rect = self.pixel_rect(Point::ORIGIN, item.bounds);
            let editor_size = Size::new(rect.width.max(1.0), rect.height.max(1.0));
            let editor_limits = layout::Limits::new(editor_size, editor_size);
            let editor_node = self.children[1]
                .as_widget_mut()
                .layout(&mut tree.children[1], renderer, &editor_limits)
                .move_to(Point::new(rect.x, rect.y));
            nodes.push(editor_node);
        }

        layout::Node::with_children(self.canvas_size, nodes)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        for (index, child_layout) in layout.children().enumerate() {
            if let Some(child) = self.children.get_mut(index) {
                child.as_widget_mut().operate(
                    &mut tree.children[index],
                    child_layout,
                    renderer,
                    operation,
                );
            }
        }
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let origin = bounds.position();

        match event {
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                let next_handle = self.hit_handle(origin, *position);
                let next_hovered = next_handle.map(|(id, _)| id).or_else(|| {
                    bounds
                        .contains(*position)
                        .then(|| self.hit_target(origin, *position).map(|item| item.id))
                        .flatten()
                });
                let state = tree.state.downcast_mut::<State>();
                if state.hovered != next_hovered || state.hovered_handle != next_handle {
                    state.hovered = next_hovered;
                    state.hovered_handle = next_handle;
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::CursorLeft) => {
                let state = tree.state.downcast_mut::<State>();
                if state.hovered.take().is_some() || state.hovered_handle.take().is_some() {
                    shell.request_redraw();
                }
            }
            _ => {}
        }

        let intercept_press = matches!(
            event,
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
        ) && cursor.position().is_some_and(|pos| {
            self.hit_handle(origin, pos).is_some()
                || (self.has_editor
                    && self
                        .editing
                        .and_then(|id| self.item(id))
                        .is_some_and(|item| !self.pixel_rect(origin, item.bounds).contains(pos)))
        });

        let state = tree.state.downcast_mut::<State>();
        let dragging = state.drag.is_some();

        if self.has_editor
            && !dragging
            && !intercept_press
            && let Some(editor_layout) = layout.children().nth(1)
        {
            self.children[1].as_widget_mut().update(
                &mut tree.children[1],
                event,
                editor_layout,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
            if shell.is_event_captured() {
                return;
            }
        }

        let state = tree.state.downcast_mut::<State>();
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let Some(pos) = cursor.position() else {
                    return;
                };
                if let Some((id, handle)) = self.hit_handle(origin, pos)
                    && let Some(item) = self.item(id)
                {
                    state.drag = Some(DragState {
                        id,
                        kind: DragKind::Resize(handle),
                        start_cursor: pos,
                        start_box: item.bounds,
                        moved: false,
                    });
                    state.last_click = None;
                    shell.request_redraw();
                    shell.capture_event();
                    return;
                }
                if !bounds.contains(pos) {
                    return;
                }
                match self.hit_target(origin, pos) {
                    Some(item) => {
                        let now = Instant::now();
                        let is_double = state.last_click.is_some_and(|(at, prev_pos, prev)| {
                            prev == item.id
                                && now.duration_since(at) <= Duration::from_millis(DOUBLE_CLICK_MS)
                                && pos.distance(prev_pos) <= DOUBLE_CLICK_DIST
                        });
                        if is_double && item.editable_text {
                            state.last_click = None;
                            state.drag = None;
                            shell.publish((self.on_edit)(item.id));
                        } else {
                            state.last_click = Some((now, pos, item.id));
                            state.drag = Some(DragState {
                                id: item.id,
                                kind: DragKind::Move,
                                start_cursor: pos,
                                start_box: item.bounds,
                                moved: false,
                            });
                            shell.publish((self.on_select)(Some(item.id)));
                        }
                        shell.request_redraw();
                        shell.capture_event();
                    }
                    None => {
                        state.last_click = None;
                        if self.editing.is_some() || self.selected.is_some() {
                            shell.publish((self.on_select)(None));
                            shell.request_redraw();
                            shell.capture_event();
                        }
                    }
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { position }) => {
                if let Some(drag) = &mut state.drag {
                    let dx = (position.x - drag.start_cursor.x) / self.canvas_size.width.max(1.0);
                    let dy = (position.y - drag.start_cursor.y) / self.canvas_size.height.max(1.0);
                    let next = match drag.kind {
                        DragKind::Move => {
                            let (next, snap_x, snap_y) = apply_move(drag.start_box, dx, dy);
                            state.snap_x = snap_x;
                            state.snap_y = snap_y;
                            next
                        }
                        DragKind::Resize(handle) => {
                            state.snap_x = false;
                            state.snap_y = false;
                            apply_resize(drag.start_box, handle, dx, dy)
                        }
                    };
                    if next != drag.start_box {
                        drag.moved = true;
                    }
                    shell.publish((self.on_change)(drag.id, next));
                    shell.request_redraw();
                    shell.capture_event();
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if let Some(drag) = state.drag.take() {
                    state.snap_x = false;
                    state.snap_y = false;
                    if drag.moved {
                        shell.publish(self.on_commit.clone());
                    }
                    shell.request_redraw();
                    shell.capture_event();
                }
            }
            Event::Window(window::Event::Unfocused)
                if state.drag.is_some()
                    || state.hovered.is_some()
                    || state.hovered_handle.is_some() =>
            {
                state.drag = None;
                state.snap_x = false;
                state.snap_y = false;
                state.hovered = None;
                state.hovered_handle = None;
                shell.request_redraw();
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let state = tree.state.downcast_ref::<State>();
        if let Some(drag) = state.drag {
            return match drag.kind {
                DragKind::Move => mouse::Interaction::Grabbing,
                DragKind::Resize(handle) => handle.cursor(),
            };
        }

        let origin = layout.bounds().position();
        if let Some(pos) = cursor.position() {
            if let Some((_, handle)) = self.hit_handle(origin, pos) {
                return handle.cursor();
            }
            if self.has_editor
                && let Some(editor_layout) = layout.children().nth(1)
            {
                let interaction = self.children[1].as_widget().mouse_interaction(
                    &tree.children[1],
                    editor_layout,
                    cursor,
                    viewport,
                    renderer,
                );
                if interaction != mouse::Interaction::None {
                    return interaction;
                }
            }
            if layout.bounds().contains(pos) && self.hit_target(origin, pos).is_some() {
                return mouse::Interaction::Grab;
            }
        }

        mouse::Interaction::None
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        renderer_style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let origin = bounds.position();
        let state = tree.state.downcast_ref::<State>();

        if let Some(content_layout) = layout.children().next() {
            self.children[0].as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                renderer_style,
                content_layout,
                cursor,
                viewport,
            );
        }

        if state.snap_x {
            let cx = origin.x + bounds.width * 0.5;
            renderer.fill_quad(
                renderer::Quad {
                    bounds: Rectangle {
                        x: cx - 0.5,
                        y: origin.y,
                        width: 1.0,
                        height: bounds.height,
                    },
                    ..renderer::Quad::default()
                },
                SNAP_GUIDE_COLOR,
            );
        }
        if state.snap_y {
            let cy = origin.y + bounds.height * 0.5;
            renderer.fill_quad(
                renderer::Quad {
                    bounds: Rectangle {
                        x: origin.x,
                        y: cy - 0.5,
                        width: bounds.width,
                        height: 1.0,
                    },
                    ..renderer::Quad::default()
                },
                SNAP_GUIDE_COLOR,
            );
        }

        if self.has_editor
            && let Some(editor_layout) = layout.children().nth(1)
        {
            self.children[1].as_widget().draw(
                &tree.children[1],
                renderer,
                theme,
                renderer_style,
                editor_layout,
                cursor,
                viewport,
            );
        }

        for &item in &self.elements {
            if self.selected != Some(item.id) {
                self.draw_chrome(renderer, state, origin, item, false);
            }
        }
        if let Some(id) = self.selected
            && let Some(item) = self.item(id)
        {
            self.draw_chrome(renderer, state, origin, item, true);
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        if self.has_editor
            && let Some(editor_layout) = layout.children().nth(1)
        {
            return self.children[1].as_widget_mut().overlay(
                &mut tree.children[1],
                editor_layout,
                renderer,
                viewport,
                translation,
            );
        }
        None
    }
}

impl<'a, Message: Clone + 'a> From<ElementCanvas<'a, Message>> for Element<'a, Message> {
    fn from(canvas: ElementCanvas<'a, Message>) -> Self {
        Element::new(canvas)
    }
}
