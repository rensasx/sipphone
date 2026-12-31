//! Moves the focus and scrolls inside one window. An operation of `iced` goes through all windows,
//! so each window has a root it can be told by.

use iced::advanced::widget::operation::{Focusable, Outcome, Scrollable, TextInput};
use iced::advanced::widget::{Id, Operation, operate};
use iced::widget::container;
use iced::widget::scrollable::AbsoluteOffset;
use iced::{Element, Length, Rectangle, Task, Vector, window};

/// Kept free above and below a control that was scrolled into view.
const SCROLL_MARGIN: f32 = 24.0;
const LINE_HEIGHT: f32 = 40.0;
/// How much of the visible height a page key moves by; the rest stays for orientation.
const PAGE_SHARE: f32 = 0.9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Next,
    Previous,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scroll {
    LineUp,
    LineDown,
    PageUp,
    PageDown,
    Top,
    Bottom,
}

/// Marks everything a window shows as belonging to it.
pub fn root<'a, M: 'a>(window: window::Id, content: impl Into<Element<'a, M>>) -> Element<'a, M> {
    container(content)
        .id(root_id(window))
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn root_id(window: window::Id) -> Id {
    Id::from(format!("window-{window}"))
}

/// Gives the focus to the next control of the window, after the last one to the first. The control
/// is scrolled into view, and the text of a field is selected.
pub fn move_focus<M: Send + 'static>(window: window::Id, direction: Direction) -> Task<M> {
    operate(find(window, direction)).discard()
}

/// Scrolls what the window shows.
pub fn scroll<M: Send + 'static>(window: window::Id, scroll: Scroll) -> Task<M> {
    operate(ScrollBy {
        place: Place::new(window),
        scroll,
    })
    .discard()
}

pub(super) fn find(window: window::Id, direction: Direction) -> impl Operation<()> + 'static {
    Find {
        place: Place::new(window),
        direction,
        stops: Vec::new(),
        scrolls: Vec::new(),
    }
}

/// Where in the windows an operation is.
struct Place {
    root: Id,
    inside: bool,
    /// The widget that was just met is the root, so what it holds is inside.
    at_root: bool,
    /// The scrollable just met, and the one around the current widgets, counted from 0.
    met_scroll: Option<usize>,
    scroll: Option<usize>,
    scrolls: usize,
}

impl Place {
    fn new(window: window::Id) -> Self {
        Self::at(root_id(window))
    }

    fn at(root: Id) -> Self {
        Self {
            root,
            inside: false,
            at_root: false,
            met_scroll: None,
            scroll: None,
            scrolls: 0,
        }
    }

    fn meet_container(&mut self, id: Option<&Id>) {
        self.at_root = id == Some(&self.root);
    }

    fn meet_scrollable(&mut self) {
        self.met_scroll = Some(self.scrolls);
        self.scrolls += 1;
    }
}

/// Goes into every widget, because the root need not be the outermost one, and keeps track of what is
/// inside the root. The other windows are passed through too, and nothing in them counts.
fn enter<O: Operation<()>>(
    operation: &mut O,
    place: fn(&mut O) -> &mut Place,
    operate: &mut dyn FnMut(&mut dyn Operation<()>),
) {
    let here = place(operation);
    let (inside, scroll) = (here.inside, here.scroll);
    here.inside |= std::mem::take(&mut here.at_root);
    here.scroll = here.met_scroll.take().or(scroll);
    operate(operation);
    let here = place(operation);
    here.inside = inside;
    here.scroll = scroll;
}

struct Stop {
    focused: bool,
    bounds: Rectangle,
    scroll: Option<usize>,
}

struct Scrolled {
    bounds: Rectangle,
    offset: f32,
}

/// Looks at all controls and decides which is next.
struct Find {
    place: Place,
    direction: Direction,
    stops: Vec<Stop>,
    scrolls: Vec<Scrolled>,
}

impl Find {
    fn target(&self) -> Option<usize> {
        let last = self.stops.len().checked_sub(1)?;
        let focused = self.stops.iter().position(|stop| stop.focused);
        Some(match (self.direction, focused) {
            (Direction::Next, None) => 0,
            (Direction::Next, Some(at)) if at == last => 0,
            (Direction::Next, Some(at)) => at + 1,
            (Direction::Previous, None | Some(0)) => last,
            (Direction::Previous, Some(at)) => at - 1,
        })
    }

    /// How far its scrollable has to move for the whole control to be seen.
    fn scroll_to(&self, stop: &Stop) -> Option<(usize, f32)> {
        let index = stop.scroll?;
        let Scrolled { bounds, offset } = self.scrolls.get(index)?;
        let top = stop.bounds.y - offset - SCROLL_MARGIN;
        let bottom = stop.bounds.y + stop.bounds.height - offset + SCROLL_MARGIN;
        let (first, last) = (bounds.y, bounds.y + bounds.height);
        let by = if top < first {
            top - first
        } else if bottom > last {
            bottom - last
        } else {
            return None;
        };
        Some((index, by))
    }
}

impl Operation<()> for Find {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<()>)) {
        enter(self, |find| &mut find.place, operate);
    }

    fn container(&mut self, id: Option<&Id>, _bounds: Rectangle) {
        self.place.meet_container(id);
    }

    fn scrollable(
        &mut self,
        _id: Option<&Id>,
        bounds: Rectangle,
        _content_bounds: Rectangle,
        translation: Vector,
        _state: &mut dyn Scrollable,
    ) {
        if !self.place.inside {
            return;
        }
        self.place.meet_scrollable();
        self.scrolls.push(Scrolled {
            bounds,
            offset: translation.y,
        });
    }

    fn focusable(&mut self, _id: Option<&Id>, bounds: Rectangle, state: &mut dyn Focusable) {
        if !self.place.inside {
            return;
        }
        self.stops.push(Stop {
            focused: state.is_focused(),
            bounds,
            scroll: self.place.scroll,
        });
    }

    fn finish(&self) -> Outcome<()> {
        let Some(target) = self.target() else {
            return Outcome::None;
        };
        Outcome::Chain(Box::new(Focus {
            place: Place::at(self.place.root.clone()),
            target,
            met: 0,
            scroll: self.scroll_to(&self.stops[target]),
        }))
    }
}

/// Gives the focus to one control and takes it from all others.
struct Focus {
    place: Place,
    target: usize,
    met: usize,
    scroll: Option<(usize, f32)>,
}

impl Operation<()> for Focus {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<()>)) {
        enter(self, |focus| &mut focus.place, operate);
    }

    fn container(&mut self, id: Option<&Id>, _bounds: Rectangle) {
        self.place.meet_container(id);
    }

    fn scrollable(
        &mut self,
        _id: Option<&Id>,
        bounds: Rectangle,
        content_bounds: Rectangle,
        _translation: Vector,
        state: &mut dyn Scrollable,
    ) {
        if !self.place.inside {
            return;
        }
        if let Some((index, y)) = self.scroll
            && index == self.place.scrolls
        {
            state.scroll_by(AbsoluteOffset { x: 0.0, y }, bounds, content_bounds);
        }
        self.place.meet_scrollable();
    }

    fn focusable(&mut self, _id: Option<&Id>, _bounds: Rectangle, state: &mut dyn Focusable) {
        if !self.place.inside {
            return;
        }
        if self.met == self.target {
            state.focus();
        } else {
            state.unfocus();
        }
        self.met += 1;
    }

    fn finish(&self) -> Outcome<()> {
        Outcome::Chain(Box::new(SelectText {
            place: Place::at(self.place.root.clone()),
            target: self.target,
            met: 0,
        }))
    }
}

/// Selects the text of the field that got the focus. On its own, because the focus puts the text
/// cursor at the end.
struct SelectText {
    place: Place,
    target: usize,
    met: usize,
}

impl Operation<()> for SelectText {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<()>)) {
        enter(self, |select| &mut select.place, operate);
    }

    fn container(&mut self, id: Option<&Id>, _bounds: Rectangle) {
        self.place.meet_container(id);
    }

    fn text_input(&mut self, _id: Option<&Id>, _bounds: Rectangle, state: &mut dyn TextInput) {
        if !self.place.inside {
            return;
        }
        // A field reports its text just before its focus.
        if self.met == self.target {
            state.select_all();
        }
    }

    fn focusable(&mut self, _id: Option<&Id>, _bounds: Rectangle, _state: &mut dyn Focusable) {
        if !self.place.inside {
            return;
        }
        self.met += 1;
    }
}

struct ScrollBy {
    place: Place,
    scroll: Scroll,
}

impl Operation<()> for ScrollBy {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<()>)) {
        enter(self, |scroll| &mut scroll.place, operate);
    }

    fn container(&mut self, id: Option<&Id>, _bounds: Rectangle) {
        self.place.meet_container(id);
    }

    fn scrollable(
        &mut self,
        _id: Option<&Id>,
        bounds: Rectangle,
        content_bounds: Rectangle,
        _translation: Vector,
        state: &mut dyn Scrollable,
    ) {
        if !self.place.inside {
            return;
        }
        let page = bounds.height * PAGE_SHARE;
        let y = match self.scroll {
            Scroll::LineUp => -LINE_HEIGHT,
            Scroll::LineDown => LINE_HEIGHT,
            Scroll::PageUp => -page,
            Scroll::PageDown => page,
            Scroll::Top => -content_bounds.height,
            Scroll::Bottom => content_bounds.height,
        };
        state.scroll_by(AbsoluteOffset { x: 0.0, y }, bounds, content_bounds);
    }
}
