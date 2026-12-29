use creative::{AppId, HandoffStatus, HandoffStore};
use std::{collections::HashSet, thread};

#[test]
fn concurrent_dispatches_survive_reopening() {
    let root = tempfile::tempdir().unwrap();
    let store = HandoffStore::open(root.path());
    let ids = thread::scope(|scope| {
        let workers: Vec<_> = (0..12).map(|i| {
            let store = &store;
            scope.spawn(move || {
                let from = if i % 2 == 0 { AppId::Skendor } else { AppId::Ignera };
                store.dispatch(from, AppId::Cromel, None, "edit", "{}").unwrap().id
            })
        }).collect();
        workers.into_iter().map(|w| w.join().unwrap()).collect::<HashSet<_>>()
    });
    assert_eq!(ids.len(), 12);
    let reopened = HandoffStore::open(root.path());
    let pending = reopened.list_for(AppId::Cromel, true).unwrap();
    assert_eq!(pending.into_iter().map(|t| t.id).collect::<HashSet<_>>(), ids);
    assert!(reopened.list_for(AppId::Glifora, false).unwrap().is_empty());
}

#[test]
fn duplicate_id_cannot_replace_completed_work() {
    let root = tempfile::tempdir().unwrap();
    let store = HandoffStore::open(root.path());
    let send = || store.create("first", AppId::Skendor, AppId::Cromel, None, "edit", "{}");
    send().unwrap();
    let done = store.set_status("first", HandoffStatus::Completed).unwrap();
    assert!(send().is_err());
    assert_eq!(store.list_for(AppId::Cromel, false).unwrap(), [done]);
}

#[test]
fn invalid_requests_do_not_publish_tickets() {
    let root = tempfile::tempdir().unwrap();
    let store = HandoffStore::open(root.path());
    for (id, action, body) in [("../outside", "edit", "{}"), ("", "edit", "{}"), ("bad", " ", "{}"), ("bad", "edit", "{")] {
        assert!(store.create(id, AppId::Skendor, AppId::Cromel, None, action, body).is_err());
    }
    assert!(store.list_for(AppId::Cromel, false).unwrap().is_empty());
    assert!(!root.path().join(".aversum/outside.json").exists());
}
