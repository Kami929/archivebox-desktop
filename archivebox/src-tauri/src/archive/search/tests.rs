use super::*;
use tempfile::TempDir;
fn setup() -> (TempDir, Store, PathBuf, PathBuf) {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("Archive");
    fs::create_dir(&root).unwrap();
    let data = temp.path().join("data");
    let store = Store::open(&data).unwrap();
    store.initialize(&root, &data).unwrap();
    (temp, store, root, data)
}
fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../tests/fixtures")
        .canonicalize()
        .unwrap()
}
fn dll() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../native/pdfium.dll")
}
fn index(store: &mut Store) {
    let (root, _guard) = store.root().unwrap();
    for r in store.records().unwrap() {
        let (_f, _guard, sig) = inspect(&root, &r).unwrap();
        let result = extract::parse(&root.join(&r.folder).join(&r.name), &dll());
        store.save_text(&r, &sig, &result).unwrap();
    }
}
#[test]
fn literal_chinese_search_lifecycle() {
    let (temp, mut store, root, _) = setup();
    let p = temp.path().join("语义文档.txt");
    fs::write(
        &p,
        "二叉树遍历 高等数学 Rust中英混合 表格专用关键词 punctuation a+b 100% a_b OR * \"",
    )
    .unwrap();
    store.copy(&p, INBOX).unwrap();
    store
        .copy(&fixture().join("中文段落表格.docx"), INBOX)
        .unwrap();
    let name = temp.path().join("高等数学.pptx");
    fs::write(&name, "unsupported").unwrap();
    store.copy(&name, INBOX).unwrap();
    assert_eq!(
        store.search("语义", false).unwrap().hits[0].state,
        "pending"
    );
    index(&mut store);
    for q in [
        "二叉树遍历",
        "高等数学",
        "遍历",
        "数学",
        "Rust",
        "中英混合",
        "二叉",
        "表格专用关键词",
    ] {
        let hits = store.search(q, false).unwrap().hits;
        assert!(hits.iter().any(|h| h.name == "语义文档.txt"), "{q}");
        assert!(hits.iter().any(|h| h.name == "中文段落表格.docx"), "{q}");
    }
    assert_eq!(
        store.search("高等数学", false).unwrap().hits[0].name,
        "高等数学.pptx"
    );
    assert!(store.search("高等数学", true).is_ok());
    for q in ["a+b", "100%", "a_b", "OR", "*", "\""] {
        assert_eq!(store.search(q, false).unwrap().hits.len(), 1, "{q}")
    }
    assert!(store.search("无此关键词", false).unwrap().hits.is_empty());
    let id = store.search("语义", false).unwrap().hits[0].id.clone();
    let time = store.search("语义", false).unwrap().hits[0].archived_at;
    store.manage("create", "", "课程").unwrap();
    store.manage("move", &id, "课程").unwrap();
    let hit = store
        .search("二叉树遍历", false)
        .unwrap()
        .hits
        .into_iter()
        .find(|h| h.id == id)
        .unwrap();
    assert_eq!((hit.folder, hit.archived_at), ("课程".into(), time));
    store.manage("rename", "课程", "笔记").unwrap();
    assert_eq!(store.search("语义", false).unwrap().hits[0].folder, "笔记");
    fs::write(root.join("笔记/语义文档.txt"), "新正文，线性代数").unwrap();
    assert!(!store
        .search("二叉树遍历", false)
        .unwrap()
        .hits
        .iter()
        .any(|h| h.id == id));
    assert_eq!(
        store.search("语义", false).unwrap().hits[0].state,
        "pending"
    );
    index(&mut store);
    assert_eq!(store.search("线性代数", false).unwrap().hits.len(), 1);
    fs::remove_file(root.join("笔记/语义文档.txt")).unwrap();
    assert!(store.search("线性代数", false).unwrap().hits.is_empty());
    assert!(!store.search("语义", false).unwrap().hits[0].available);
    let id = store.search("中文段落", false).unwrap().hits[0].id.clone();
    store.manage("undo", &id, "").unwrap();
    assert!(store.search("中文段落", false).unwrap().hits.is_empty());
    store.rebuild_text().unwrap();
    assert!(store
        .index_status()
        .unwrap()
        .iter()
        .all(|(s, _)| s == "pending"));
}
#[test]
fn encodings_corruption_and_size_limits() {
    let temp = tempfile::tempdir().unwrap();
    let p = temp.path().join("sample.TXT");
    fs::write(
        &p,
        [
            vec![0xff, 0xfe],
            "中文 UTF16"
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect(),
        ]
        .concat(),
    )
    .unwrap();
    assert_eq!(extract::parse(&p, &dll()).text, "中文 UTF16");
    fs::write(&p, [0xd6, 0xd0, 0xce, 0xc4]).unwrap();
    assert_eq!(extract::parse(&p, &dll()).state, "failed");
    assert_eq!(
        extract::parse(&fixture().join("损坏.docx"), &dll()).state,
        "failed"
    );
    let f = File::create(&p).unwrap();
    f.set_len(extract::FILE_LIMIT + 1).unwrap();
    drop(f);
    assert_eq!(extract::parse(&p, &dll()).state, "failed");
}
#[test]
#[ignore = "requires the built desktop executable in ARCHIVEBOX_EXTRACT_EXE"]
fn isolated_pdf_and_background_pipeline() {
    let exe = PathBuf::from(std::env::var_os("ARCHIVEBOX_EXTRACT_EXE").unwrap());
    for name in [
        "中文文字.pdf",
        "中文段落表格.docx",
        "扫描.pdf",
        "损坏.pdf",
        "损坏.docx",
    ] {
        let result =
            extract::isolated(&exe, &fixture().join(name), &dll(), Duration::from_secs(15))
                .unwrap();
        if name.starts_with("中文") {
            assert_eq!(result.state, "indexed", "{}", result.reason);
            assert!(result.text.contains("二叉树遍历"))
        } else if name.starts_with("扫描") {
            assert_eq!(result.state, "unsupported")
        } else {
            assert_eq!(result.state, "failed")
        }
    }
    assert!(extract::isolated(
        &exe,
        &fixture().join("中文文字.pdf"),
        &dll(),
        Duration::ZERO
    )
    .is_err());
    let (_temp, mut store, root, data) = setup();
    for name in ["损坏.pdf", "中文文字.pdf", "中文段落表格.docx"] {
        store.copy(&fixture().join(name), INBOX).unwrap();
    }
    drop(store);
    let control = Arc::new(IndexControl::default());
    let worker = start(data.clone(), dll(), exe, control.clone());
    let deadline = std::time::Instant::now() + Duration::from_secs(35);
    let result = loop {
        std::thread::sleep(Duration::from_millis(100));
        if let Ok(mut store) = Store::open(&data) {
            if store
                .index_status()
                .unwrap()
                .iter()
                .all(|(s, _)| !matches!(s.as_str(), "pending" | "indexing"))
            {
                break store.search("二叉树遍历", false).unwrap().hits.len() == 2;
            }
        }
        if std::time::Instant::now() > deadline {
            break false;
        }
    };
    control.stop.store(true, Ordering::SeqCst);
    worker.join().unwrap();
    assert!(result, "{}", control.error.lock().unwrap());
    assert!(root.join(INBOX).join("损坏.pdf").exists());
}
#[test]
#[ignore = "10,000-file performance acceptance"]
fn ten_thousand_document_queries() {
    let (_temp, mut store, root, _) = setup();
    let text = "二叉树遍历 高等数学 Rust 中英混合 标点。";
    let tx = store.db.transaction().unwrap();
    for i in 0..10000 {
        let id = Uuid::new_v4().to_string();
        let name = format!("课程{i}.txt");
        let path = root.join(INBOX).join(&name);
        fs::write(&path, text).unwrap();
        let f = safe::regular(&path, false).unwrap();
        let identity = safe::identity(&f).unwrap();
        let sig = signature(&f).unwrap();
        tx.execute("INSERT INTO operations(id,source,folder,dest,identity,status) VALUES(?,'fixture',?,?,?,'committed')",params![id,INBOX,name,identity]).unwrap();
        tx.execute(
            "INSERT INTO files VALUES(?,?,?,?,?,?)",
            params![id, INBOX, name, text.len() as i64, "fixture", i as i64],
        )
        .unwrap();
        tx.execute(
            "UPDATE text_state SET state='indexed',signature=? WHERE id=?",
            params![sig, id],
        )
        .unwrap();
        tx.execute("UPDATE text_fts SET body=? WHERE id=?", params![text, id])
            .unwrap();
    }
    tx.commit().unwrap();
    let mut timings = Vec::new();
    for q in ["二叉树遍历", "高等数学", "数学", "Rust", "课程9999"] {
        let start = std::time::Instant::now();
        let page = store.search(q, false).unwrap();
        assert!(!page.hits.is_empty());
        let elapsed = start.elapsed();
        println!(
            "query={q} elapsed_ms={} returned={}",
            elapsed.as_millis(),
            page.hits.len()
        );
        timings.push(elapsed);
    }
    assert!(timings.iter().all(|t| t.as_secs_f64() < 2.0), "{timings:?}");
}

#[test]
#[ignore="prepares a synthetic desktop acceptance database"]
fn prepare_desktop_acceptance(){
    let data=PathBuf::from(std::env::var_os("ARCHIVEBOX_GUI_DATA").unwrap());
    assert!(data.file_name().unwrap().to_string_lossy().starts_with("local.archivebox.p4qa"));
    let mut store=Store::open(&data).unwrap();
    assert!(store.config().unwrap().is_none());
    let root=std::env::temp_dir().join(format!("ArchiveBox-P4-{}",Uuid::new_v4()));
    fs::create_dir(&root).unwrap();store.initialize(&root,&data).unwrap();
    for name in ["中文文字.pdf","中文段落表格.docx","扫描.pdf","损坏.pdf","损坏.docx"]{store.copy(&fixture().join(name),INBOX).unwrap();}
    let sources=root.parent().unwrap().join(format!("ArchiveBox-P4-sources-{}",Uuid::new_v4()));
    fs::create_dir(&sources).unwrap();
    fs::write(sources.join("中文笔记.txt"),"二叉树遍历 高等数学 Rust 中英混合").unwrap();
    fs::write(sources.join("高等数学.pptx"),"仅测试文件名").unwrap();
    store.copy(&sources.join("中文笔记.txt"),INBOX).unwrap();
    store.copy(&sources.join("高等数学.pptx"),INBOX).unwrap();
    println!("Prepared 7 synthetic documents; root {}",root.display());
}
