//! Integration test for MMS-031 (`history clear`).
mod common;

use common::{app_data, install_fake, run_mms, sign_in_codex};
use mms_storage::Store;

#[test]
fn history_clear_requires_confirmation_and_keeps_saved_schedule() {
    let home = tempfile::tempdir().unwrap();
    let cli = install_fake(home.path(), "codex");
    sign_in_codex(&cli, "someone@example.com", 42);

    let connect = run_mms(home.path(), &["connect", "codex"]);
    assert!(
        connect.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&connect.stderr)
    );

    let saved = run_mms(
        home.path(),
        &[
            "schedule",
            "set",
            "codex",
            "--start",
            "09:00",
            "--end",
            "18:00",
            "--zone",
            "UTC",
            "--days",
            "mon-fri",
            "--active-minutes",
            "180",
        ],
    );
    assert!(
        saved.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&saved.stderr)
    );

    let store = Store::open(&app_data(home.path())).unwrap();
    let plans_before = store.plans().unwrap();
    assert_eq!(plans_before.len(), 1);
    let pool = plans_before[0].pool;
    let readings_before = store.recent(pool, 10).unwrap();
    assert!(!readings_before.is_empty(), "connect recorded no readings");
    drop(store);

    // Without a terminal and without `--yes`, `history clear` must refuse and delete nothing.
    let refused = run_mms(home.path(), &["history", "clear"]);
    assert!(
        !refused.status.success(),
        "expected refusal, stdout: {}",
        String::from_utf8_lossy(&refused.stdout)
    );
    let store = Store::open(&app_data(home.path())).unwrap();
    assert_eq!(store.recent(pool, 10).unwrap().len(), readings_before.len());
    assert_eq!(store.plans().unwrap().len(), 1);
    drop(store);

    // With `--yes`, readings are deleted and the saved schedule stays.
    let cleared = run_mms(home.path(), &["history", "clear", "--yes"]);
    assert!(
        cleared.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&cleared.stderr)
    );
    let store = Store::open(&app_data(home.path())).unwrap();
    assert!(
        store.recent(pool, 10).unwrap().is_empty(),
        "history clear --yes left readings behind"
    );
    let plans_after = store.plans().unwrap();
    assert_eq!(plans_after.len(), 1);
    assert_eq!(plans_after[0].pool, pool);
    assert_eq!(plans_after[0].schedule.start_minute, 9 * 60);
    assert_eq!(plans_after[0].schedule.end_minute, 18 * 60);
}
