//! Native window configuration, icon rendering, and main phone view composition.

use iced::widget::{Space, column, container, stack};
use iced::{Element, Length, Point, Size, window};

use super::PHONE_WIDTH;
use crate::backend::render_app_icon_rgba;
use crate::screen::{NavTab, SETTINGS_WINDOW, ScreenAction, ViewState};
use crate::ui::theme::Palette;
use crate::ui::widgets;
use crate::ui::widgets::WINDOW_HEIGHT;
use app_core::CallState;

/// A window of the app. `on_top` is the "Always on Top" setting: every window follows it.
pub(super) fn native_window_settings(
    size: Size,
    position: window::Position,
    on_top: bool,
) -> window::Settings {
    window::Settings {
        level: level_of(on_top),
        size,
        position,
        resizable: false,
        closeable: true,
        minimizable: true,
        decorations: true,
        transparent: true,
        blur: true,
        exit_on_close_request: false,
        icon: app_window_icon(),
        #[cfg(target_os = "macos")]
        platform_specific: window::settings::PlatformSpecific {
            title_hidden: true,
            titlebar_transparent: true,
            fullsize_content_view: true,
        },
        ..Default::default()
    }
}

pub(super) fn level_of(on_top: bool) -> window::Level {
    if on_top {
        window::Level::AlwaysOnTop
    } else {
        window::Level::Normal
    }
}

pub(super) fn is_mode_dark(mode: iced::theme::Mode) -> bool {
    !matches!(mode, iced::theme::Mode::Light)
}

pub(super) fn app_window_icon() -> Option<window::Icon> {
    const SIZE: u32 = 64;
    let rgba = render_app_icon_rgba(SIZE);
    window::icon::from_rgba(rgba, SIZE, SIZE).ok()
}

pub(super) fn phone_view<'a>(
    state: ViewState<'a>,
    p: Palette,
    console_open: bool,
    context_menu_pos: Point,
) -> Element<'a, ScreenAction> {
    let body: Element<'a, ScreenAction> = match state.screen.nav {
        _ if state.screen.settings_open && !SETTINGS_WINDOW => {
            widgets::settings::embedded_view(state, p)
        }
        NavTab::Phone => {
            if matches!(state.app.call_state, CallState::Idle) {
                widgets::dialer::view(state, p)
            } else {
                widgets::in_call::view(state, p)
            }
        }
        NavTab::Contacts => widgets::console::body_view(state, p),
        NavTab::History => widgets::history::view(state, p),
        NavTab::Parking => widgets::parking::view(state, p),
    };

    let base = column![
        container(widgets::top_bar::view(state, p)).padding([12, 16]),
        widgets::file_alert::view(state, p),
        container(body)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding([4, 14]),
        widgets::bottom_dock::view(state, p, console_open),
    ]
    .width(Length::Fill)
    .height(Length::Fill);

    let overlay: Element<'a, ScreenAction> = if state.screen.dial_context_menu {
        widgets::dialer::context_menu_popover(
            state,
            p,
            context_menu_pos,
            PHONE_WIDTH,
            WINDOW_HEIGHT,
        )
    } else if state.screen.app_menu_open && widgets::app_menu::is_enabled() {
        widgets::app_menu::popover(state, p)
    } else if state.screen.line_menu_open {
        widgets::top_bar::line_menu_popover(state, p)
    } else if state.screen.status_menu_open {
        widgets::user_status::popover(state, p)
    } else {
        Space::new().width(0).height(0).into()
    };

    // A click anywhere outside an open dropdown closes it.
    let dropdown_open = state.screen.line_menu_open
        || state.screen.status_menu_open
        || (state.screen.app_menu_open && widgets::app_menu::is_enabled());
    let backdrop: Element<'a, ScreenAction> = if dropdown_open && !state.screen.dial_context_menu {
        iced::widget::mouse_area(Space::new().width(Length::Fill).height(Length::Fill))
            .on_press(ScreenAction::DismissMenus)
            .into()
    } else {
        Space::new().width(0).height(0).into()
    };

    stack![base, backdrop, overlay]
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}
