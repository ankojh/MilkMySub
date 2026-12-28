use crate::app;

use super::*;
use crate::live::schedule_form::{FormField, ScheduleEditor};
use mms_dispatch::{Current, Form, Refused, Subscription, Use};
use mms_domain::{Field, ProviderId, Snapshot};

fn sample_snapshot() -> Snapshot {
    let snapshots: serde_json::Value =
        serde_json::from_str(include_str!("../../../../fixtures/snapshots-v1.json"))
            .expect("fixtures");
    serde_json::from_value(snapshots["multi_pool"].clone()).expect("snapshot")
}

fn sample_subscription(revision: u32) -> Subscription {
    let pool = sample_snapshot().confirmed_pool(0).expect("pool");
    Subscription {
        pool,
        uses: vec![Use {
            provider: ProviderId::Codex,
            label: Field::Known("work@example.com".to_owned()),
            plan: Field::Known("Plus".to_owned()),
            seen: true,
            locked: None,
        }],
        model_groups: Vec::new(),
        form: Form {
            provider: ProviderId::Codex,
            zone: "UTC".to_owned(),
            weekdays: [true, true, true, true, true, false, false],
            start: "09:00".to_owned(),
            end: "18:00".to_owned(),
            breaks: Vec::new(),
            days_off: Vec::new(),
            request: None,
            active_minutes: "120".to_owned(),
            reserve: "10".to_owned(),
            message: "hi".to_owned(),
            reminder: false,
        },
        saved: Some(Current {
            revision,
            enabled: false,
            complete: true,
            outdated: false,
            skipped: None,
            next: None,
            reminder: None,
            obstacles: Vec::new(),
            preview: None,
        }),
    }
}

#[test]
fn letters_in_text_field_enter_text_and_do_nothing_else() {
    let sub = sample_subscription(1);
    let mut data = empty_data();
    data.schedule_view.subscriptions.push(sub.clone());

    let mut ui = UiState::default();
    ui.tab = Tab::Schedule;
    let mut editor = ScheduleEditor::from_subscription(&sub);
    editor.focus = FormField::Message;
    ui.schedule.editor = Some(editor);

    let mut commands = Vec::new();
    let mut note = None;
    let mut dirty = false;

    for ch in [' ', 'q', 'p', 'r', 'd', '1', '?'] {
        let quit = handle_key_event(
            KeyEvent::new(KeyCode::Char(ch), KeyModifiers::NONE),
            &data,
            &mut ui,
            &mut commands,
            &mut note,
            &mut dirty,
        );
        assert!(!quit, "typing `{ch}` in a text field must not quit");
    }

    assert!(
        commands.is_empty(),
        "typing letters in a text field must not emit pause/refresh/dismiss commands"
    );
    assert!(
        !ui.show_help,
        "typing `?` in a text field must not open help"
    );
    assert_eq!(
        ui.tab,
        Tab::Schedule,
        "typing `1` in a text field must not switch tabs"
    );
    let editor = ui.schedule.editor.as_ref().expect("editor stays open");
    assert_eq!(editor.message.value(), "hi qprd1?");
}

#[test]
fn edit_on_old_revision_is_refused_and_keeps_what_was_typed() {
    let dir = tempfile::tempdir().expect("home");
    let (runtime, _) = app::build_runtime(dir.path(), |_| {}).expect("runtime");
    app::with_ledger(&runtime.ledger, |store| store.record(&sample_snapshot())).expect("record");
    let sub = sample_subscription(0);
    let mut editor = ScheduleEditor::from_subscription(&sub);
    assert_eq!(editor.base_revision, 0);
    runtime
        .schedules
        .save(sub.pool, 0, &sub.form)
        .expect("another edit");

    // User edits several fields while another copy updates the schedule.
    editor.start.set("08:30");
    editor.message.set("custom typed text");
    editor.reminder = true;

    editor.focus = FormField::Save;
    let action = editor.handle_key(
        KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE),
        Some(&sub),
    );
    let (req_id, result) = match action {
        schedule_form::EditorAction::Send(EngineCommand::SaveSchedule {
            base_revision,
            request_id,
            pool,
            form,
        }) => {
            assert_eq!(base_revision, 0);
            (
                request_id,
                runtime.schedules.save(pool, base_revision, &form),
            )
        }
        _ => panic!("expected SaveSchedule command"),
    };

    assert_eq!(result, Err(Refused::Outdated));
    let closed = editor.apply_save_result(sub.pool, req_id, result);
    assert!(closed.is_none(), "conflict must keep the editor open");
    assert!(editor.conflict, "conflict state must be shown");
    assert_eq!(editor.start.value(), "08:30");
    assert_eq!(editor.message.value(), "custom typed text");
    assert!(editor.reminder);
}
