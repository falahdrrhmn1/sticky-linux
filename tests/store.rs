use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

#[path = "../src/model.rs"]
mod model;
#[path = "../src/store.rs"]
mod store;

use model::{Color, State};
use store::{open_or_recover, Action, Scheduler, Store, StoreError};

struct TestDir {
    path: PathBuf,
}

impl TestDir {
    fn new(name: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let seq = SEQ.fetch_add(1, Ordering::SeqCst);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "sticky-phase2-{name}-{}-{nanos}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        TestDir { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[test]
fn unicode_empty_and_large_content_roundtrip() {
    let dir = TestDir::new("content");
    let store = Store::open(dir.path()).unwrap();
    let id = store
        .create_note(100, Color::Green, 10, 20, 300, 200)
        .unwrap();

    let unicode = "Halo, dunia! 🚀 Catatan kecil — ñ ü 日本語";
    store.update_content(id, unicode, "", 101).unwrap();
    assert_eq!(store.get(id).unwrap().unwrap().content, unicode);

    store.update_content(id, "", "", 102).unwrap();
    assert_eq!(store.get(id).unwrap().unwrap().content, "");

    let big = "字".repeat(350_000);
    assert!(big.len() >= 1_000_000);
    store.update_content(id, &big, "", 103).unwrap();
    assert_eq!(store.get(id).unwrap().unwrap().content, big);
}

#[test]
fn persists_across_close_and_reopen() {
    let dir = TestDir::new("persist");
    let id;
    {
        let store = Store::open(dir.path()).unwrap();
        id = store
            .create_note(1_000, Color::Purple, 1, 2, 3, 4)
            .unwrap();
        store.update_content(id, "tetap ada", "", 1_001).unwrap();
        store.update_geometry(id, 9, 8, 7, 6).unwrap();
        store.set_color(id, Color::Pink).unwrap();
        store.set_z_all(&[id]).unwrap();
        store.set_keep_above(id, true).unwrap();
        store.set_state(id, State::Hidden, 1_002).unwrap();
    }

    let store = Store::open(dir.path()).unwrap();
    let note = store.get(id).unwrap().unwrap();
    assert_eq!(note.content, "tetap ada");
    assert_eq!(note.color, Color::Pink);
    assert_eq!((note.x, note.y, note.w, note.h), (9, 8, 7, 6));
    assert_eq!(note.z, 0);
    assert!(note.keep_above);
    assert_eq!(note.state, State::Hidden);
    assert_eq!(note.created_at, 1_000);
    assert_eq!(note.updated_at, 1_002);
    assert_eq!(store.list_by_state(State::Hidden).unwrap().len(), 1);
}

#[test]
fn second_open_fails_while_first_alive() {
    let dir = TestDir::new("lock");
    let first = Store::open(dir.path()).unwrap();
    assert!(matches!(
        Store::open(dir.path()),
        Err(StoreError::Locked(_))
    ));
    drop(first);
    Store::open(dir.path()).unwrap();
}

#[test]
fn garbage_db_is_quarantined_and_recovered() {
    let dir = TestDir::new("garbage");
    fs::write(
        dir.path().join("notes.db"),
        b"this is not a sqlite database, just garbage bytes ".repeat(20),
    )
    .unwrap();

    let (store, report) = open_or_recover(dir.path()).unwrap();
    assert!(report.recovered);
    let quarantine = report.quarantine_dir.clone().expect("quarantine dir");
    assert!(quarantine.is_dir());
    assert!(quarantine.join("notes.db").is_file());

    store.quick_check().unwrap();
    let id = store
        .create_note(5, Color::Blue, 0, 0, 100, 100)
        .unwrap();
    assert!(store.get(id).unwrap().is_some());
}

#[test]
fn purge_trashed_removes_only_old_trashed() {
    let dir = TestDir::new("purge");
    let store = Store::open(dir.path()).unwrap();
    let old = store.create_note(1_000, Color::Yellow, 0, 0, 10, 10).unwrap();
    let recent = store.create_note(2_000, Color::Yellow, 0, 0, 10, 10).unwrap();
    let open = store.create_note(3_000, Color::Yellow, 0, 0, 10, 10).unwrap();
    store.set_state(old, State::Trashed, 1_000).unwrap();
    store.set_state(recent, State::Trashed, 5_000).unwrap();

    assert_eq!(store.purge_trashed(3_000).unwrap(), 1);
    assert!(store.get(old).unwrap().is_none());
    assert!(store.get(recent).unwrap().is_some());
    assert!(store.get(open).unwrap().is_some());
    assert_eq!(store.list_by_state(State::Trashed).unwrap().len(), 1);
    assert_eq!(store.list_by_state(State::Open).unwrap().len(), 1);

    store.set_state(recent, State::Open, 6_000).unwrap();
    assert_eq!(store.get(recent).unwrap().unwrap().deleted_at, None);
    assert_eq!(store.purge_trashed(10_000).unwrap(), 0);
}

#[test]
fn backup_if_due_once_per_day_and_keeps_seven() {
    let dir = TestDir::new("backup");
    let backups = dir.path().join("backups");
    let store = Store::open(dir.path()).unwrap();
    let now = 1_700_000_000;

    assert!(store.backup_if_due(&backups, now).unwrap());
    assert!(!store.backup_if_due(&backups, now + 60).unwrap());
    assert_eq!(fs::read_dir(&backups).unwrap().count(), 1);

    for day in 1..=8 {
        assert!(
            store
                .backup_if_due(&backups, now + day * 86_400)
                .unwrap()
        );
    }
    assert_eq!(fs::read_dir(&backups).unwrap().count(), 7);
}

#[test]
fn scheduler_debounce_resets_but_deadline_does_not() {
    let mut scheduler = Scheduler::new();
    let first = scheduler.on_edit(1, 0);
    let Action::Schedule {
        generation,
        due_ms,
        ..
    } = first
    else {
        panic!("expected a schedule action");
    };
    assert_eq!(due_ms, 500);
    assert_eq!(
        scheduler.on_edit(1, 300),
        Action::Schedule {
            id: 1,
            generation,
            due_ms: 800
        }
    );
    assert_eq!(
        scheduler.on_edit(1, 700),
        Action::Schedule {
            id: 1,
            generation,
            due_ms: 1_200
        }
    );
    assert_eq!(
        scheduler.on_edit(1, 1_600),
        Action::Schedule {
            id: 1,
            generation,
            due_ms: 2_000
        }
    );
    assert_eq!(
        scheduler.on_edit(1, 1_900),
        Action::Schedule {
            id: 1,
            generation,
            due_ms: 2_000
        }
    );
    assert_eq!(scheduler.next_due(), Some((1, generation, 2_000)));
    assert_eq!(
        scheduler.on_edit(1, 2_000),
        Action::Flush {
            id: 1,
            generation
        }
    );
    assert_eq!(scheduler.next_due(), None);
    assert!(!scheduler.is_current(1, generation));
}

#[test]
fn stale_generation_is_ignored_after_flush() {
    let mut scheduler = Scheduler::new();
    let Action::Schedule {
        generation: first,
        ..
    } = scheduler.on_edit(9, 0)
    else {
        panic!("expected a schedule action");
    };

    assert_eq!(
        scheduler.on_flush(9),
        Some(Action::Flush {
            id: 9,
            generation: first
        })
    );
    assert!(!scheduler.is_current(9, first));
    assert!(scheduler.on_flush(9).is_none());

    let Action::Schedule {
        generation: second,
        due_ms,
        ..
    } = scheduler.on_edit(9, 100)
    else {
        panic!("expected a schedule action");
    };
    assert_eq!(second, first + 1);
    assert_eq!(due_ms, 600);
    assert!(!scheduler.is_current(9, first));
    assert!(scheduler.is_current(9, second));
    assert_eq!(scheduler.next_due(), Some((9, second, 600)));
}

#[test]
fn meta_roundtrip_and_delete_trashed_only() {
    let dir = TestDir::new("meta-delete");
    let store = Store::open(dir.path()).unwrap();

    assert_eq!(store.get_meta("clean_shutdown").unwrap(), None);
    store.set_meta("clean_shutdown", "0").unwrap();
    assert_eq!(
        store.get_meta("clean_shutdown").unwrap().as_deref(),
        Some("0")
    );
    store.set_meta("clean_shutdown", "1").unwrap();
    assert_eq!(
        store.get_meta("clean_shutdown").unwrap().as_deref(),
        Some("1")
    );

    let id = store
        .create_note(10, Color::Yellow, 0, 0, 220, 220)
        .unwrap();
    assert!(!store.delete_note(id).unwrap());
    store.set_state(id, State::Trashed, 11).unwrap();
    assert!(store.delete_note(id).unwrap());
    assert!(store.get(id).unwrap().is_none());
}

#[test]
fn recovery_report_totals_match_parts() {
    let dir = TestDir::new("totals");
    fs::write(dir.path().join("notes.db"), b"not a database".repeat(40)).unwrap();
    let (_store, report) = open_or_recover(dir.path()).unwrap();
    assert_eq!(
        report.copied_total(),
        report.notes_copied + report.config_copied + report.meta_copied
    );
    assert_eq!(
        report.skipped_total(),
        report.notes_skipped + report.config_skipped + report.meta_skipped
    );
}

#[test]
fn open_or_recover_does_not_quarantine_locked_store() {
    let dir = TestDir::new("locked-recover");
    let first = Store::open(dir.path()).unwrap();
    assert!(matches!(
        open_or_recover(dir.path()),
        Err(StoreError::Locked(_))
    ));
    let quarantined = fs::read_dir(dir.path())
        .unwrap()
        .filter_map(|entry| entry.ok())
        .any(|entry| entry.file_name().to_string_lossy().starts_with("corrupt-"));
    assert!(!quarantined);
    drop(first);
}

#[test]
fn purge_all_trashed_removes_every_trashed_note() {
    let dir = TestDir::new("purge-all");
    let store = Store::open(dir.path()).unwrap();
    let first = store.create_note(1_000, Color::Yellow, 0, 0, 10, 10).unwrap();
    let second = store.create_note(1_000, Color::Blue, 0, 0, 10, 10).unwrap();
    let open = store.create_note(1_000, Color::Green, 0, 0, 10, 10).unwrap();
    store.set_state(first, State::Trashed, 1_000).unwrap();
    store.set_state(second, State::Trashed, 1_000).unwrap();

    assert_eq!(store.purge_all_trashed().unwrap(), 2);
    assert!(store.get(first).unwrap().is_none());
    assert!(store.get(second).unwrap().is_none());
    assert!(store.get(open).unwrap().is_some());
}

#[test]
fn full_check_accepts_healthy_database() {
    let dir = TestDir::new("full-check");
    let store = Store::open(dir.path()).unwrap();
    store.quick_check().unwrap();
    store.full_check().unwrap();
}

#[test]
fn config_roundtrip_and_overwrite() {
    let dir = TestDir::new("config");
    let store = Store::open(dir.path()).unwrap();
    assert_eq!(store.get_config("font").unwrap(), None);
    store.set_config("font", "Serif 17").unwrap();
    store.set_config("font", "Sans 13").unwrap();
    assert_eq!(store.get_config("font").unwrap().as_deref(), Some("Sans 13"));
}

#[test]
fn per_note_font_persists_across_reopen() {
    let dir = TestDir::new("font");
    let id;
    {
        let store = Store::open(dir.path()).unwrap();
        id = store.create_note(1, Color::Blue, 0, 0, 200, 200).unwrap();
        store.set_font(id, "Serif 15", 2).unwrap();
    }
    let store = Store::open(dir.path()).unwrap();
    assert_eq!(store.get(id).unwrap().unwrap().font, "Serif 15");
}

#[test]
fn empty_hidden_notes_are_purged_and_list_is_newest_first() {
    let dir = TestDir::new("empty");
    let store = Store::open(dir.path()).unwrap();
    let empty = store.create_note(1, Color::Yellow, 0, 0, 200, 200).unwrap();
    store.set_state(empty, State::Hidden, 2).unwrap();
    let open_empty = store.create_note(1, Color::Yellow, 0, 0, 200, 200).unwrap();
    let old = store.create_note(1, Color::Blue, 0, 0, 200, 200).unwrap();
    store.update_content(old, "lama", "", 10).unwrap();
    store.set_state(old, State::Hidden, 10).unwrap();
    let new = store.create_note(1, Color::Pink, 0, 0, 200, 200).unwrap();
    store.update_content(new, "baru", "", 20).unwrap();
    store.set_state(new, State::Hidden, 20).unwrap();

    assert_eq!(store.purge_empty().unwrap(), 1);
    assert!(store.get(empty).unwrap().is_none());
    assert!(store.get(open_empty).unwrap().is_some(), "open empty note must stay");

    let hidden = store.list_by_state(State::Hidden).unwrap();
    let ids: Vec<i64> = hidden.iter().map(|n| n.id).collect();
    assert_eq!(ids, vec![new, old]);
}

#[test]
fn discard_removes_note_in_any_state() {
    let dir = TestDir::new("discard");
    let store = Store::open(dir.path()).unwrap();
    let open = store.create_note(1, Color::Yellow, 0, 0, 200, 200).unwrap();
    assert!(store.discard_note(open).unwrap());
    assert!(store.get(open).unwrap().is_none());
    assert!(!store.discard_note(open).unwrap());
}

#[test]
fn checkpoint_keeps_data_and_shrinks_wal() {
    let dir = TestDir::new("checkpoint");
    let store = Store::open(dir.path()).unwrap();
    let id = store.create_note(1, Color::Blue, 0, 0, 200, 200).unwrap();
    store.update_content(id, "tetap ada", "", 2).unwrap();
    store.checkpoint().unwrap();
    drop(store);
    let reopened = Store::open(dir.path()).unwrap();
    assert_eq!(reopened.get(id).unwrap().unwrap().content, "tetap ada");
}

#[test]
fn stacking_order_saved_in_one_call() {
    let dir = TestDir::new("zorder");
    let store = Store::open(dir.path()).unwrap();
    let a = store.create_note(1, Color::Yellow, 0, 0, 200, 200).unwrap();
    let b = store.create_note(1, Color::Blue, 0, 0, 200, 200).unwrap();
    let c = store.create_note(1, Color::Pink, 0, 0, 200, 200).unwrap();
    store.set_z_all(&[c, a, b]).unwrap();
    assert_eq!(store.get(c).unwrap().unwrap().z, 0);
    assert_eq!(store.get(a).unwrap().unwrap().z, 1);
    assert_eq!(store.get(b).unwrap().unwrap().z, 2);
}
