use super::super::tests::test_shell;
use super::*;
use iced::advanced::clipboard;
use iced::advanced::widget::operation::{Focusable, Outcome};
use iced::advanced::widget::{Id, Operation};
use iced::{Event, Rectangle, Renderer, Size, mouse};
use iced_test::runtime::{UserInterface, user_interface::Cache};

fn press(shell: &mut Shell, key: Named, modifiers: Modifiers) {
    let _ = shell.handle_key_event(keyboard::Event::KeyPressed {
        key: Key::Named(key),
        modified_key: Key::Named(key),
        physical_key: keyboard::key::Physical::Unidentified(
            keyboard::key::NativeCode::Unidentified,
        ),
        location: keyboard::Location::Standard,
        modifiers,
        text: None,
        repeat: false,
    });
}

fn shell_in_settings() -> Shell {
    let mut shell = test_shell();
    let _ = shell.dispatch_screen(ScreenAction::OpenSettings);
    let id = window::Id::unique();
    shell.settings_id = Some(id);
    shell.focused_window = Some(id);
    shell
}

#[test]
fn enter_saves_a_finished_line_and_only_that() {
    let mut shell = shell_in_settings();
    let _ = shell.dispatch_screen(ScreenAction::OpenNewLineModal);
    let before = shell.core.state().lines.len();
    let _ = shell.dispatch_screen(ScreenAction::UpdateDraftPort(String::from("0")));
    press(&mut shell, Named::Enter, Modifiers::empty());
    assert!(
        shell.screen.line_editor_shown(),
        "an unfinished line stays open"
    );
    assert_eq!(shell.core.state().lines.len(), before);

    let _ = shell.dispatch_screen(ScreenAction::UpdateDraftPort(String::from("5070")));
    for update in [
        ScreenAction::UpdateDraftExtension,
        ScreenAction::UpdateDraftDomain,
    ] {
        let _ = shell.dispatch_screen(update(String::from("200")));
    }
    press(&mut shell, Named::Enter, Modifiers::empty());
    assert!(!shell.screen.line_editor_shown());
    assert_eq!(shell.core.state().lines.len(), before + 1);
}

#[test]
fn control_tab_goes_round_the_sections() {
    let mut shell = shell_in_settings();
    assert_eq!(shell.screen.settings_tab, SettingsTab::FIRST);
    press(&mut shell, Named::Tab, Modifiers::CTRL | Modifiers::SHIFT);
    assert_eq!(shell.screen.settings_tab, SettingsTab::LAST);
    press(&mut shell, Named::Tab, Modifiers::CTRL);
    assert_eq!(shell.screen.settings_tab, SettingsTab::FIRST);
}

/// Counts what has the focus.
struct FocusedCount(usize);

impl Operation<()> for FocusedCount {
    fn traverse(&mut self, operate: &mut dyn FnMut(&mut dyn Operation<()>)) {
        operate(self);
    }

    fn focusable(&mut self, _id: Option<&Id>, _bounds: Rectangle, state: &mut dyn Focusable) {
        self.0 += usize::from(state.is_focused());
    }
}

/// The windows as the app really draws them, not only the controls.
#[test]
fn tab_works_in_the_windows_of_the_app_and_no_control_keeps_it() {
    let mut shell = shell_in_settings();
    let _ = shell.dispatch_screen(ScreenAction::OpenNewLineModal);
    let mut renderer = crate::ui::keys::headless_renderer();
    for id in [shell.main_id, shell.settings_id.unwrap()] {
        let size = Size::new(860.0, 780.0);
        let mut ui = UserInterface::build(shell.view(id), size, Cache::new(), &mut renderer);
        for _ in 0..8 {
            let tab = iced_test::simulator::press_key(Named::Tab, Some("\t".into()));
            assert!(
                ignores(&mut ui, tab, &mut renderer),
                "a control has kept Tab"
            );
            let mut next = Some(crate::ui::keys::next_control(id));
            while let Some(mut operation) = next.take() {
                ui.operate(&renderer, operation.as_mut());
                if let Outcome::Chain(chained) = operation.finish() {
                    next = Some(chained);
                }
            }
            let mut focused = FocusedCount(0);
            ui.operate(&renderer, &mut focused);
            assert_eq!(focused.0, 1);
        }
    }
}

fn ignores(
    ui: &mut UserInterface<'_, ShellMessage, iced::Theme, Renderer>,
    event: Event,
    renderer: &mut Renderer,
) -> bool {
    let cursor = mouse::Cursor::Unavailable;
    let (_, statuses) = ui.update(
        &[event],
        cursor,
        renderer,
        &mut clipboard::Null,
        &mut Vec::new(),
    );
    statuses[0] == iced::event::Status::Ignored
}
