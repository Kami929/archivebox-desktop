use crate::safe_file as safe;
use anyhow::{anyhow, ensure, Context, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Seek, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;

pub mod manage;
pub mod search;
pub const INBOX: &str = "待分类收件箱";
pub struct Store {
    db: Connection,
    _lock: File,
}
#[derive(Serialize)]
pub struct Info {
    pub root: Option<String>,
    pub folders: Vec<String>,
    pub missing_folders: Vec<String>,
    pub recent: Vec<(String, String, i64)>,
    pub attention: i64,
}
#[derive(Serialize)]
pub struct Outcome {
    pub name: String,
    pub ok: bool,
    pub detail: String,
}
fn digest(f: &mut File) -> Result<String> {
    f.rewind()?;
    let mut h = Sha256::new();
    std::io::copy(f, &mut h)?;
    Ok(format!("{:x}", h.finalize()))
}
fn renamed(name: &str, n: u32) -> String {
    if n == 1 {
        return name.to_owned();
    }
    let p = Path::new(name);
    let stem = p.file_stem().unwrap().to_string_lossy();
    match p.extension() {
        Some(e) => format!("{stem} ({n}).{}", e.to_string_lossy()),
        None => format!("{stem} ({n})"),
    }
}
impl Store {
    pub fn open(data: &Path) -> Result<Self> {
        fs::create_dir_all(data)?;
        let lock = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(data.join("copy.lock"))?;
        // The index worker and UI commands open the store concurrently; a short
        // wait avoids spurious "another operation is running" notices.
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(1_500);
        loop {
            match lock.try_lock() {
                Ok(()) => break,
                Err(std::fs::TryLockError::WouldBlock)
                    if std::time::Instant::now() < deadline =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                Err(std::fs::TryLockError::WouldBlock) => {
                    anyhow::bail!("另一个归档操作正在进行，请稍后重试")
                }
                Err(std::fs::TryLockError::Error(e)) => {
                    return Err(e).context("无法锁定归档数据目录")
                }
            }
        }
        let db = Connection::open(data.join("archive.sqlite3"))?;
        db.execute_batch("PRAGMA synchronous=FULL;
        CREATE TABLE IF NOT EXISTS managed(id TEXT PRIMARY KEY,updated_at INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS changes(seq TEXT PRIMARY KEY,kind TEXT,id TEXT,src TEXT,old TEXT,dst TEXT,new TEXT,identity TEXT,state TEXT);
        CREATE TABLE IF NOT EXISTS config(root TEXT PRIMARY KEY,identity TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY,value TEXT NOT NULL DEFAULT '');
        CREATE TABLE IF NOT EXISTS operations(id TEXT PRIMARY KEY,source TEXT NOT NULL,folder TEXT NOT NULL,
        dest TEXT NOT NULL DEFAULT '',identity TEXT NOT NULL DEFAULT '',fingerprint TEXT NOT NULL DEFAULT '',
        bytes INTEGER NOT NULL DEFAULT 0,status TEXT NOT NULL,error TEXT NOT NULL DEFAULT '',at INTEGER NOT NULL DEFAULT(unixepoch()));
        CREATE TABLE IF NOT EXISTS files(id TEXT PRIMARY KEY,folder TEXT NOT NULL,name TEXT NOT NULL,bytes INTEGER NOT NULL,
        fingerprint TEXT NOT NULL,archived_at INTEGER NOT NULL);")?;
        search::initialize(&db)?;
        Ok(Self { db, _lock: lock })
    }
    fn config(&self) -> Result<Option<(String, String)>> {        Ok(self
            .db
            .query_row("SELECT root,identity FROM config LIMIT 1", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?)
    }
    fn root(&self) -> Result<(PathBuf, Vec<File>)> {
        let (root, id) = self.config()?.context("请先在设置中选择归档根目录")?;
        let p = PathBuf::from(root);
        let guards = safe::dirs(&p)?;
        ensure!(
            safe::identity(guards.last().unwrap())? == id,
            "归档根目录已被替换，请恢复原目录"
        );
        Ok((p, guards))
    }
    pub fn setting(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .db
            .query_row("SELECT value FROM settings WHERE key=?", [key], |r| {
                r.get(0)
            })
            .optional()?)
    }
    pub fn set_setting(&self, key: &str, value: &str) -> Result<()> {
        self.db.execute(
            "INSERT INTO settings(key,value) VALUES(?,?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, value],
        )?;
        Ok(())
    }
    /// Name and current category of a recorded file, or `None` when it is not
    /// part of the archive any more.
    pub fn file_row(&self, id: &str) -> Result<Option<(String, String)>> {
        Ok(self
            .db
            .query_row("SELECT name,folder FROM files WHERE id=?", [id], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .optional()?)
    }
    pub fn initialize(&self, p: &Path, data: &Path) -> Result<()> {
        ensure!(self.config()?.is_none(), "已初始化，不能直接更换根目录");
        let guards = safe::dirs(p)?;
        let path = fs::canonicalize(p)?;
        let app = fs::canonicalize(data)?;
        ensure!(
            path.parent().is_some() && !path.starts_with(&app) && !app.starts_with(&path),
            "请选择独立的归档文件夹"
        );
        let folder = p.join(INBOX);
        if !folder.exists() {
            fs::create_dir(&folder)?;
        }
        let _inbox = safe::dirs(&folder)?;
        let probe = safe::new_temp(&folder.join(format!(".archivebox-{}.tmp", Uuid::new_v4())))?;
        safe::remove_on_close(&probe)?;
        self.db.execute(
            "INSERT INTO config VALUES(?1,?2)",
            params![
                p.to_str().context("目录名无法显示")?,
                safe::identity(guards.last().unwrap())?
            ],
        )?;
        Ok(())
    }
    pub fn info(&self) -> Result<Info> {
        let root = self.config()?.map(|r| r.0);
        let mut folders = Vec::new();
        if root.is_some() {
            let (p, _guard) = self.root()?;
            for e in fs::read_dir(&p)? {
                let e = e?;
                let n = e.file_name();
                if let Some(n) = n.to_str() {
                    if !n.starts_with('.')
                        && safe::name_ok(n)
                        && e.file_type()?.is_dir()
                        && safe::dirs(&e.path()).is_ok()
                    {
                        folders.push(n.to_owned());
                    }
                }
            }
            folders.sort();
        }
        let missing_folders = self
            .db
            .prepare("SELECT DISTINCT folder FROM files ORDER BY folder")?
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?
            .into_iter()
            .filter(|f| !folders.contains(f))
            .collect();
        let mut q=self.db.prepare("SELECT folder,name,archived_at FROM files ORDER BY archived_at DESC,rowid DESC LIMIT 8")?;
        let recent = q
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<rusqlite::Result<_>>()?;
        let attention = self.db.query_row(
            "SELECT (SELECT count(*) FROM operations WHERE status NOT IN ('committed','failed','undone'))+(SELECT count(*) FROM changes WHERE state IN ('pending','cleanup'))",
            [],
            |r| r.get(0),
        )?;
        Ok(Info {
            root,
            folders,
            missing_folders,
            recent,
            attention,
        })
    }
    fn commit(&mut self, id: &str) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute("INSERT INTO files SELECT id,folder,dest,bytes,fingerprint,unixepoch() FROM operations WHERE id=?1",[id])?;
        tx.execute("UPDATE operations SET status='committed' WHERE id=?1", [id])?;
        tx.commit()?;
        Ok(())
    }
    pub fn batch(&mut self, paths: Vec<PathBuf>, folder: &str) -> Vec<Outcome> {
        paths
            .into_iter()
            .map(|p| {
                let name = p
                    .file_name()
                    .unwrap_or(p.as_os_str())
                    .to_string_lossy()
                    .into_owned();
                match self.copy(&p, folder) {
                    Ok(dest) => Outcome {
                        name,
                        ok: true,
                        detail: dest,
                    },
                    Err(e) => Outcome {
                        name,
                        ok: false,
                        detail: format!("{e:#}"),
                    },
                }
            })
            .collect()
    }
    fn copy(&mut self, source: &Path, folder: &str) -> Result<String> {
        self.no_manager_pending()?;
        ensure!(
            safe::name_ok(folder) && !folder.starts_with('.'),
            "分类名无效"
        );
        let (root, _root) = self.root()?;
        let dir = root.join(folder);
        let _dir = safe::dirs(&dir)?;
        let id = Uuid::new_v4().to_string();
        self.db.execute(
            "INSERT INTO operations(id,source,folder,status) VALUES(?,?,?,'preparing')",
            params![id, source.to_string_lossy(), folder],
        )?;
        let mut temp = None;
        let mut published = false;
        let action = (|| -> Result<String> {
            let name = source
                .file_name()
                .and_then(|n| n.to_str())
                .context("输入不是普通文件")?;
            ensure!(safe::name_ok(name), "文件名不受支持");
            let _parents = safe::dirs(source.parent().context("缺少源目录")?)?;
            let mut src =
                safe::regular(source, false).context("无法读取普通文件（目录、链接或占用）")?;
            ensure!(
                !fs::canonicalize(source)?.starts_with(fs::canonicalize(&root)?),
                "文件已在归档目录内"
            );
            let len = src.metadata()?.len();
            ensure!(
                safe::available(dir.as_os_str())? >= len,
                "目标磁盘可用空间不足"
            );
            temp = Some(safe::new_temp(&dir.join(format!(".archivebox-{id}.tmp")))?);
            let f = temp.as_mut().unwrap();
            let file_id = safe::identity(f)?;
            self.db.execute(
                "UPDATE operations SET status='copying',identity=?1 WHERE id=?2",
                params![file_id, id],
            )?;
            let mut h = Sha256::new();
            let mut count = 0u64;
            let mut buf = vec![0; 128 * 1024];
            loop {
                let n = src.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                f.write_all(&buf[..n])?;
                h.update(&buf[..n]);
                count += n as u64;
                #[cfg(test)]
                tests::crash_at("partial");
            }
            f.sync_all()?;
            let hash = format!("{:x}", h.finalize());
            ensure!(
                len == count && f.metadata()?.len() == len && digest(f)? == hash,
                "复制校验失败"
            );
            for n in 1..=100_000 {
                let dest = renamed(name, n);
                let path = dir.join(&dest);
                if path.try_exists()? {
                    continue;
                }
                self.db.execute(
                    "UPDATE operations SET status='ready',dest=?,bytes=?,fingerprint=? WHERE id=?",
                    params![dest, i64::try_from(len)?, hash, id],
                )?;
                match safe::publish(f, &path) {
                    Ok(()) => {
                        published = true;
                        #[cfg(test)]
                        tests::crash_at("renamed");
                        self.db.execute(
                            "UPDATE operations SET status='published' WHERE id=?",
                            [&id],
                        )?;
                        self.commit(&id)?;
                        return Ok(dest);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(e) => return Err(e.into()),
                }
            }
            Err(anyhow!("重名文件过多"))
        })();
        if let Err(ref e) = action {
            if !published {
                if let Some(ref f) = temp {
                    safe::remove_on_close(f).context("复制失败，临时副本待恢复清理")?;
                }
                self.db.execute(
                    "UPDATE operations SET status='failed',error=? WHERE id=?",
                    params![format!("{e:#}"), id],
                )?;
            }
        }
        action
    }
    pub fn recover(&mut self) -> Result<()> {
        if self.config()?.is_none() {
            return Ok(());
        }
        let (root, _guard) = self.root()?;
        let rows=self.db.prepare("SELECT id,folder,dest,identity,fingerprint,status FROM operations WHERE status IN ('preparing','copying','ready','published')")?
          .query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,String>(4)?,r.get::<_,String>(5)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        for (id, folder, dest, identity, hash, status) in rows {
            if Uuid::parse_str(&id).is_err() || !safe::name_ok(&folder) {
                continue;
            }
            let dir = root.join(folder);
            let Ok(_dirs) = safe::dirs(&dir) else {
                continue;
            };
            if matches!(status.as_str(), "ready" | "published") && safe::name_ok(&dest) {
                if let Ok(mut f) = safe::regular(&dir.join(&dest), false) {
                    if safe::identity(&f)? == identity && digest(&mut f)? == hash {
                        self.commit(&id)?;
                        continue;
                    }
                }
            }
            let tmp = dir.join(format!(".archivebox-{id}.tmp"));
            if tmp.try_exists()? {
                let Ok(f) = safe::regular(&tmp, true) else {
                    continue;
                };
                if identity.is_empty() || safe::identity(&f)? != identity {
                    continue;
                }
                safe::remove_on_close(&f)?;
            } else if matches!(status.as_str(), "ready" | "published") {
                // External changes or inaccessible destination. Keep visible for reconciliation.
                continue;
            }
            self.db.execute(
                "UPDATE operations SET status='failed',error='上次复制中断' WHERE id=?",
                [id],
            )?;
        }
        self.recover_changes()
    }
    fn no_manager_pending(&self) -> Result<()> {
        ensure!(
            !self.db.query_row(
                "SELECT EXISTS(SELECT 1 FROM changes WHERE state='pending')",
                [],
                |r| r.get::<_, bool>(0)
            )?,
            "有中断的分类操作待核对"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests;
