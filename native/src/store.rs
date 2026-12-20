//! Local cache only. Passwords and OAuth tokens are exclusively in the OS vault.
use crate::model::*;
use rusqlite::{params, Connection, OptionalExtension};
use std::path::Path;
pub struct Store {
    db: Connection,
}
impl Store {
    pub fn open(path: &Path) -> Res<Self> {
        let db = Connection::open(path).map_err(err)?;
        db.busy_timeout(std::time::Duration::from_secs(3))
            .map_err(err)?;
        db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL; PRAGMA secure_delete=ON;
          CREATE TABLE IF NOT EXISTS accounts (id TEXT PRIMARY KEY, config TEXT NOT NULL);
          CREATE TABLE IF NOT EXISTS folders(account TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,name TEXT NOT NULL,label TEXT NOT NULL,kind TEXT NOT NULL,PRIMARY KEY(account,name));
          CREATE TABLE IF NOT EXISTS messages(id INTEGER PRIMARY KEY AUTOINCREMENT,account TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE, folder TEXT NOT NULL,validity TEXT NOT NULL,uid TEXT NOT NULL,sender TEXT NOT NULL,reply_to TEXT NOT NULL,recipients TEXT NOT NULL,subject TEXT NOT NULL,date TEXT NOT NULL,stamp INTEGER NOT NULL, unread INTEGER NOT NULL,starred INTEGER NOT NULL,size INTEGER NOT NULL,message_id TEXT NOT NULL,refs TEXT NOT NULL,raw BLOB, UNIQUE(account,folder,validity,uid));
          CREATE INDEX IF NOT EXISTS messages_folder ON messages(account,folder,stamp DESC,id DESC);
          CREATE TABLE IF NOT EXISTS drafts(id TEXT PRIMARY KEY,account TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,config TEXT NOT NULL,stamp INTEGER NOT NULL);
          CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY,value TEXT NOT NULL);").map_err(err)?;
        Ok(Self { db })
    }
    pub fn accounts(&self) -> Res<Vec<Account>> {
        let mut q = self
            .db
            .prepare("SELECT config FROM accounts ORDER BY rowid")
            .map_err(err)?;
        let rows = q.query_map([], |r| r.get::<_, String>(0)).map_err(err)?;
        rows.map(|r| serde_json::from_str(&r.map_err(err)?).map_err(err))
            .collect()
    }
    pub fn save_account(&self, a: &Account) -> Res<()> {
        self.db.execute("INSERT INTO accounts VALUES(?1,?2) ON CONFLICT(id) DO UPDATE SET config=excluded.config",params![a.id,serde_json::to_string(a).map_err(err)?]).map_err(err)?;
        Ok(())
    }
    pub fn delete_account(&self, id: &str) -> Res<()> {
        self.db
            .execute("DELETE FROM accounts WHERE id=?1", [id])
            .map_err(err)?;
        Ok(())
    }
    pub fn folders(&self, id: &str) -> Res<Vec<Folder>> {
        let mut q=self.db.prepare("SELECT name,label,kind FROM folders WHERE account=?1 ORDER BY CASE kind WHEN 'inbox' THEN 0 WHEN 'sent' THEN 1 WHEN 'drafts' THEN 2 WHEN 'archive' THEN 3 WHEN 'trash' THEN 5 ELSE 4 END,label COLLATE NOCASE").map_err(err)?;
        let rows = q
            .query_map([id], |r| {
                Ok(Folder {
                    name: r.get(0)?,
                    label: r.get(1)?,
                    kind: r.get(2)?,
                })
            })
            .map_err(err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(err)
    }
    pub fn merge(&mut self, page: &SyncPage, protocol: &str) -> Res<()> {
        let tx = self.db.transaction().map_err(err)?;
        for f in &page.folders {
            tx.execute("INSERT INTO folders VALUES(?1,?2,?3,?4) ON CONFLICT(account,name) DO UPDATE SET label=excluded.label,kind=excluded.kind",params![page.account,f.name,f.label,f.kind]).map_err(err)?;
        }
        // Never reuse a UID after UIDVALIDITY changes.
        tx.execute(
            "DELETE FROM messages WHERE account=?1 AND folder=?2 AND validity<>?3",
            params![page.account, page.folder, page.validity],
        )
        .map_err(err)?;
        if protocol == "imap" && page.offset == 0 {
            // Reconcile exactly the window fetched. Cached older pages remain browsable.
            if let Some(min) = page
                .rows
                .iter()
                .filter_map(|m| m.uid.parse::<i64>().ok())
                .min()
            {
                let present = page
                    .rows
                    .iter()
                    .map(|m| m.uid.as_str())
                    .collect::<std::collections::HashSet<_>>();
                let stale = {
                    let mut q=tx.prepare("SELECT uid FROM messages WHERE account=?1 AND folder=?2 AND validity=?3 AND CAST(uid AS INTEGER)>=?4").map_err(err)?;
                    let rows = q
                        .query_map(
                            params![page.account, page.folder, page.validity, min],
                            |r| r.get::<_, String>(0),
                        )
                        .map_err(err)?;
                    rows.collect::<Result<Vec<_>, _>>().map_err(err)?
                };
                for uid in stale {
                    if !present.contains(uid.as_str()) {
                        tx.execute("DELETE FROM messages WHERE account=?1 AND folder=?2 AND validity=?3 AND uid=?4",params![page.account,page.folder,page.validity,uid]).map_err(err)?;
                    }
                }
            } else if page.total == 0 {
                tx.execute(
                    "DELETE FROM messages WHERE account=?1 AND folder=?2",
                    params![page.account, page.folder],
                )
                .map_err(err)?;
            }
        }
        for m in &page.rows {
            // POP3 has no flags: keep local read/star state and local-trash state.
            let sql = if protocol == "pop3" {
                "INSERT OR IGNORE INTO messages(account,folder,validity,uid,sender,reply_to,recipients,subject,date,stamp,unread,starred,size,message_id,refs) SELECT ?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15 WHERE NOT EXISTS(SELECT 1 FROM messages WHERE account=?1 AND validity=?3 AND uid=?4)"
            } else {
                "INSERT INTO messages(account,folder,validity,uid,sender,reply_to,recipients,subject,date,stamp,unread,starred,size,message_id,refs) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15) ON CONFLICT(account,folder,validity,uid) DO UPDATE SET unread=excluded.unread,starred=excluded.starred,size=excluded.size"
            };
            tx.execute(
                sql,
                params![
                    m.account,
                    m.folder,
                    m.validity,
                    m.uid,
                    m.sender,
                    m.reply_to,
                    m.recipients,
                    m.subject,
                    m.date,
                    m.timestamp,
                    m.unread,
                    m.starred,
                    m.size,
                    m.message_id,
                    m.references
                ],
            )
            .map_err(err)?;
        }
        tx.commit().map_err(err)?;
        Ok(())
    }
    const COLS:&'static str="id,account,folder,validity,uid,sender,reply_to,recipients,subject,date,stamp,unread,starred,size,message_id,refs";
    fn row(r: &rusqlite::Row) -> rusqlite::Result<Summary> {
        Ok(Summary {
            id: r.get(0)?,
            account: r.get(1)?,
            folder: r.get(2)?,
            validity: r.get(3)?,
            uid: r.get(4)?,
            sender: r.get(5)?,
            reply_to: r.get(6)?,
            recipients: r.get(7)?,
            subject: r.get(8)?,
            date: r.get(9)?,
            timestamp: r.get(10)?,
            unread: r.get(11)?,
            starred: r.get(12)?,
            size: r.get(13)?,
            message_id: r.get(14)?,
            references: r.get(15)?,
        })
    }
    pub fn list(
        &self,
        account: &str,
        folder: &str,
        search: &str,
        filter: &str,
        limit: usize,
    ) -> Res<Vec<Summary>> {
        let sql=format!("SELECT {} FROM messages WHERE (?1='' OR account=?1) AND ((?2=':unified' AND folder='INBOX') OR (?2=':starred' AND starred=1 AND folder<>':local-trash') OR folder=?2) AND (?3='' OR instr(lower(subject),lower(?3))>0 OR instr(lower(sender),lower(?3))>0 OR instr(lower(recipients),lower(?3))>0) AND (?4<>'unread' OR unread=1) ORDER BY stamp DESC,id DESC LIMIT ?5",Self::COLS);
        let mut q = self.db.prepare(&sql).map_err(err)?;
        let rows = q
            .query_map(
                params![account, folder, search, filter, limit as i64],
                Self::row,
            )
            .map_err(err)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(err)
    }
    pub fn message(&self, id: i64) -> Res<Summary> {
        self.db
            .query_row(
                &format!("SELECT {} FROM messages WHERE id=?1", Self::COLS),
                [id],
                Self::row,
            )
            .map_err(err)
    }
    pub fn raw(&self, id: i64) -> Res<Option<Vec<u8>>> {
        self.db
            .query_row("SELECT raw FROM messages WHERE id=?1", [id], |r| r.get(0))
            .map_err(err)
    }
    pub fn set_raw(&self, id: i64, raw: &[u8]) -> Res<()> {
        if raw.len() > MAX_MESSAGE {
            return Err("El mensaje supera el límite local de 20 MB.".into());
        }
        self.db
            .execute("UPDATE messages SET raw=?2 WHERE id=?1", params![id, raw])
            .map_err(err)?;
        Ok(())
    }
    pub fn flags(&self, id: i64, unread: bool, starred: bool) -> Res<()> {
        self.db
            .execute(
                "UPDATE messages SET unread=?2,starred=?3 WHERE id=?1",
                params![id, unread, starred],
            )
            .map_err(err)?;
        Ok(())
    }
    pub fn remove(&self, id: i64) -> Res<()> {
        self.db
            .execute("DELETE FROM messages WHERE id=?1", [id])
            .map_err(err)?;
        Ok(())
    }
    pub fn local_move(&self, id: i64, folder: &str) -> Res<()> {
        self.db
            .execute(
                "UPDATE messages SET folder=?2 WHERE id=?1",
                params![id, folder],
            )
            .map_err(err)?;
        Ok(())
    }
    pub fn sent(&self, account: &Account, raw: &[u8], draft: &Draft) -> Res<()> {
        self.db.execute("INSERT INTO messages(account,folder,validity,uid,sender,reply_to,recipients,subject,date,stamp,unread,starred,size,message_id,refs,raw) VALUES(?1,':local-sent','local',?2,'','','','','',?3,0,0,?4,'','',?5)",params![account.id,uuid::Uuid::new_v4().to_string(),chrono::Utc::now().timestamp(),raw.len(),raw]).map_err(err)?;
        let id = self.db.last_insert_rowid();
        self.db
            .execute(
                "UPDATE messages SET sender=?2,recipients=?3,subject=?4,date=?5 WHERE id=?1",
                params![
                    id,
                    account.email,
                    draft.to,
                    draft.subject,
                    chrono::Local::now().format("%Y-%m-%d %H:%M").to_string()
                ],
            )
            .map_err(err)?;
        Ok(())
    }
    pub fn draft(&self, d: &Draft) -> Res<()> {
        self.db.execute("INSERT INTO drafts VALUES(?1,?2,?3,?4) ON CONFLICT(id) DO UPDATE SET config=excluded.config,stamp=excluded.stamp",params![d.id,d.account,serde_json::to_string(d).map_err(err)?,chrono::Utc::now().timestamp()]).map_err(err)?;
        Ok(())
    }
    pub fn drafts(&self, account: &str) -> Res<Vec<Draft>> {
        let mut q = self
            .db
            .prepare(
                "SELECT config FROM drafts WHERE ?1='' OR account=?1 ORDER BY stamp DESC LIMIT 200",
            )
            .map_err(err)?;
        let r = q
            .query_map([account], |r| r.get::<_, String>(0))
            .map_err(err)?;
        r.map(|v| serde_json::from_str(&v.map_err(err)?).map_err(err))
            .collect()
    }
    pub fn remove_draft(&self, id: &str) -> Res<()> {
        self.db
            .execute("DELETE FROM drafts WHERE id=?1", [id])
            .map_err(err)?;
        Ok(())
    }
    pub fn unread(&self, account: &str, folder: &str) -> usize {
        self.db.query_row("SELECT COUNT(*) FROM messages WHERE unread=1 AND (?1='' OR account=?1) AND folder=?2",params![account,folder],|r|r.get::<_,i64>(0)).unwrap_or(0) as usize
    }
    pub fn known_pop(&self, account: &str) -> std::collections::HashSet<String> {
        let Ok(mut q) = self
            .db
            .prepare("SELECT uid FROM messages WHERE account=?1 AND validity='pop3'")
        else {
            return Default::default();
        };
        let Ok(rows) = q.query_map([account], |r| r.get::<_, String>(0)) else {
            return Default::default();
        };
        rows.filter_map(Result::ok).collect()
    }
    pub fn preferences(&self) -> Preferences {
        self.db
            .query_row(
                "SELECT value FROM settings WHERE key='preferences'",
                [],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or_default()
    }
    pub fn save_preferences(&self, p: &Preferences) -> Res<()> {
        self.db.execute("INSERT INTO settings VALUES('preferences',?1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",[serde_json::to_string(p).map_err(err)?]).map_err(err)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn account(n: &str) -> Account {
        let mut a = Account::preset("manual", "imap");
        a.name = n.into();
        a.email = format!("{n}@example.com");
        a
    }
    fn message(a: &Account, valid: &str, uid: &str, subject: &str) -> Summary {
        Summary {
            account: a.id.clone(),
            folder: "INBOX".into(),
            validity: valid.into(),
            uid: uid.into(),
            subject: subject.into(),
            unread: true,
            timestamp: 1000 + uid.parse::<i64>().unwrap_or(1),
            ..Default::default()
        }
    }
    fn page(a: &Account, valid: &str, rows: Vec<Summary>) -> SyncPage {
        SyncPage {
            account: a.id.clone(),
            folder: "INBOX".into(),
            validity: valid.into(),
            total: rows.len(),
            rows,
            folders: vec![Folder {
                name: "INBOX".into(),
                label: "Inbox".into(),
                kind: "inbox".into(),
            }],
            ..Default::default()
        }
    }
    #[test]
    fn unified_dedup_uidvalidity_flags_search() {
        let mut s = Store::open(Path::new(":memory:")).unwrap();
        let a = account("personal");
        let b = account("work");
        s.save_account(&a).unwrap();
        s.save_account(&b).unwrap();
        let p = page(
            &a,
            "10",
            vec![
                message(&a, "10", "1", "Invoice"),
                message(&a, "10", "2", "Holiday"),
            ],
        );
        s.merge(&p, "imap").unwrap();
        s.merge(&p, "imap").unwrap();
        s.merge(
            &page(&b, "5", vec![message(&b, "5", "1", "Meeting")]),
            "imap",
        )
        .unwrap();
        assert_eq!(s.list("", ":unified", "", "", 100).unwrap().len(), 3);
        let rows = s.list("", ":unified", "invoice", "", 100).unwrap();
        assert_eq!(rows.len(), 1);
        let id = rows[0].id;
        s.set_raw(id, b"hello").unwrap();
        s.flags(id, false, true).unwrap();
        assert_eq!(s.list("", ":starred", "", "", 100).unwrap().len(), 1);
        s.merge(&p, "imap").unwrap();
        assert_eq!(s.raw(id).unwrap().unwrap(), b"hello");
        s.merge(
            &page(&a, "11", vec![message(&a, "11", "1", "New message")]),
            "imap",
        )
        .unwrap();
        assert!(s.message(id).is_err());
        assert_eq!(s.list("", ":unified", "", "", 100).unwrap().len(), 2);
        s.delete_account(&b.id).unwrap();
        assert_eq!(s.list("", ":unified", "", "", 100).unwrap().len(), 1);
    }
    #[test]
    fn pop_does_not_restore_local_trash_or_flags() {
        let mut s = Store::open(Path::new(":memory:")).unwrap();
        let a = account("pop");
        s.save_account(&a).unwrap();
        let p = page(&a, "pop3", vec![message(&a, "pop3", "uid-1", "Test")]);
        s.merge(&p, "pop3").unwrap();
        let id = s.list("", ":unified", "", "", 100).unwrap()[0].id;
        s.flags(id, false, true).unwrap();
        s.merge(&p, "pop3").unwrap();
        assert!(!s.message(id).unwrap().unread);
        assert!(s.message(id).unwrap().starred);
        s.local_move(id, LOCAL_TRASH).unwrap();
        s.merge(&p, "pop3").unwrap();
        assert!(s.list("", ":unified", "", "", 100).unwrap().is_empty());
        assert_eq!(s.list("", LOCAL_TRASH, "", "", 100).unwrap().len(), 1);
        assert!(s.known_pop(&a.id).contains("uid-1"));
    }
    #[test]
    fn local_draft_and_sent_are_isolated() {
        let s = Store::open(Path::new(":memory:")).unwrap();
        let a = account("a");
        s.save_account(&a).unwrap();
        let d = Draft {
            id: "draft".into(),
            account: a.id.clone(),
            to: "recipient@example.com".into(),
            subject: "Test".into(),
            body: "hola".into(),
            ..Default::default()
        };
        s.draft(&d).unwrap();
        assert_eq!(s.drafts(&a.id).unwrap()[0].body, "hola");
        s.sent(&a, b"From: a@example.com\r\n\r\nHola", &d).unwrap();
        assert_eq!(
            s.list("", LOCAL_SENT, "", "", 100).unwrap()[0].subject,
            "Test"
        );
        s.remove_draft(&d.id).unwrap();
        assert!(s.drafts("").unwrap().is_empty());
    }
}
