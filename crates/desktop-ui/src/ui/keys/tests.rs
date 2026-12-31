use iced::advanced::clipboard;
use iced::advanced::widget::operation::Outcome;
use iced::advanced::widget::{Id, Operation, operation::Focusable};
use iced::keyboard::{self, Key, key::Named};
use iced::widget::{Space, button as plain_button, column, pick_list, scrollable, text_input};
use iced::{Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, mouse, window};
use iced_test::runtime::{UserInterface, user_interface::Cache};

use super::*;
use crate::ui::theme::Palette;
use app_core::{AccentColor, SurfaceOpacity};

const WINDOW: Size = Size::new(400.0, 300.0);

/// What is drawn has no meaning here, only what the keys do.
#[derive(Debug, Clone, PartialEq)]
enum Did {
    Pressed,
    Switched,
    Typed(String),
    Picked(&'static str),
    Slid(i32),
}

struct Screen {
    cache: Cache,
    renderer: Renderer,
    build: fn(window::Id) -> Element<'static, Did>,
    id: window::Id,
}

/// The focused control, counted from the first.
#[derive(Default)]
struct Focused {
    met: usize,
    at: Option<usize>,
}

impl Operation<()> for Focused {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<()>)) {
        operate(self);
    }

    fn focusable(&mut self, _id: Option<&Id>, _bounds: Rectangle, state: &mut dyn Focusable) {
        if state.is_focused() {
            assert_eq!(self.at, None, "two controls have the focus");
            self.at = Some(self.met);
        }
        self.met += 1;
    }
}

impl Screen {
    fn new(build: fn(window::Id) -> Element<'static, Did>) -> Self {
        Self {
            cache: Cache::new(),
            renderer: headless_renderer(),
            build,
            id: window::Id::unique(),
        }
    }

    fn with<T>(
        &mut self,
        act: impl FnOnce(&mut UserInterface<'_, Did, Theme, Renderer>, &mut Renderer) -> T,
    ) -> T {
        let cache = std::mem::take(&mut self.cache);
        let mut ui = UserInterface::build((self.build)(self.id), WINDOW, cache, &mut self.renderer);
        let result = act(&mut ui, &mut self.renderer);
        self.cache = ui.into_cache();
        result
    }

    fn operate(&mut self, operation: impl Operation<()> + 'static) {
        self.with(|ui, renderer| {
            let mut next: Option<Box<dyn Operation<()>>> = Some(Box::new(operation));
            while let Some(mut operation) = next.take() {
                ui.operate(renderer, operation.as_mut());
                if let Outcome::Chain(chained) = operation.finish() {
                    next = Some(chained);
                }
            }
        });
    }

    fn tab(&mut self) -> Option<usize> {
        self.operate(focus::find(self.id, Direction::Next));
        self.focused()
    }

    fn back_tab(&mut self) -> Option<usize> {
        self.operate(focus::find(self.id, Direction::Previous));
        self.focused()
    }

    fn focused(&mut self) -> Option<usize> {
        self.with(|ui, renderer| {
            let mut focused = Focused::default();
            ui.operate(renderer, &mut focused);
            focused.at
        })
    }

    fn send(&mut self, event: Event, at: Option<Point>) -> (Vec<Did>, bool) {
        self.with(|ui, renderer| {
            let mut did = Vec::new();
            let cursor = at.map_or(mouse::Cursor::Unavailable, mouse::Cursor::Available);
            let (_, statuses) =
                ui.update(&[event], cursor, renderer, &mut clipboard::Null, &mut did);
            (did, statuses[0] == iced::event::Status::Captured)
        })
    }

    fn press(&mut self, key: Named) -> (Vec<Did>, bool) {
        self.send(iced_test::simulator::press_key(key, None), None)
    }
}

/// Draws without a window or a graphics card.
pub fn headless_renderer() -> Renderer {
    use iced_test::core::renderer::Headless;
    let renderer = Renderer::new(iced::Font::DEFAULT, iced::Pixels(16.0), Some("tiny-skia"));
    iced_test::futures::futures::executor::block_on(renderer)
        .expect("the software renderer works everywhere")
}

/// What Tab does in a window.
pub fn next_control(window: window::Id) -> Box<dyn Operation<()>> {
    Box::new(focus::find(window, Direction::Next))
}

fn palette() -> Palette {
    Palette::from_config(true, AccentColor::Emerald, SurfaceOpacity::default())
}

const PICKS: [&str; 3] = ["a", "b", "c"];

fn form(id: window::Id) -> Element<'static, Did> {
    let p = palette();
    let typed = |hint| text_input(hint, "typed").on_input(Did::Typed);
    root(
        id,
        column![
            button(
                p,
                plain_button("ok").on_press(Did::Pressed),
                Some(Did::Pressed)
            ),
            button(p, plain_button("off"), None),
            field(typed("name"), true),
            field(text_input("off", ""), false),
            switch(
                p,
                plain_button("switch").on_press(Did::Switched),
                Some(Did::Switched)
            ),
            drop_down(
                p,
                pick_list(PICKS, Some("b"), Did::Picked),
                Some(Did::Picked("a")),
                Some(Did::Picked("c"))
            ),
            choice(
                p,
                Space::new().width(50).height(10),
                vec![],
                vec![Did::Slid(1), Did::Slid(2)]
            ),
        ],
    )
}

#[test]
fn tab_goes_through_what_can_be_used_and_round() {
    let mut screen = Screen::new(form);
    let there: Vec<_> = (0..6).map(|_| screen.tab()).collect();
    assert_eq!(there, [0, 1, 2, 3, 4, 0].map(Some));
    assert_eq!(screen.back_tab(), Some(4));
    assert_eq!(screen.back_tab(), Some(3));
}

#[test]
fn another_window_keeps_its_focus() {
    let mut screen = Screen::new(form);
    assert_eq!(screen.tab(), Some(0));
    screen.operate(focus::find(window::Id::unique(), Direction::Next));
    assert_eq!(screen.focused(), Some(0));
}

#[test]
fn space_and_enter_press_what_has_the_focus() {
    let mut screen = Screen::new(form);
    assert_eq!(
        screen.press(Named::Enter),
        (vec![], false),
        "nothing has the focus"
    );
    screen.tab();
    assert_eq!(screen.press(Named::Space), (vec![Did::Pressed], true));
    assert_eq!(screen.press(Named::Enter), (vec![Did::Pressed], true));
    screen.tab();
    screen.tab();
    assert_eq!(screen.press(Named::Space), (vec![Did::Switched], true));
    // Enter belongs to the default button of the form.
    assert_eq!(screen.press(Named::Enter), (vec![], false));
}

#[test]
fn a_field_gets_its_text_selected_and_leaves_escape_and_enter_to_the_form() {
    let mut screen = Screen::new(form);
    screen.tab();
    screen.tab();
    let typed = iced_test::simulator::press_key(Key::Character("x".into()), Some("x".into()));
    assert_eq!(
        screen.send(typed, None),
        (vec![Did::Typed("x".into())], true)
    );
    assert_eq!(screen.press(Named::Escape), (vec![], false));
    assert_eq!(screen.press(Named::Enter), (vec![], false));
}

#[test]
fn arrows_change_a_value_and_stop_at_its_end() {
    let mut screen = Screen::new(form);
    (0..4).for_each(|_| {
        screen.tab();
    });
    assert_eq!(screen.press(Named::ArrowUp), (vec![Did::Picked("a")], true));
    assert_eq!(
        screen.press(Named::ArrowDown),
        (vec![Did::Picked("c")], true)
    );
    screen.tab();
    assert_eq!(screen.press(Named::ArrowLeft), (vec![], true));
    assert_eq!(
        screen.press(Named::ArrowRight),
        (vec![Did::Slid(1), Did::Slid(2)], true)
    );
}

#[test]
fn space_opens_a_list_and_escape_closes_only_the_list() {
    let mut screen = Screen::new(form);
    (0..4).for_each(|_| {
        screen.tab();
    });
    assert_eq!(screen.press(Named::Escape), (vec![], false));
    assert_eq!(screen.press(Named::Space), (vec![], true));
    assert_eq!(screen.press(Named::Escape), (vec![], true));
    assert_eq!(
        screen.press(Named::Escape),
        (vec![], false),
        "the list was closed"
    );
}

#[test]
fn a_clicked_control_takes_no_keys_but_tab_goes_on_from_it() {
    let mut screen = Screen::new(form);
    let click = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
    screen.send(click, Some(Point::new(5.0, 5.0)));
    assert_eq!(screen.press(Named::Enter), (vec![], false));
    assert_eq!(screen.tab(), Some(1));
}

#[test]
fn a_held_key_presses_once() {
    let mut screen = Screen::new(form);
    screen.tab();
    let mut held = iced_test::simulator::press_key(Named::Space, None);
    if let Event::Keyboard(keyboard::Event::KeyPressed { repeat, .. }) = &mut held {
        *repeat = true;
    }
    assert_eq!(screen.send(held, None), (vec![], true));
}

fn long(id: window::Id) -> Element<'static, Did> {
    let field = |name| field(text_input(name, "").on_input(Did::Typed), true);
    let gap = || Space::new().height(1000);
    root(
        id,
        scrollable(column![field("first"), gap(), field("last")]).height(Length::Fill),
    )
}

/// How far the first scrollable is scrolled.
struct Offset(f32);

impl Operation<()> for Offset {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<()>)) {
        operate(self);
    }

    fn scrollable(
        &mut self,
        _id: Option<&Id>,
        _bounds: Rectangle,
        _content: Rectangle,
        translation: iced::Vector,
        _state: &mut dyn iced::advanced::widget::operation::Scrollable,
    ) {
        self.0 = translation.y;
    }
}

#[test]
fn a_control_out_of_sight_is_scrolled_into_view() {
    let mut screen = Screen::new(long);
    let offset = |screen: &mut Screen| {
        screen.with(|ui, renderer| {
            let mut offset = Offset(-1.0);
            ui.operate(renderer, &mut offset);
            offset.0
        })
    };
    screen.tab();
    assert_eq!(offset(&mut screen), 0.0);
    screen.tab();
    assert!(offset(&mut screen) > 700.0);
    screen.tab();
    assert_eq!(offset(&mut screen), 0.0);
}
