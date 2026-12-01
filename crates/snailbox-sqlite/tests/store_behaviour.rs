//! The behaviour tests every Store passes, run on the SQLite Store, each on a database in a
//! folder of its own under the temp directory.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use snailbox_sqlite::SqliteStore;

/// A folder for one test's Store, removed on drop.
struct TempFolder(PathBuf);

impl Drop for TempFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn fresh_store() -> (TempFolder, SqliteStore) {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let folder = std::env::temp_dir().join(format!(
        "snailbox-behaviour-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&folder);
    let store = SqliteStore::open(&folder).expect("the Store opens");
    (TempFolder(folder), store)
}

snailbox::store_behaviour_tests!(fresh_store());
