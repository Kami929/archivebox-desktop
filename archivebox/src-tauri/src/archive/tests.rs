use super::*;
use std::process::Command;
use tempfile::TempDir;

fn setup() -> (TempDir, Store, PathBuf, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("我的归档");
    fs::create_dir(&root).unwrap();
    let data = temp.path().join("appdata");
    let store = Store::open(&data).unwrap();
    store.initialize(&root, &data).unwrap();
    (temp, store, root, data)
}
pub(super) fn crash_at(stage: &str) {
    if std::env::var("ARCHIVEBOX_TEST_CRASH").as_deref() == Ok(stage) {
        std::process::exit(77)
    }
}
#[test]
fn supports_mixed_batch_preserving_sources_and_collisions() {
    let (temp, mut s, root, _) = setup();
    let mut inputs = Vec::new();
    for i in 0..20 {
        let p = temp.path().join(format!("资料{i}.txt"));
        fs::write(&p, format!("原文{i}")).unwrap();
        inputs.push(p);
    }
    inputs.push(temp.path().to_owned());
    inputs.push(temp.path().join("missing"));
    let rows = s.batch(inputs.clone(), INBOX);
    assert_eq!(
        rows.iter().filter(|r| r.ok).count(),
        20,
        "{}",
        rows[0].detail
    );
    assert_eq!(rows.len(), 22);
    let folder = root.join(INBOX);
    for p in &inputs[..20] {
        assert_eq!(
            fs::read(p).unwrap(),
            fs::read(folder.join(p.file_name().unwrap())).unwrap()
        );
    }
    let r = s.copy(&inputs[0], INBOX).unwrap();
    assert_eq!(r, "资料0 (2).txt");
    fs::create_dir(root.join("学习")).unwrap();
    assert_eq!(s.copy(&inputs[0], "学习").unwrap(), "资料0.txt");
    assert!(s.copy(&folder.join("资料0.txt"), INBOX).is_err());
    assert!(s.copy(&inputs[0], "..").is_err());
    assert_eq!(s.info().unwrap().recent.len(), 8);
}
#[test]
fn root_lock_and_reparse_boundary() {
    let (temp, mut s, root, data) = setup();
    assert!(Store::open(&data).is_err());
    assert!(s.initialize(temp.path(), &data).is_err());
    let outside = temp.path().join("outside");
    fs::create_dir(&outside).unwrap();
    let junction = root.join("链接分类");
    let status = Command::new("cmd")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(&junction)
        .arg(&outside)
        .output()
        .unwrap();
    assert!(status.status.success());
    let file = temp.path().join("sample");
    fs::write(&file, "text").unwrap();
    assert!(s.copy(&file, "链接分类").is_err());
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
    fs::remove_dir(&junction).unwrap(); // Remove only the test junction, never its target.
    let a = temp.path().join("a");
    let b = temp.path().join("b");
    fs::write(&a, "existing").unwrap();
    let mut f = safe::new_temp(&b).unwrap();
    f.write_all(b"new").unwrap();
    assert!(safe::publish(&f, &a).is_err());
    assert_eq!(fs::read(&a).unwrap(), b"existing");
}
#[test]
fn crash_worker() {
    let Ok(dir) = std::env::var("ARCHIVEBOX_TEST_FIXTURE") else {
        return;
    };
    let dir = PathBuf::from(dir);
    let mut store = Store::open(&dir.join("appdata")).unwrap();
    store.copy(&dir.join("source.bin"), INBOX).unwrap();
}
#[test]
fn restart_reconciles_partial_and_published_files() {
    for stage in ["partial", "renamed"] {
        let (temp, store, root, data) = setup();
        drop(store);
        let content = vec![42; 300_000];
        fs::write(temp.path().join("source.bin"), &content).unwrap();
        let code = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "archive::tests::crash_worker"])
            .env("ARCHIVEBOX_TEST_FIXTURE", temp.path())
            .env("ARCHIVEBOX_TEST_CRASH", stage)
            .output()
            .unwrap();
        assert_eq!(
            code.status.code(),
            Some(77),
            "{}",
            String::from_utf8_lossy(&code.stdout)
        );
        let mut store = Store::open(&data).unwrap();
        store.recover().unwrap();
        store.recover().unwrap();
        let info = store.info().unwrap();
        assert_eq!(info.attention, 0);
        assert_eq!(info.recent.len(), usize::from(stage == "renamed"));
        let dest = root.join(INBOX);
        assert_eq!(fs::read_dir(&dest).unwrap().count(), info.recent.len());
        if stage == "renamed" {
            assert_eq!(fs::read(dest.join("source.bin")).unwrap(), content);
        }
        assert_eq!(fs::read(temp.path().join("source.bin")).unwrap(), content);
    }
}

#[test]
fn manages_existing_records_and_protects_files() {
    let (temp, mut store, root, data) = setup();
    let src = temp.path().join("档案.txt");
    fs::write(&src, "原件").unwrap();
    store.copy(&src, INBOX).unwrap();
    // Reopen a database containing only phase 2 tables.
    store
        .db
        .execute_batch("DROP TABLE changes; DROP TABLE managed;")
        .unwrap();
    drop(store);
    let mut store = Store::open(&data).unwrap();
    let original = store.entries(INBOX).unwrap().pop().unwrap();
    store.manage("create", "", "学习").unwrap();
    assert!(store.manage("create", "", "../越界").is_err());
    assert!(store.manage("empty", INBOX, "").is_err());
    fs::write(root.join("学习/档案.txt"), "已有文件").unwrap();
    store.manage("move", &original.id, "学习").unwrap();
    let rows = store.entries("学习").unwrap();
    assert!(rows.iter().any(|e| e.id.is_empty() && e.name == "档案.txt"));
    let moved = rows.into_iter().find(|e| e.id == original.id).unwrap();
    assert_eq!(
        (moved.id.as_str(), moved.archived_at, moved.name.as_str()),
        (original.id.as_str(), original.archived_at, "档案 (2).txt")
    );
    assert!(moved.available && !moved.can_undo && moved.updated_at >= moved.archived_at);
    assert!(store.manage("undo", &moved.id, "").is_err());
    store.manage("rename", "学习", "课程").unwrap();
    assert!(store.entries("课程").unwrap()[0].available);
    assert_eq!(
        fs::read_to_string(root.join("课程/档案.txt")).unwrap(),
        "已有文件"
    );
    assert!(store.manage("empty", "课程", "").is_err());
    store.manage("create", "", "空分类").unwrap();
    store.manage("empty", "空分类", "").unwrap();
    assert!(!root.join("空分类").exists());
    store.copy(&src, INBOX).unwrap();
    let id = store.entries(INBOX).unwrap()[0].id.clone();
    let dest = root.join(INBOX).join("档案.txt");
    fs::write(&dest, "外部编辑").unwrap();
    assert!(store.manage("undo", &id, "").is_err());
    assert_eq!(fs::read_to_string(&dest).unwrap(), "外部编辑");
    fs::rename(&dest, root.join("保留修改")).unwrap();
    fs::write(&dest, "原件").unwrap();
    assert!(!store.entries(INBOX).unwrap()[0].available);
    assert!(store.manage("undo", &id, "").is_err());
    fs::remove_file(&dest).unwrap();
    assert!(!store.entries(INBOX).unwrap()[0].available);
    store.copy(&src, INBOX).unwrap();
    let id = store
        .entries(INBOX)
        .unwrap()
        .into_iter()
        .find(|e| e.available)
        .unwrap()
        .id;
    store.manage("undo", &id, "").unwrap();
    assert!(!dest.exists());
    assert_eq!(fs::read_to_string(src).unwrap(), "原件");
    assert_eq!(store.info().unwrap().attention, 0);
}

#[test]
fn recovers_interrupted_management() {
    for kind in ["move", "rename", "undo"] {
        let (temp, mut store, root, data) = setup();
        let src = temp.path().join("paper.txt");
        fs::write(&src, "hello").unwrap();
        store.manage("create", "", "Old").unwrap();
        store.manage("create", "", "New").unwrap();
        store.copy(&src, "Old").unwrap();
        let original = store.entries("Old").unwrap().pop().unwrap();
        drop(store);
        let result = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "archive::tests::management_worker"])
            .env("ARCHIVEBOX_MANAGE_DATA", &data)
            .env("ARCHIVEBOX_MANAGE_KIND", kind)
            .env(
                "ARCHIVEBOX_MANAGE_KEY",
                if kind == "rename" {
                    "Old"
                } else {
                    &original.id
                },
            )
            .env("ARCHIVEBOX_TEST_CRASH", "management-published")
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(77));
        let mut store = Store::open(&data).unwrap();
        for _ in 0..2 {
            store.recover().unwrap();
        }
        assert_eq!(store.info().unwrap().attention, 0);
        if kind == "undo" {
            assert!(store.entries("Old").unwrap().is_empty());
            assert_eq!(fs::read_dir(root.join("Old")).unwrap().count(), 0);
        } else {
            let folder = if kind == "rename" { "Renamed" } else { "New" };
            let result = store.entries(folder).unwrap().pop().unwrap();
            assert!(result.available);
            assert_eq!(
                (result.id, result.archived_at),
                (original.id, original.archived_at)
            );
        }
        assert_eq!(fs::read_to_string(src).unwrap(), "hello");
    }
}
#[test]
fn management_worker() {
    let Ok(data) = std::env::var("ARCHIVEBOX_MANAGE_DATA") else {
        return;
    };
    let kind = std::env::var("ARCHIVEBOX_MANAGE_KIND").unwrap();
    let key = std::env::var("ARCHIVEBOX_MANAGE_KEY").unwrap();
    Store::open(Path::new(&data))
        .unwrap()
        .manage(
            &kind,
            &key,
            if kind == "rename" { "Renamed" } else { "New" },
        )
        .unwrap();
}

#[test]
#[ignore = "requires an isolated SQLite backup from the phase 2 desktop acceptance run"]
fn verified_phase2_backup() {
    let data = PathBuf::from(std::env::var_os("ARCHIVEBOX_PHASE2_BACKUP").unwrap());
    let before = Connection::open(data.join("archive.sqlite3")).unwrap();
    let snapshot = before
        .prepare("SELECT id,folder,name,archived_at,fingerprint FROM files ORDER BY id")
        .unwrap()
        .query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, i64>(3)?,
                r.get::<_, String>(4)?,
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(snapshot.len(), 3);
    drop(before);
    let mut store = Store::open(&data).unwrap();
    store.recover().unwrap();
    let (root, _guard) = store.root().unwrap();
    for (id, folder, name, at, hash) in snapshot {
        let row = store
            .entries(&folder)
            .unwrap()
            .into_iter()
            .find(|e| e.id == id)
            .unwrap();
        assert!(row.available && row.can_undo);
        assert_eq!(
            (&row.name, row.archived_at, row.updated_at),
            (&name, at, at)
        );
        assert_eq!(
            digest(&mut safe::regular(&root.join(folder).join(name), false).unwrap()).unwrap(),
            hash
        );
    }
}

#[test]
fn reports_missing_categories_and_unknown_disk_files() {
    let (temp, mut store, root, _) = setup();
    let src = temp.path().join("example.txt");
    fs::write(&src, "text").unwrap();
    store.manage("create", "", "分类").unwrap();
    store.copy(&src, "分类").unwrap();
    fs::rename(root.join("分类"), root.join("外部改名")).unwrap();
    assert_eq!(store.info().unwrap().missing_folders, vec!["分类"]);
    assert!(!store.entries("分类").unwrap()[0].available);
    let external = store.entries("外部改名").unwrap();
    assert_eq!(external.len(), 1);
    assert!(external[0].id.is_empty() && external[0].available);
    assert_eq!(external[0].archived_at, 0);
    assert!(store.manage("create", "", "分类").is_err());
}
