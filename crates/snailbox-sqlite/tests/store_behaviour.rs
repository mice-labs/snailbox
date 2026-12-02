//! The behaviour tests every Store passes, run on the SQLite Store, each on a database in a
//! folder of its own under the temp directory.

#[path = "../src/test_folder.rs"]
mod test_folder;

use snailbox_sqlite::SqliteStore;
use test_folder::TempFolder;

fn fresh_store() -> (TempFolder, SqliteStore) {
    let folder = TempFolder::new("behaviour");
    let store = SqliteStore::open(folder.path()).expect("the Store opens");
    (folder, store)
}

snailbox_store_tests::store_behaviour_tests!(fresh_store());
