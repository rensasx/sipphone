//! The statistics windows: one per call, following `AppState::statistics_calls`.

use iced::{Point, Size, Task, window};

use super::hiding::AppWindows;
use super::windows::native_window_settings;
use super::{CONSOLE_WIDTH, Shell, ShellMessage, WINDOW_GAP_PX};
use crate::ui::widgets::{WINDOW_HEIGHT, statistics::WINDOW_WIDTH};

const CASCADE_STEP: f32 = 28.0;

impl Shell {
    /// Makes the windows and the engine follow the state after an action.
    pub(super) fn sync_statistics(&mut self) -> Task<ShellMessage> {
        // Put away with the other windows, they come back with them.
        let shown = self.windows == AppWindows::Shown;
        let state = self.core.state();
        let mut tasks: Vec<Task<ShellMessage>> = self
            .statistics_windows
            .extract_if(|call_id, _| !shown || !state.has_statistics_window(*call_id))
            .map(|(_, id)| window::close(id))
            .collect();
        if self.calls_without_window().next().is_some() {
            tasks.push(window::position(self.main_id).map(ShellMessage::OpenStatisticsBeside));
        }
        Task::batch(tasks)
    }

    fn calls_without_window(&self) -> impl Iterator<Item = u64> {
        self.core
            .state()
            .statistics_calls()
            .filter(|_| self.windows == AppWindows::Shown)
            .filter(|call_id| !self.statistics_windows.contains_key(call_id))
    }

    /// The call whose statistics this window shows.
    pub(super) fn statistics_call(&self, id: window::Id) -> Option<u64> {
        self.statistics_windows
            .iter()
            .find_map(|(call_id, window)| (*window == id).then_some(*call_id))
    }

    /// Where a window this wide covers neither the main one nor the console: on the left, or on the right
    /// of both. `None` when the screen has no room for that.
    pub(super) fn place_beside(&self, main: Point, width: f32) -> Option<Point> {
        let left = main.x - WINDOW_GAP_PX - width;
        if left >= 0.0 {
            return Some(Point::new(left, main.y));
        }
        let mut right = main.x + self.main_width + WINDOW_GAP_PX;
        if self.blf_id.is_some() {
            right += CONSOLE_WIDTH + WINDOW_GAP_PX;
        }
        let fits = right + width <= self.monitor_size?.width;
        fits.then(|| Point::new(right, main.y))
    }

    /// Opens the windows that are missing, beside the main one when they fit there.
    pub(super) fn open_statistics_windows(&mut self, main: Option<Point>) -> Task<ShellMessage> {
        let beside = main.and_then(|main| self.place_beside(main, WINDOW_WIDTH));
        let missing: Vec<u64> = self.calls_without_window().collect();
        let mut tasks = Vec::new();
        for call_id in missing {
            // Each further window a step lower and to the right, so that none hides another.
            let step = CASCADE_STEP * self.statistics_windows.len() as f32;
            let position = beside
                .map(|place| Point::new(place.x + step, place.y + step))
                .map_or(window::Position::Default, window::Position::Specific);
            let size = Size::new(WINDOW_WIDTH, WINDOW_HEIGHT);
            let on_top = self.core.state().always_on_top;
            let settings = native_window_settings(size, position, on_top);
            let (id, open_task) = window::open(settings);
            self.statistics_windows.insert(call_id, id);
            tasks.push(open_task.discard());
        }
        Task::batch(tasks)
    }

    /// The call whose statistics window has the keyboard.
    pub(super) fn focused_statistics_call(&self) -> Option<u64> {
        self.statistics_call(self.focused_window?)
    }
}
