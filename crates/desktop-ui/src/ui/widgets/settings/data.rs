//! Settings → Data: the backup file and how long the call history is kept.

use iced::widget::{row, text_input};
use iced::{Alignment, Element};

use super::rows::{self, Choice, Label};
use crate::screen::{ScreenAction, ViewState};
use crate::ui::i18n::Strings;
use crate::ui::keys;
use crate::ui::theme::{self, Palette};
use app_core::{AppAction, HistoryRetention};

const DAYS_WIDTH: f32 = 74.0;

pub(super) fn data_section<'a>(
    state: ViewState<'a>,
    p: Palette,
    s: &'static Strings,
) -> Vec<Element<'a, ScreenAction>> {
    vec![backup(state, p, s), history(state, p, s)]
}

/// One choice of parts, for the export and for the import.
fn backup<'a>(state: ViewState<'a>, p: Palette, s: &'static Strings) -> Element<'a, ScreenAction> {
    let chosen = &state.screen.backup_sel;
    let part =
        |name, on, action: Option<ScreenAction>| rows::switch(p, Label::new(p, name), on, action);
    rows::group(
        p,
        s.section_backup,
        vec![
            part(
                s.backup_scope_settings,
                chosen.settings,
                Some(ScreenAction::ToggleBackupSettings),
            ),
            part(
                s.backup_scope_lines,
                chosen.sip_lines,
                Some(ScreenAction::ToggleBackupLines),
            ),
            part(
                s.backup_scope_passwords,
                chosen.sip_lines && chosen.passwords,
                // Passwords go with their lines only.
                chosen
                    .sip_lines
                    .then_some(ScreenAction::ToggleBackupPasswords),
            ),
            part(
                s.backup_scope_contacts,
                chosen.contacts,
                Some(ScreenAction::ToggleBackupContacts),
            ),
            rows::row_of(
                Label::new(p, s.backup_export),
                rows::tile(p, s.btn_export, ScreenAction::ExportSettings),
            ),
            import(state, p, s),
        ],
    )
}

/// The import, or the question about what the chosen file would change.
fn import<'a>(state: ViewState<'a>, p: Palette, s: &'static Strings) -> Element<'a, ScreenAction> {
    let Some(pending) = &state.screen.pending_import else {
        return rows::row_of(
            Label::new(p, s.backup_import),
            rows::tile(p, s.btn_import, ScreenAction::ImportSettings),
        );
    };
    let risks = state.app.import_risks(&pending.bundle, pending.selection);
    let changes = [
        risks.auto_answer.then_some(s.import_auto_answer),
        risks.certificates.then_some(s.import_certificates),
    ];
    let changes: Vec<&str> = changes.into_iter().flatten().collect();
    rows::row_of(
        Label::new(p, s.import_question).colored_note(changes.join(" "), p.warning_text),
        row![
            rows::danger_tile(p, s.btn_import, Some(ScreenAction::ConfirmImport)),
            rows::tile(p, s.btn_cancel, ScreenAction::CancelImport),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
}

/// Disabled while provisioning manages it.
fn history<'a>(state: ViewState<'a>, p: Palette, s: &'static Strings) -> Element<'a, ScreenAction> {
    let enabled = state.app.show_retention_settings;
    let periods = HistoryRetention::ALL.map(|period| {
        let name = match period {
            HistoryRetention::Days7 => s.retention_7d,
            HistoryRetention::Days30 => s.retention_30d,
            HistoryRetention::Days90 => s.retention_90d,
            HistoryRetention::Days365 => s.retention_365d,
            HistoryRetention::Forever => s.retention_forever,
        };
        Choice::new(period, name)
    });
    let stored = format!(
        "{} {} · {:.1} KB",
        state.app.calls_db_stats.total_calls,
        s.data_db_stats_label,
        state.app.calls_db_stats.db_size_bytes as f64 / 1024.0
    );
    let name = |name| {
        let label = Label::new(p, name);
        if enabled {
            label
        } else {
            label.color(p.text_muted)
        }
    };
    rows::group(
        p,
        s.section_history,
        vec![
            rows::row_of(
                name(s.data_retention_title),
                rows::segments(p, state.app.history_retention, periods, |period| {
                    enabled.then_some(ScreenAction::App(AppAction::SetHistoryRetention(period)))
                }),
            ),
            rows::row_of(name(s.data_older_than_days), prune(state, enabled, p, s)),
            rows::row_of(
                name(s.data_clear_all).note(p, stored),
                rows::danger_tile(
                    p,
                    s.btn_clear_all_calls,
                    enabled.then_some(ScreenAction::App(AppAction::ClearHistory)),
                ),
            ),
        ],
    )
}

fn prune<'a>(
    state: ViewState<'a>,
    enabled: bool,
    p: Palette,
    s: &'static Strings,
) -> Element<'a, ScreenAction> {
    let typed = &state.screen.prune_days_input;
    let usable = enabled && typed.parse::<u64>().is_ok_and(|days| days > 0);
    let days = text_input("30", typed)
        .on_input_maybe(enabled.then_some(ScreenAction::UpdatePruneDaysInput))
        .padding([7, 10])
        .size(13)
        .width(DAYS_WIDTH)
        .style(theme::input_style(p));
    row![
        keys::field(days, enabled),
        rows::danger_tile(
            p,
            s.btn_prune_calls,
            usable.then_some(ScreenAction::PruneOldCallsNow)
        ),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .into()
}
