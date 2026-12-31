//! Lets a control that `iced` gives only to the mouse take the focus and be used with keys.

use iced::advanced::widget::{Operation, Tree, operation, tree};
use iced::advanced::{Clipboard, Layout, Shell, Widget, layout, mouse, overlay, renderer};
use iced::keyboard::{self, Key, key::Named};
use iced::{Border, Color, Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector};
use iced::{touch, window};

use crate::ui::theme::Palette;

const RING_WIDTH: f32 = 2.0;
/// Between the control and the ring.
const RING_GAP: f32 = 2.0;
const RING_RADIUS: f32 = 10.0;

/// A button: Space or Enter presses it. Without an action it is skipped.
pub fn button<'a, M: Clone + 'a>(
    p: Palette,
    content: impl Into<Element<'a, M>>,
    action: Option<M>,
) -> Element<'a, M> {
    let enter = true;
    Control::new(
        p,
        content,
        action.is_some(),
        Keys {
            press: action,
            enter,
            ..Keys::default()
        },
    )
}

/// A switch: Space turns it. Enter is left to the default button of the window.
pub fn switch<'a, M: Clone + 'a>(
    p: Palette,
    content: impl Into<Element<'a, M>>,
    action: Option<M>,
) -> Element<'a, M> {
    Control::new(
        p,
        content,
        action.is_some(),
        Keys {
            press: action,
            ..Keys::default()
        },
    )
}

/// A value the arrows change, or choices they go through. An end of the range has no messages.
pub fn choice<'a, M: Clone + 'a>(
    p: Palette,
    content: impl Into<Element<'a, M>>,
    previous: Vec<M>,
    next: Vec<M>,
) -> Element<'a, M> {
    let enabled = !(previous.is_empty() && next.is_empty());
    Control::new(
        p,
        content,
        enabled,
        Keys {
            previous,
            next,
            ..Keys::default()
        },
    )
}

/// A list that opens with Space, and whose value the arrows change.
pub fn drop_down<'a, M: Clone + 'a>(
    p: Palette,
    content: impl Into<Element<'a, M>>,
    previous: Option<M>,
    next: Option<M>,
) -> Element<'a, M> {
    let (previous, next) = (previous.into_iter().collect(), next.into_iter().collect());
    Control::new(
        p,
        content,
        true,
        Keys {
            previous,
            next,
            opens: true,
            ..Keys::default()
        },
    )
}

/// What the keys do.
struct Keys<M> {
    press: Option<M>,
    /// Enter presses too.
    enter: bool,
    previous: Vec<M>,
    next: Vec<M>,
    /// A press opens or closes the list of the content.
    opens: bool,
}

impl<M> Default for Keys<M> {
    fn default() -> Self {
        Self {
            press: None,
            enter: false,
            previous: Vec::new(),
            next: Vec::new(),
            opens: false,
        }
    }
}

struct Control<'a, M> {
    content: Element<'a, M>,
    ring: Color,
    enabled: bool,
    keys: Keys<M>,
}

#[derive(Debug, Default)]
struct State {
    focused: bool,
    /// Tab brought the focus here. After a click the focus is kept for the next Tab, but neither
    /// shown nor given any keys, as those of the phone window dial.
    by_keyboard: bool,
    /// The arrows changed the value under an open list, which has to light the new one.
    list_is_behind: bool,
}

impl operation::Focusable for State {
    fn is_focused(&self) -> bool {
        self.focused
    }

    fn focus(&mut self) {
        self.focused = true;
        self.by_keyboard = true;
    }

    fn unfocus(&mut self) {
        *self = Self::default();
    }
}

impl<'a, M: Clone + 'a> Control<'a, M> {
    #[allow(clippy::new_ret_no_self, reason = "it is used only as an element")]
    fn new(
        p: Palette,
        content: impl Into<Element<'a, M>>,
        enabled: bool,
        keys: Keys<M>,
    ) -> Element<'a, M> {
        Element::new(Self {
            content: content.into(),
            ring: p.accent,
            enabled,
            keys,
        })
    }

    fn list_is_open(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        viewport: &Rectangle,
    ) -> bool {
        self.keys.opens
            && self
                .content
                .as_widget_mut()
                .overlay(
                    &mut tree.children[0],
                    layout,
                    renderer,
                    viewport,
                    Vector::ZERO,
                )
                .is_some()
    }
}

/// What a key asks of the control.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Asked {
    Press,
    Previous,
    Next,
    CloseList,
}

impl<M> Keys<M> {
    fn asked(&self, key: &Key, focused: bool, list_is_open: bool) -> Option<Asked> {
        let Key::Named(key) = key else {
            return None;
        };
        match key {
            Named::Escape | Named::Enter if list_is_open => Some(Asked::CloseList),
            _ if !focused => None,
            Named::Space if self.press.is_some() || self.opens => Some(Asked::Press),
            Named::Enter if self.enter => Some(Asked::Press),
            Named::ArrowUp | Named::ArrowLeft if self.has_steps() => Some(Asked::Previous),
            Named::ArrowDown | Named::ArrowRight if self.has_steps() => Some(Asked::Next),
            _ => None,
        }
    }

    fn has_steps(&self) -> bool {
        !(self.previous.is_empty() && self.next.is_empty())
    }
}

fn publish_all<M: Clone>(messages: &[M], shell: &mut Shell<'_, M>) {
    for message in messages {
        shell.publish(message.clone());
    }
}

impl<'a, M: Clone + 'a> Widget<M, Theme, Renderer> for Control<'a, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        operation: &mut dyn Operation,
    ) {
        if self.enabled {
            let state = tree.state.downcast_mut::<State>();
            operation.focusable(None, layout.bounds(), state);
        }
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) {
        let mut click =
            |content: &mut Element<'a, M>, tree: &mut Tree, shell: &mut Shell<'_, M>| {
                let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
                let on_it = mouse::Cursor::Available(layout.bounds().center());
                let tree = &mut tree.children[0];
                content.as_widget_mut().update(
                    tree, &press, layout, on_it, renderer, clipboard, shell, viewport,
                );
            };
        let mut asked_now = None;
        match event {
            Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                modifiers,
                repeat,
                ..
            }) if (*modifiers - keyboard::Modifiers::SHIFT).is_empty() => {
                let list_is_open = self.list_is_open(tree, layout, renderer, viewport);
                let state = tree.state.downcast_mut::<State>();
                asked_now = self.keys.asked(key, state.by_keyboard, list_is_open);
                state.list_is_behind =
                    list_is_open && matches!(asked_now, Some(Asked::Previous | Asked::Next));
                // A key that is held down turns a switch once.
                if *repeat && asked_now == Some(Asked::Press) {
                    shell.capture_event();
                    return;
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(_))
            | Event::Touch(touch::Event::FingerPressed { .. }) => {
                let focused = self.enabled && cursor.is_over(layout.bounds());
                *tree.state.downcast_mut::<State>() = State {
                    focused,
                    ..State::default()
                };
            }
            Event::Window(window::Event::RedrawRequested(_)) => {
                let state = tree.state.downcast_mut::<State>();
                if std::mem::take(&mut state.list_is_behind)
                    && self.list_is_open(tree, layout, renderer, viewport)
                {
                    // Opening it again is what makes the list light the chosen value.
                    click(&mut self.content, tree, shell);
                    click(&mut self.content, tree, shell);
                }
            }
            _ => {}
        }
        if let Some(asked) = asked_now {
            shell.capture_event();
            shell.request_redraw();
            match (asked, &self.keys.press) {
                (Asked::Press, Some(action)) => shell.publish(action.clone()),
                (Asked::Press | Asked::CloseList, _) => click(&mut self.content, tree, shell),
                (Asked::Previous, _) => publish_all(&self.keys.previous, shell),
                (Asked::Next, _) => publish_all(&self.keys.next, shell),
            }
            return;
        }
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        use iced::advanced::Renderer as _;

        let content = self.content.as_widget();
        content.draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
        if !(self.enabled && tree.state.downcast_ref::<State>().by_keyboard) {
            return;
        }
        let ring = renderer::Quad {
            bounds: layout.bounds().expand(RING_GAP + RING_WIDTH),
            border: Border {
                color: self.ring,
                width: RING_WIDTH,
                radius: RING_RADIUS.into(),
            },
            ..Default::default()
        };
        // In a layer of its own, or the control would cover it.
        renderer.with_layer(*viewport, |renderer| {
            renderer.fill_quad(ring, Color::TRANSPARENT)
        });
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        let content = self.content.as_widget();
        content.mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, M, Theme, Renderer>> {
        let content = self.content.as_widget_mut();
        content.overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}
