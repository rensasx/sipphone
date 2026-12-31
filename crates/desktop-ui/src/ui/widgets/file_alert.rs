//! Persistent alert listing user data files that could not be read and are protected from saving.

use iced::widget::{Space, container, text};
use iced::{Border, Color, Element, Length};

use crate::screen::{ScreenAction, ViewState};
use crate::ui::i18n;
use crate::ui::theme::Palette;
use app_core::StoredFile;

pub fn view<'a>(state: ViewState<'a>, p: Palette) -> Element<'a, ScreenAction> {
    if state.app.unreadable_files.is_empty() {
        return Space::new().height(0).into();
    }
    let files: Vec<&str> = state
        .app
        .unreadable_files
        .iter()
        .copied()
        .map(StoredFile::file_name)
        .collect();
    let message = i18n::strings(state.app.language)
        .files_unreadable
        .replace("{files}", &files.join(", "))
        .replace("{app}", i18n::APP_NAME);

    banner(message, p)
}

/// The red strip of an alert that stays in the phone window.
fn banner<'a>(message: impl text::IntoFragment<'a>, p: Palette) -> Element<'a, ScreenAction> {
    container(
        container(text(message).size(11).color(p.danger_text))
            .width(Length::Fill)
            .padding([8, 12])
            .style(move |_| container::Style {
                background: Some(
                    Color {
                        a: 0.12,
                        ..p.danger
                    }
                    .into(),
                ),
                border: Border {
                    color: p.danger,
                    width: 1.0,
                    radius: 10.0.into(),
                },
                ..Default::default()
            }),
    )
    .padding([4, 14])
    .into()
}
