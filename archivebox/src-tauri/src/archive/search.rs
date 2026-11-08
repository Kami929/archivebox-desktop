use super::*;
use crate::extract::{self, Extraction};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, UNIX_EPOCH},
};

pub const SCHEMA:&str="
CREATE TABLE IF NOT EXISTS text_state(id TEXT PRIMARY KEY,state TEXT NOT NULL,reason TEXT NOT NULL DEFAULT '',signature TEXT NOT NULL DEFAULT '');
CREATE VIRTUAL TABLE IF NOT EXISTS text_fts USING fts5(id UNINDEXED,name,body,tokenize='trigram');
CREATE TRIGGER IF NOT EXISTS text_added AFTER INSERT ON files BEGIN
 INSERT INTO text_state(id,state) VALUES(new.id,'pending');
 INSERT INTO text_fts(id,name,body) VALUES(new.id,new.name,'');
END;
CREATE TRIGGER IF NOT EXISTS text_removed AFTER DELETE ON files BEGIN
 DELETE FROM text_state WHERE id=old.id;
 DELETE FROM text_fts WHERE id=old.id;
END;
CREATE TRIGGER IF NOT EXISTS text_renamed AFTER UPDATE OF name ON files BEGIN
 UPDATE text_fts SET name=new.name WHERE id=new.id;
END;
INSERT INTO text_fts(id,name,body) SELECT id,name,'' FROM files WHERE id NOT IN (SELECT id FROM text_state);
INSERT INTO text_state(id,state) SELECT id,'pending' FROM files WHERE id NOT IN (SELECT id FROM text_state);
";
pub fn initialize(db: &Connection) -> Result<()> {
    let exists: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='text_state')",
        [],
        |r| r.get(0),
    )?;
    if !exists {
        let tx = db.unchecked_transaction()?;
        tx.execute_batch(SCHEMA)?;
        tx.commit()?
    }
    Ok(())
}
#[derive(Clone)]
struct Record {
    id: String,
    folder: String,
    name: String,
    identity: String,
    signature: String,
    state: String,
}
#[derive(Serialize)]
pub struct SearchHit {
    id: String,
    name: String,
    folder: String,
    kind: String,
    archived_at: i64,
    state: String,
    reason: String,
    snippet: String,
    available: bool,
}
#[derive(Serialize)]
pub struct SearchPage {
    hits: Vec<SearchHit>,
    status: Vec<(String, i64)>,
    limited: bool,
}
#[derive(Default)]
pub struct IndexControl {
    pub rebuild: AtomicBool,
    pub stop: AtomicBool,
    pub error: Mutex<String>,
}
fn signature(f: &File) -> Result<String> {
    let m = f.metadata()?;
    Ok(format!(
        "{}:{}:{}",
        safe::identity(f)?,
        m.len(),
        m.modified()?.duration_since(UNIX_EPOCH)?.as_nanos()
    ))
}
fn inspect(root: &Path, r: &Record) -> Result<(File, Vec<File>, String)> {
    ensure!(
        safe::name_ok(&r.folder) && safe::name_ok(&r.name),
        "索引路径无效"
    );
    let guards = safe::dirs(&root.join(&r.folder))?;
    let file = safe::regular(&root.join(&r.folder).join(&r.name), false)
        .context("文件缺失或暂不可访问")?;
    ensure!(
        safe::identity(&file)? == r.identity,
        "文件被外部替换，请核对"
    );
    let sig = signature(&file)?;
    Ok((file, guards, sig))
}
impl Store {
    fn records(&self) -> Result<Vec<Record>> {
        Ok(self.db.prepare("SELECT f.id,f.folder,f.name,o.identity,s.signature,s.state FROM files f JOIN operations o ON o.id=f.id JOIN text_state s ON s.id=f.id")?
        .query_map([],|r|Ok(Record{id:r.get(0)?,folder:r.get(1)?,name:r.get(2)?,identity:r.get(3)?,signature:r.get(4)?,state:r.get(5)?}))?.collect::<rusqlite::Result<_>>()?)
    }
    fn save_text(&mut self, r: &Record, sig: &str, result: &Extraction) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute(
            "UPDATE text_state SET state=?,reason=?,signature=? WHERE id=?",
            params![result.state, result.reason, sig, r.id],
        )?;
        tx.execute(
            "UPDATE text_fts SET body=? WHERE id=?",
            params![result.text, r.id],
        )?;
        tx.commit()?;
        Ok(())
    }
    /// Extraction state, reason and indexed body for one file. Used by the
    /// optional classification feature; never exposed as a search result.
    pub fn text_for(&self, id: &str) -> Result<(String, String, String)> {
        Ok(self
            .db
            .query_row(
                "SELECT s.state,s.reason,coalesce(f.body,'') FROM text_state s LEFT JOIN text_fts f ON f.id=s.id WHERE s.id=?",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?
            .unwrap_or_else(|| ("pending".into(), String::new(), String::new())))
    }
    #[cfg(test)]
    pub fn set_text_for(&mut self, id: &str, state: &str, body: &str) -> Result<()> {
        self.db.execute(
            "UPDATE text_state SET state=?,reason='',signature='test' WHERE id=?",
            params![state, id],
        )?;
        self.db
            .execute("UPDATE text_fts SET body=? WHERE id=?", params![body, id])?;
        Ok(())
    }
    pub fn index_status(&self) -> Result<Vec<(String, i64)>> {        Ok(self
            .db
            .prepare("SELECT state,count(*) FROM text_state GROUP BY state")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?)
    }
    pub fn rebuild_text(&mut self) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute(
            "UPDATE text_state SET state='pending',reason='',signature=''",
            [],
        )?;
        tx.execute("UPDATE text_fts SET body=''", [])?;
        tx.commit()?;
        Ok(())
    }
    pub fn search(&mut self, query: &str, by_time: bool) -> Result<SearchPage> {
        let query = query.trim();
        ensure!(
            !query.is_empty() && query.chars().count() <= 100 && !query.contains('\0'),
            "请输入 1–100 个字符"
        );
        let (root, _root) = self.root()?;
        let short = query.chars().count() < 3;
        let matched = if short { "" } else { "AND text_fts MATCH ?2" };
        let order = if by_time {
            "f.archived_at DESC,f.id"
        } else if short {
            "instr(lower(f.name),lower(?1))=0,f.archived_at DESC,f.id"
        } else {
            "instr(lower(f.name),lower(?1))=0,bm25(text_fts,0.0,5.0,1.0),f.archived_at DESC,f.id"
        };
        let sql=format!("SELECT f.id,f.folder,f.name,o.identity,s.signature,s.state,f.archived_at,s.reason,text_fts.body FROM text_fts JOIN files f ON f.id=text_fts.id JOIN text_state s ON s.id=f.id JOIN operations o ON o.id=f.id WHERE (instr(lower(f.name),lower(?1))>0 OR instr(lower(body),lower(?1))>0) {matched} ORDER BY {order} LIMIT 201");
        let mut stmt = self.db.prepare(&sql)?;
        let literal = format!("\"{}\"", query.replace('"', "\"\""));
        let map = |r: &rusqlite::Row<'_>| {
            Ok((
                Record {
                    id: r.get(0)?,
                    folder: r.get(1)?,
                    name: r.get(2)?,
                    identity: r.get(3)?,
                    signature: r.get(4)?,
                    state: r.get(5)?,
                },
                r.get::<_, i64>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, String>(8)?,
            ))
        };
        let rows = if short {
            stmt.query_map(params![query], map)?
                .collect::<rusqlite::Result<Vec<_>>>()?
        } else {
            stmt.query_map(params![query, literal], map)?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        drop(stmt);
        let limited = rows.len() > 200;
        let mut hits = Vec::new();
        for (r, at, mut reason, mut body) in rows.into_iter().take(200) {
            let mut state = r.state.clone();
            let available = match inspect(&root, &r) {
                Ok((_f, _guards, sig)) => {
                    if sig != r.signature {
                        state = "pending".into();
                        reason = "文件有变化，正在重新索引".into();
                        body.clear();
                        self.save_text(
                            &r,
                            "",
                            &Extraction {
                                state: state.clone(),
                                reason: reason.clone(),
                                text: String::new(),
                            },
                        )?;
                    }
                    true
                }
                Err(e) => {
                    state = "failed".into();
                    reason = format!("{e:#}");
                    body.clear();
                    self.save_text(&r, "", &Extraction::error(&reason))?;
                    false
                }
            };
            // A stale body hit must not be presented as a current match.
            if !r.name.to_lowercase().contains(&query.to_lowercase())
                && !body.to_lowercase().contains(&query.to_lowercase())
            {
                continue;
            }
            let kind = Path::new(&r.name)
                .extension()
                .and_then(|v| v.to_str())
                .unwrap_or("")
                .to_uppercase();
            hits.push(SearchHit {
                id: r.id,
                name: r.name,
                folder: r.folder,
                kind,
                archived_at: at,
                state,
                reason,
                snippet: excerpt(&body, query),
                available,
            });
        }
        Ok(SearchPage {
            hits,
            status: self.index_status()?,
            limited,
        })
    }
}
fn excerpt(body: &str, query: &str) -> String {
    let chars: Vec<char> = body.chars().collect();
    let lower = body.to_lowercase();
    let index = lower
        .find(&query.to_lowercase())
        .map(|i| lower[..i].chars().count())
        .unwrap_or(0);
    let start = index.saturating_sub(32).min(chars.len());
    chars[start..(start + 160).min(chars.len())]
        .iter()
        .collect()
}
pub fn start(
    data: PathBuf,
    dll: PathBuf,
    exe: PathBuf,
    control: Arc<IndexControl>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let mut initialized = false;
        while !control.stop.load(Ordering::SeqCst) {
            let run = (|| -> Result<()> {
                let mut store = Store::open(&data)?;
                store.recover()?;
                if !initialized {
                    store.db.execute(
                        "UPDATE text_state SET state='pending' WHERE state='indexing'",
                        [],
                    )?;
                    initialized = true;
                }
                if control.rebuild.swap(false, Ordering::SeqCst) {
                    store.rebuild_text()?
                }
                if store.config()?.is_none() {
                    return Ok(());
                }
                let (root, guards) = store.root()?;
                let records = store.records()?;
                let _root_guards = guards;
                drop(store);
                for r in records {
                    if control.stop.load(Ordering::SeqCst) || control.rebuild.load(Ordering::SeqCst)
                    {
                        break;
                    }
                    let inspected = inspect(&root, &r);
                    let (file, guards, sig) = match inspected {
                        Ok(v) => v,
                        Err(e) => {
                            if r.state != "failed" || !r.signature.is_empty() {
                                if let Ok(mut s) = Store::open(&data) {
                                    s.save_text(&r, "", &Extraction::error(format!("{e:#}")))?
                                }
                            }
                            continue;
                        }
                    };
                    if sig == r.signature && !matches!(r.state.as_str(), "pending" | "indexing") {
                        continue;
                    }
                    {
                        let Ok(mut s) = Store::open(&data) else {
                            continue;
                        };
                        s.save_text(
                            &r,
                            &sig,
                            &Extraction {
                                state: "indexing".into(),
                                text: String::new(),
                                reason: String::new(),
                            },
                        )?;
                    }
                    let result = if file.metadata()?.len() > extract::FILE_LIMIT {
                        Extraction::error("文件超过 32 MiB 正文提取限制")
                    } else {
                        extract::isolated(
                            &exe,
                            &root.join(&r.folder).join(&r.name),
                            &dll,
                            Duration::from_secs(15),
                        )
                        .unwrap_or_else(Extraction::error)
                    };
                    if let Ok(mut s) = Store::open(&data) {
                        s.save_text(&r, &sig, &result)?
                    }
                    // The read handle prevents changes while a result is being committed.
                    drop(file);
                    drop(guards);
                }
                Ok(())
            })();
            if let Ok(mut error) = control.error.lock() {
                *error = run.err().map(|e| format!("{e:#}")).unwrap_or_default()
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    })
}

#[cfg(test)]
mod tests;
