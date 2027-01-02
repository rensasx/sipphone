//! Settings → Data: the backup file and how long the call history is kept.

use iced::widget::{row, text_input};
use iced::{Alignment, Element};

use super::rows::{self, Choice, Label};
use crate::screen::{HistoryDelete, ScreenAction, ViewState};
use crate::ui::i18n::Strings;
use crate::ui::keys;
use crate::ui::theme::{self, Palette};
use crate::ui::widgets::confirm;
use app_core::HistoryRetention;

const DAYS_WIDTH: f32 = 74.0;

pub(super) fn data_section<'a>(
    state: ViewState<'a>,
    p: Palette,
    s: &'static Strings,
) -> Vec<Element<'a, ScreenAction>> {
    vec![backup(state, p, s), history(state, p, s)]
}

/// One choice of parts, for the export and for the import; passwords are a choice of the export.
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
            theme::with_tooltip(
                p,
                part(
                    s.backup_scope_passwords,
                    chosen.sip_lines && chosen.passwords,
                    // Passwords go with their lines only.
                    chosen
                        .sip_lines
                        .then_some(ScreenAction::ToggleBackupPasswords),
                ),
                s.backup_passwords_tip,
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
    // Both periods are named, so that the reason for the deletion is seen.
    let older = risks.shorter_retention.map(|new| {
        let days = new.days().unwrap_or_default().to_string();
        (s.delete.by_import)
            .replace("{new}", period_name(new, s))
            .replace("{now}", period_name(state.app.history_retention, s))
            .replace("{days}", &days)
    });
    let changes = [
        risks.auto_answer.then_some(s.import_auto_answer),
        risks.certificates.then_some(s.import_certificates),
        older.as_deref(),
    ];
    let changes: Vec<&str> = changes.into_iter().flatten().collect();
    rows::row_of(
        Label::new(p, s.import_question).colored_note(changes.join(" "), p.warning_text),
        confirm::answers(
            p,
            s,
            ScreenAction::ConfirmImport,
            ScreenAction::CancelImport,
        ),
    )
}

/// The question about a deletion, in the place of the row that asked for it.
fn question<'a>(
    p: Palette,
    s: &'static Strings,
    delete: HistoryDelete,
) -> Element<'a, ScreenAction> {
    let label = Label::new(p, confirm::history_question(delete, s))
        .colored_note(s.delete.is_final, p.warning_text);
    let yes = ScreenAction::ConfirmHistoryDelete;
    let answers = confirm::answers(p, s, yes, ScreenAction::CancelHistoryDelete);
    rows::row_of(label, answers)
}

fn period_name(period: HistoryRetention, s: &'static Strings) -> &'static str {
    match period {
        HistoryRetention::Days7 => s.retention_7d,
        HistoryRetention::Days30 => s.retention_30d,
        HistoryRetention::Days90 => s.retention_90d,
        HistoryRetention::Days365 => s.retention_365d,
        HistoryRetention::Forever => s.retention_forever,
    }
}

/// Disabled while provisioning manages it.
fn history<'a>(state: ViewState<'a>, p: Palette, s: &'static Strings) -> Element<'a, ScreenAction> {
    let enabled = !state.app.lock_retention_settings;
    let periods = HistoryRetention::ALL.map(|period| Choice::new(period, period_name(period, s)));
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
    let mut list = vec![
        rows::row_of(
            name(s.data_retention_title),
            rows::segments(p, state.app.history_retention, periods, |period| {
                let keep = HistoryDelete::Keep(period);
                enabled.then_some(ScreenAction::AskHistoryDelete(keep))
            }),
        ),
        rows::row_of(name(s.data_older_than_days), prune(state, enabled, p, s)),
        rows::row_of(
            name(s.data_clear_all).note(p, stored),
            rows::danger_tile(
                p,
                s.btn_clear_all_calls,
                enabled.then_some(ScreenAction::AskHistoryDelete(HistoryDelete::All)),
            ),
        ),
    ];
    if let Some(delete) = state.screen.pending_delete {
        let asked_by = match delete {
            HistoryDelete::Keep(_) => 0,
            HistoryDelete::OlderThan(_) => 1,
            HistoryDelete::All => 2,
        };
        list[asked_by] = question(p, s, delete);
    }
    rows::group(p, s.section_history, list)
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
