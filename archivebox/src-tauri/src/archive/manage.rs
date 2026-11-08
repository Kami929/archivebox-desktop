use super::*;

#[derive(Serialize)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub archived_at: i64,
    pub updated_at: i64,
    pub available: bool,
    pub can_undo: bool,
}

fn category(name: &str) -> Result<()> {
    ensure!(
        safe::name_ok(name) && !name.starts_with('.'),
        "分类名称无效"
    );
    Ok(())
}

impl Store {
    pub fn entries(&self, folder: &str) -> Result<Vec<Entry>> {
        category(folder)?;
        let (root, _guard) = self.root()?;
        let dir = root.join(folder);
        let guards = safe::dirs(&dir).ok();
        let mut q=self.db.prepare("SELECT f.id,f.name,f.archived_at,coalesce(m.updated_at,f.archived_at),o.identity,m.id IS NULL FROM files f JOIN operations o ON o.id=f.id LEFT JOIN managed m ON m.id=f.id WHERE f.folder=? ORDER BY f.archived_at DESC,f.rowid DESC")?;
        let mut rows = q
            .query_map([folder], |r| {
                let name: String = r.get(1)?;
                let identity: String = r.get(4)?;
                let available = guards.is_some()
                    && safe::name_ok(&name)
                    && safe::regular(&dir.join(&name), false)
                        .and_then(|f| safe::identity(&f))
                        .is_ok_and(|x| x == identity);
                Ok(Entry {
                    id: r.get(0)?,
                    name,
                    archived_at: r.get(2)?,
                    updated_at: r.get(3)?,
                    available,
                    can_undo: r.get(5)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if guards.is_some() {
            let recorded: std::collections::HashSet<_> =
                rows.iter().map(|e| e.name.clone()).collect();
            for item in fs::read_dir(&dir)? {
                let item = item?;
                let Some(name) = item.file_name().to_str().map(str::to_owned) else {
                    continue;
                };
                if !name.starts_with(".archivebox-")
                    && !recorded.contains(&name)
                    && safe::regular(&item.path(), false).is_ok()
                {
                    rows.push(Entry {
                        id: String::new(),
                        name,
                        archived_at: 0,
                        updated_at: 0,
                        available: true,
                        can_undo: false,
                    });
                }
            }
        }
        Ok(rows)
    }
    fn no_pending(&self) -> Result<()> {
        let pending:bool=self.db.query_row("SELECT EXISTS(SELECT 1 FROM changes WHERE state='pending') OR EXISTS(SELECT 1 FROM operations WHERE status NOT IN ('committed','failed','undone'))",[],|r|r.get(0))?;
        ensure!(!pending, "有中断操作待核对，请恢复相关文件后重试");
        Ok(())
    }
    pub fn manage(&mut self, action: &str, key: &str, value: &str) -> Result<()> {
        self.recover()?;
        self.no_pending()?;
        let (root, _root) = self.root()?;
        let folders = self.info()?.folders;
        let existing = |s: &str| -> Result<()> {
            ensure!(folders.iter().any(|f| f == s), "分类不存在或名称已改变");
            Ok(())
        };
        if action == "create" {
            category(value)?;
            ensure!(!self.folder_in_use(value)?, "此名称仍有关联归档记录");
            fs::create_dir(root.join(value)).context("无法新建分类，请检查名称是否已使用")?;
            return Ok(());
        }
        if action == "rename" || action == "empty" {
            existing(key)?;
            ensure!(key != INBOX, "收件箱不能重命名或删除");
            let dir = safe::mutable_dir(&root.join(key))?;
            if action == "empty" {
                ensure!(
                    !self.folder_in_use(key)? && fs::read_dir(root.join(key))?.next().is_none(),
                    "只能删除没有记录和磁盘文件的空分类"
                );
                return safe::remove_on_close(&dir);
            }
            category(value)?;
            ensure!(
                !self.folder_in_use(value)? && !root.join(value).try_exists()?,
                "目标分类已存在或有关联记录"
            );
            return self.change("rename", "", key, "", value, "", &dir, &root.join(value));
        }
        let (folder,name,identity,hash):(String,String,String,String)=self.db.query_row("SELECT f.folder,f.name,o.identity,f.fingerprint FROM files f JOIN operations o ON o.id=f.id WHERE f.id=?",[key],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?)))?;
        existing(&folder)?;
        ensure!(safe::name_ok(&name), "文件名无效");
        let _dir = safe::dirs(&root.join(&folder))?;
        let path = root.join(&folder).join(&name);
        let mut file = safe::regular(&path, matches!(action, "move" | "undo"))?;
        ensure!(
            safe::identity(&file)? == identity,
            "文件已被替换，请核对磁盘内容"
        );
        match action {
            "move" => {
                existing(value)?;
                ensure!(value != folder, "文件已在此分类");
                let target = root.join(value);
                let _target = safe::dirs(&target)?;
                for n in 1..=10000 {
                    let dest = renamed(&name, n);
                    if !target.join(&dest).try_exists()? {
                        return self.change(
                            "move",
                            key,
                            &folder,
                            &name,
                            value,
                            &dest,
                            &file,
                            &target.join(&dest),
                        );
                    }
                }
                anyhow::bail!("同名文件过多")
            }
            "undo" => {
                let dependent: bool = self.db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM managed WHERE id=?)",
                    [key],
                    |r| r.get(0),
                )?;
                ensure!(
                    !dependent && digest(&mut file)? == hash,
                    "副本已被修改或有后续分类操作，请人工核对"
                );
                let temp = format!(".archivebox-undo-{}.tmp", Uuid::new_v4());
                self.change(
                    "undo",
                    key,
                    &folder,
                    &name,
                    &folder,
                    &temp,
                    &file,
                    &root.join(&folder).join(&temp),
                )?;
                drop(file);
                self.recover_changes()
            }
            "reveal" => safe::reveal_document(&path),
            "open" => safe::open_document(&path),
            _ => anyhow::bail!("未知操作"),
        }
    }
    fn folder_in_use(&self, name: &str) -> Result<bool> {
        Ok(self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM files WHERE folder=? COLLATE NOCASE)",
            [name],
            |r| r.get(0),
        )?)
    }
    fn change(
        &mut self,
        kind: &str,
        id: &str,
        src: &str,
        old: &str,
        dst: &str,
        new: &str,
        handle: &File,
        target: &Path,
    ) -> Result<()> {
        let seq = Uuid::new_v4().to_string();
        self.db.execute(
            "INSERT INTO changes VALUES(?,?,?,?,?,?,?,?,'pending')",
            params![seq, kind, id, src, old, dst, new, safe::identity(handle)?],
        )?;
        if let Err(e) = safe::publish(handle, target) {
            self.db
                .execute("UPDATE changes SET state='failed' WHERE seq=?", [&seq])?;
            return Err(e.into());
        }
        #[cfg(test)]
        super::tests::crash_at("management-published");
        self.finish_change(&seq, kind, id, src, dst, new)
    }
    fn finish_change(
        &mut self,
        seq: &str,
        kind: &str,
        id: &str,
        src: &str,
        dst: &str,
        new: &str,
    ) -> Result<()> {
        let tx = self.db.transaction()?;
        let state = match kind {
            "move" => {
                tx.execute(
                    "UPDATE files SET folder=?,name=? WHERE id=?",
                    params![dst, new, id],
                )?;
                tx.execute("INSERT OR REPLACE INTO managed VALUES(?,unixepoch())", [id])?;
                "done"
            }
            "rename" => {
                tx.execute("INSERT OR REPLACE INTO managed SELECT id,unixepoch() FROM files WHERE folder=?",[src])?;
                tx.execute(
                    "UPDATE files SET folder=? WHERE folder=?",
                    params![dst, src],
                )?;
                "done"
            }
            "undo" => {
                tx.execute("DELETE FROM files WHERE id=?", [id])?;
                tx.execute("UPDATE operations SET status='undone' WHERE id=?", [id])?;
                "cleanup"
            }
            _ => anyhow::bail!("未知日志类型"),
        };
        tx.execute(
            "UPDATE changes SET state=? WHERE seq=?",
            params![state, seq],
        )?;
        tx.commit()?;
        Ok(())
    }
    pub(super) fn recover_changes(&mut self) -> Result<()> {
        let (root, _root) = self.root()?;
        let rows=self.db.prepare("SELECT seq,kind,id,src,old,dst,new,identity,state FROM changes WHERE state IN ('pending','cleanup') ORDER BY rowid")?.query_map([],|r|Ok([r.get::<_,String>(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get(6)?,r.get(7)?,r.get(8)?]))?.collect::<rusqlite::Result<Vec<_>>>()?;
        for [seq, kind, id, src, old, dst, new, identity, state] in rows {
            category(&src)?;
            category(&dst)?;
            let probe = |folder: &str, name: &str| -> Result<File> {
                if kind == "rename" {
                    return safe::mutable_dir(&root.join(folder));
                }
                ensure!(safe::name_ok(name), "日志文件名无效");
                safe::regular(&root.join(folder).join(name), true)
            };
            let _guards = if kind == "rename" {
                vec![]
            } else {
                let Ok(g) = safe::dirs(&root.join(&dst)) else {
                    continue;
                };
                g
            };
            if let Ok(f) = probe(&dst, &new) {
                if safe::identity(&f)? != identity {
                    continue;
                }
                if state == "pending" {
                    self.finish_change(&seq, &kind, &id, &src, &dst, &new)?
                }
                if kind == "undo" {
                    let hash: String = self.db.query_row(
                        "SELECT fingerprint FROM operations WHERE id=?",
                        [&id],
                        |r| r.get(0),
                    )?;
                    if digest(&mut f.try_clone()?)? != hash {
                        continue;
                    }
                    safe::remove_on_close(&f)?;
                    drop(f);
                    self.db
                        .execute("UPDATE changes SET state='done' WHERE seq=?", [seq])?;
                }
            } else if state == "cleanup" && !root.join(&dst).join(&new).try_exists()? {
                self.db
                    .execute("UPDATE changes SET state='done' WHERE seq=?", [seq])?;
            } else if state == "pending" {
                let _src = if kind == "rename" {
                    vec![]
                } else {
                    let Ok(g) = safe::dirs(&root.join(&src)) else {
                        continue;
                    };
                    g
                };
                if probe(&src, &old)
                    .and_then(|f| safe::identity(&f))
                    .is_ok_and(|x| x == identity)
                {
                    self.db
                        .execute("UPDATE changes SET state='failed' WHERE seq=?", [seq])?;
                }
            }
        }
        Ok(())
    }
}
