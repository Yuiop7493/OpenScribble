//! What iced's text editor doesn't have, for the field where notes are written:
//! a scrollbar (it scrolls, but doesn't say where it is) and a right click.

use std::cell::Cell;

use iced::advanced::graphics::text::{Text, cosmic_text::Buffer};
use iced::advanced::widget::{Operation, Tree, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, overlay, renderer};
use iced::{Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Vector, border, mouse};

use crate::style;

/// Like the app's other bars: 6 wide, 2 from the edges.
const WIDTH: f32 = 6.0;
const MARGIN: f32 = 2.0;
/// Shorter than this, it's hard to grab.
const MIN_LENGTH: f32 = 24.0;

/// `field`, a text editor, with a bar on its right side while its text is
/// longer than it. `scroll` makes the message that scrolls by so many lines;
/// `right_click` the one for a click there: in the window, and in the field.
pub fn with_mouse<'a, Message: 'a>(
    field: impl Into<Element<'a, Message>>,
    scroll: impl Fn(i32) -> Message + 'a,
    right_click: impl Fn(Point, Point) -> Message + 'a,
) -> Element<'a, Message> {
    Element::new(Field {
        field: field.into(),
        scroll: Box::new(scroll),
        right_click: Box::new(right_click),
    })
}

struct Field<'a, Message> {
    field: Element<'a, Message>,
    scroll: Box<dyn Fn(i32) -> Message + 'a>,
    right_click: Box<dyn Fn(Point, Point) -> Message + 'a>,
}

#[derive(Default)]
struct State {
    /// As last drawn; `None` if there is nothing to scroll.
    lines: Cell<Option<Lines>>,
    /// While the bar is dragged: where it was taken, from its top.
    grabbed: Option<f32>,
}

/// Lines as they show, so a long paragraph is many of them.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Lines {
    all: f32,
    /// How many fit in the field.
    fit: f32,
    above: f32,
}

impl Lines {
    /// iced only divides in lines the text that was in sight at least once:
    /// for the rest this is a guess, right again at both ends of the note.
    fn of(buffer: &Buffer) -> Option<Self> {
        let metrics = buffer.metrics();
        let (Some(width), Some(height)) = buffer.size() else {
            return None;
        };
        let letters = (width / (metrics.font_size * 0.5)).max(1.0);
        let scroll = buffer.scroll();
        let (mut all, mut above) = (0.0, scroll.vertical / metrics.line_height);
        for (index, line) in buffer.lines.iter().enumerate() {
            let lines = match line.layout_opt() {
                Some(lines) => lines.len() as f32,
                None => (line.text().len() as f32 / letters).ceil().max(1.0),
            };
            all += lines;
            if index < scroll.line {
                above += lines;
            }
        }
        let fit = height / metrics.line_height;
        // Less than a line is only rounding.
        (all - fit > 0.5).then_some(Self { all, fit, above })
    }

    fn hidden(&self) -> f32 {
        self.all - self.fit
    }

    /// The bar in a field with these `bounds`.
    fn bar(&self, bounds: Rectangle) -> Rectangle {
        let rail = bounds.height - 2.0 * MARGIN;
        let height = (rail * self.fit / self.all).max(MIN_LENGTH).min(rail);
        let y = (rail - height) * (self.above / self.hidden()).clamp(0.0, 1.0);
        Rectangle {
            x: bounds.x + bounds.width - MARGIN - WIDTH,
            y: bounds.y + MARGIN + y,
            width: WIDTH,
            height,
        }
    }

    /// How many lines to scroll to have the top of the bar at `y`.
    fn to(&self, y: f32, bounds: Rectangle) -> i32 {
        let free = bounds.height - 2.0 * MARGIN - self.bar(bounds).height;
        let part = ((y - bounds.y - MARGIN) / free.max(1.0)).clamp(0.0, 1.0);
        (part * self.hidden() - self.above).round() as i32
    }
}

/// Where a click is for the bar, margins included.
fn rail(bounds: Rectangle) -> Rectangle {
    let width = WIDTH + 2.0 * MARGIN;
    Rectangle {
        x: bounds.x + bounds.width - width,
        width,
        ..bounds
    }
}

impl<Message> Field<'_, Message> {
    fn drag(&self, state: &State, y: f32, bounds: Rectangle, shell: &mut Shell<'_, Message>) {
        let (Some(lines), Some(grabbed)) = (state.lines.get(), state.grabbed) else {
            return;
        };
        let by = lines.to(y - grabbed, bounds);
        if by != 0 {
            shell.publish((self.scroll)(by));
            // The mouse can move again before the next drawing.
            let above = lines.above + by as f32;
            state.lines.set(Some(Lines { above, ..lines }));
        }
    }
}

impl<Message> Widget<Message, Theme, Renderer> for Field<'_, Message> {
    fn size(&self) -> Size<Length> {
        self.field.as_widget().size()
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.field)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.field));
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let field = self.field.as_widget_mut();
        field.layout(&mut tree.children[0], renderer, limits)
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        look: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let field = self.field.as_widget();
        field.draw(&tree.children[0], renderer, theme, look, layout, cursor, viewport);

        // What was just drawn is the only way to the editor's text.
        let texts = renderer.layers().iter().flat_map(|layer| &layer.text);
        let editor = texts.flat_map(|item| item.as_slice()).rev().find_map(|text| match text {
            Text::Editor { editor, .. } => editor.upgrade(),
            _ => None,
        });
        let lines = editor.and_then(|editor| Lines::of(editor.buffer()));
        tree.state.downcast_ref::<State>().lines.set(lines);
        if let Some(lines) = lines {
            renderer::Renderer::fill_quad(
                renderer,
                renderer::Quad {
                    bounds: lines.bar(layout.bounds()),
                    border: border::rounded(4),
                    ..renderer::Quad::default()
                },
                style::colors(theme).line,
            );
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
        let state = tree.state.downcast_mut::<State>();
        match (event, state.lines.get()) {
            (Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)), Some(lines))
                if cursor.is_over(rail(bounds)) =>
            {
                let Point { y, .. } = cursor.position().unwrap_or_default();
                let bar = lines.bar(bounds);
                let on_it = (bar.y..=bar.y + bar.height).contains(&y);
                // A click above or under the bar brings its middle there.
                state.grabbed = Some(if on_it { y - bar.y } else { bar.height / 2.0 });
                self.drag(state, y, bounds, shell);
                shell.capture_event();
            }
            (Event::Mouse(mouse::Event::CursorMoved { position }), _)
                if state.grabbed.is_some() =>
            {
                self.drag(state, position.y, bounds, shell);
                shell.capture_event();
            }
            (Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)), _)
                if state.grabbed.is_some() =>
            {
                state.grabbed = None;
                shell.capture_event();
            }
            (Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)), _)
                if cursor.is_over(bounds) =>
            {
                let at = cursor.position().unwrap_or_default();
                let inside = at - Vector::new(bounds.x, bounds.y);
                shell.publish((self.right_click)(at, inside));
                shell.capture_event();
            }
            _ => self.field.as_widget_mut().update(
                &mut tree.children[0],
                event,
                layout,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            ),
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
        let on_bar = state.lines.get().is_some() && cursor.is_over(rail(layout.bounds()));
        if on_bar || state.grabbed.is_some() {
            return mouse::Interaction::Idle;
        }
        let field = self.field.as_widget();
        field.mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        let field = self.field.as_widget_mut();
        field.operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        let field = self.field.as_widget_mut();
        field.overlay(&mut tree.children[0], layout, renderer, viewport, translation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_goes_from_top_to_bottom() {
        let bounds = Rectangle::new(Point::new(100.0, 50.0), Size::new(500.0, 404.0));
        let mut lines = Lines { all: 100.0, fit: 20.0, above: 0.0 };
        assert_eq!(lines.bar(bounds).y, 52.0);
        assert_eq!(lines.bar(bounds).height, 80.0);
        assert_eq!((lines.to(0.0, bounds), lines.to(9999.0, bounds)), (0, 80));
        lines.above = 80.0;
        let bar = lines.bar(bounds);
        assert_eq!(bar.y + bar.height, 452.0);
        assert_eq!((lines.to(bar.y, bounds), lines.to(0.0, bounds)), (0, -80));
        // It's never too short to grab, nor longer than the field.
        lines.all = 1e6;
        assert_eq!(lines.bar(bounds).height, MIN_LENGTH);
        let low = Rectangle { height: 14.0, ..bounds };
        assert_eq!(lines.bar(low).height, 10.0);
        assert!(lines.to(60.0, low).abs() <= 1_000_000);
    }
}
