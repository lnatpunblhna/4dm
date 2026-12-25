//! Persistent community API. A request never trusts a client-supplied actor ID.
//! Foreign keys, authorization and mutations share one SQLite transaction.
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier, password_hash::SaltString};
use base64::{Engine, engine::general_purpose::STANDARD};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    time::Instant,
};
use std::{io, path::Path, sync::Mutex};
use uuid::Uuid;

type Id = i64;
pub const REACTIONS: [&str; 8] = ["👍", "❤️", "😂", "🎉", "🔥", "👏", "👀", "✅"];
type Result<T> = std::result::Result<T, Error>;
#[derive(Debug)]
enum Error {
    Client(&'static str),
    Database(rusqlite::Error),
}
impl From<rusqlite::Error> for Error {
    fn from(err: rusqlite::Error) -> Self {
        Self::Database(err)
    }
}
use Error::Client;
mod groups;
mod inbox;
mod live;
pub use groups::permissions;
use groups::{allow, channel_rights, rights};
use permissions as perm;

/// Channel-wide restrictions, independent of a member's permission to join.
pub mod voice_rules {
    pub const EFFECTS: i64 = 1;
    pub const SCREEN: i64 = 2;
    pub const SYSTEM: i64 = 4;
    pub const ALL: i64 = EFFECTS | SCREEN | SYSTEM;
}

fn save_voice_rules(db: &Connection, channel: Id, q: &Value) -> Result<()> {
    let Some(value) = q.get("voice_restrictions") else {
        return Ok(());
    };
    let disabled = value
        .as_i64()
        .filter(|v| (0..=voice_rules::ALL).contains(v))
        .ok_or(Client("无效的语音频道权限"))?;
    if db.execute(
        "INSERT INTO voice_restrictions(channel,disabled)
         SELECT id,?2 FROM channels WHERE id=?1 AND kind='voice'
         ON CONFLICT(channel) DO UPDATE SET disabled=excluded.disabled",
        [channel, disabled],
    )? == 0
    {
        return Err(Client("只能为语音频道设置通话权限"));
    }
    Ok(())
}

fn id(q: &Value, k: &str) -> Result<Id> {
    q[k].as_i64().filter(|v| *v > 0).ok_or(Client("无效的编号"))
}
fn field<'a>(q: &'a Value, k: &str) -> Result<&'a str> {
    q[k].as_str().ok_or(Client("缺少必填信息"))
}
fn label(q: &Value, k: &str, max: usize) -> Result<String> {
    let s = field(q, k)?.trim();
    if s.is_empty() || s.chars().count() > max || s.contains(char::is_control) {
        return Err(Client("名称为空、过长或包含控制字符"));
    }
    Ok(s.to_owned())
}
fn list<P: rusqlite::Params>(
    db: &Connection,
    sql: &str,
    args: P,
    row: impl FnMut(&rusqlite::Row<'_>) -> rusqlite::Result<Value>,
) -> Result<Value> {
    let mut s = db.prepare_cached(sql)?;
    let items = s
        .query_map(args, row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(item_page(items))
}
fn item_page(items: Vec<Value>) -> Value {
    // Move the existing rows into the response while holding the database lock.
    // Serializing the array again would copy all message bodies and avatar data.
    let mut page = json!({});
    page["items"] = Value::Array(items);
    page
}
fn digest(key: &str) -> Vec<u8> {
    Sha256::digest(key.as_bytes()).to_vec()
}
fn invite() -> String {
    Uuid::new_v4().simple().to_string()
}

fn community_invite(db: &Connection, q: &Value, server: Option<Id>) -> Result<String> {
    let code = match q.get("invite") {
        None => return Ok(invite()),
        Some(Value::String(s)) => s.trim(),
        _ => return Err(Client("邀请码必须是文本")),
    };
    if code.is_empty() {
        return Ok(invite());
    }
    if !(4..=24).contains(&code.len())
        || !code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(Client("邀请码需为 4–24 位，只能用英文字母、数字、- 和 _"));
    }
    let code = code.to_ascii_lowercase();
    let active: Option<Id> = db
        .query_row("SELECT id FROM servers WHERE invite=?", [&code], |r| {
            r.get(0)
        })
        .optional()?;
    if active.is_some() && active == server {
        return Err(Client("新邀请码与当前邀请码相同"));
    }
    if active.is_some()
        || db.query_row(
            "SELECT EXISTS(SELECT 1 FROM retired_invites WHERE invite=? AND server IS NOT ?)",
            params![code, server],
            |r| r.get::<_, bool>(0),
        )?
    {
        return Err(Client("该邀请码已被占用，请换一个"));
    }
    Ok(code)
}

fn password_field<'a>(q: &'a Value, key: &str) -> Result<&'a str> {
    let password = field(q, key)?;
    if !(8..=128).contains(&password.chars().count()) || password.trim().is_empty() {
        return Err(Client("密码长度应为 8 到 128 个字符"));
    }
    Ok(password)
}

fn hash_password(password: &str) -> Result<String> {
    let salt = SaltString::encode_b64(Uuid::new_v4().as_bytes())
        .map_err(|_| Client("账号服务暂不可用"))?;
    Ok(Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .map_err(|_| Client("账号服务暂不可用"))?
        .to_string())
}

fn verify_password(password: &str, hash: &str) -> Result<()> {
    let parsed = PasswordHash::new(hash).map_err(|_| Client("账号服务暂不可用"))?;
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .map_err(|_| Client("用户名或密码错误"))
}

pub struct Social {
    pub(crate) registration: bool,
    pub(crate) calls: crate::api::Calls,
    db: Mutex<Connection>,
    // Never keep the database locked while hashing. Bound concurrent Argon2 memory.
    auth: Mutex<()>,
    activity: Mutex<HashMap<Vec<u8>, (Id, Instant)>>,
    live: live::Changes,
}
impl Social {
    pub fn open(path: &Path) -> io::Result<Self> {
        let db = Connection::open(path).map_err(io::Error::other)?;
        let version: i64 = db
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(io::Error::other)?;
        let upgrade_groups = version < 3
            && db.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='role_groups')",
                [],
                |r| r.get::<_, bool>(0),
            ).map_err(io::Error::other)?;
        db.execute_batch(include_str!("schema.sql"))
            .map_err(io::Error::other)?;
        // On first upgrade, do not badge the entire existing history as new.
        if version < 2 {
            db.execute_batch(
                "BEGIN IMMEDIATE;
                 INSERT OR IGNORE INTO channel_reads(reader,channel,last_id)
                 SELECT m.user,c.id,coalesce((SELECT max(id) FROM messages WHERE channel=c.id),0)
                 FROM memberships m JOIN channels c ON c.server=m.server;
                 INSERT OR IGNORE INTO dm_reads(reader,peer,last_id)
                 SELECT recipient,sender,max(id) FROM messages WHERE recipient IS NOT NULL
                 GROUP BY recipient,sender;
                 PRAGMA user_version=2;
                 COMMIT;",
            )
            .map_err(io::Error::other)?;
        }
        if upgrade_groups {
            // Widen the permission check without cascading deletes to assigned_groups.
            db.execute_batch(
                "PRAGMA foreign_keys=OFF;
                 BEGIN IMMEDIATE;
                 CREATE TABLE role_groups_v3 (
                     id INTEGER PRIMARY KEY AUTOINCREMENT,
                     server INTEGER NOT NULL REFERENCES servers ON DELETE CASCADE,
                     name TEXT NOT NULL COLLATE NOCASE,
                     permissions INTEGER NOT NULL CHECK(permissions BETWEEN 0 AND 2047),
                     UNIQUE(server,name), UNIQUE(server,id)
                 );
                 INSERT INTO role_groups_v3 SELECT id,server,name,permissions FROM role_groups;
                 UPDATE sqlite_sequence SET seq=max(seq,coalesce(
                     (SELECT seq FROM sqlite_sequence WHERE name='role_groups'),0))
                     WHERE name='role_groups_v3';
                 DROP TABLE role_groups;
                 ALTER TABLE role_groups_v3 RENAME TO role_groups;
                 PRAGMA user_version=3;
                 COMMIT;
                 PRAGMA foreign_keys=ON;",
            )
            .map_err(io::Error::other)?;
        } else if version < 3 {
            db.pragma_update(None, "user_version", 3)
                .map_err(io::Error::other)?;
        }
        Ok(Self {
            registration: true,
            db: Mutex::new(db),
            auth: Mutex::new(()),
            activity: Default::default(),
            live: Default::default(),
            calls: Default::default(),
        })
    }
    pub fn request(&self, q: Value) -> Value {
        match self.dispatch(&q) {
            Ok(v) => v,
            Err(Client(text)) => json!({"error":text}),
            Err(Error::Database(err)) => {
                eprintln!("SQLite operation failed: {err}");
                json!({"error":"数据库操作失败"})
            }
        }
    }
    fn dispatch(&self, q: &Value) -> Result<Value> {
        let op = field(q, "op")?;
        if op == "hello" {
            return Ok(
                json!({"version":env!("CARGO_PKG_VERSION"),"registration":self.registration,"message_tools":true,
                "message_collections":true,"reactions":REACTIONS,"direct_calls":true,"profiles":true,"role_groups":true,"inbox":true,"threads":true,"send_receipts":true,"account_controls":true,"custom_invites":true,"community_edits":true,"voice_rules":true}),
            );
        }
        if op == "register" && !self.registration {
            return Err(Client("此服务端已关闭注册"));
        }
        if matches!(op, "register" | "login") {
            return self.authenticate(q, op == "register");
        }
        let key = digest(field(q, "token")?);
        if op == "change_password" {
            return self.change_password(q, &key);
        }
        let mut db = self.db.lock().map_err(|_| Client("服务暂不可用"))?;
        let tx = db.transaction()?;
        let me: Id = tx
            .query_row(
                "SELECT user FROM sessions WHERE digest=? AND expires>unixepoch()",
                [&key],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(Client("登录已过期，请重新登录"))?;
        let changed = live::mutation(&tx, me, op, q)?;
        let mut out = match op {
            "inbox" => inbox::page(&tx, me, q)?,
            "set_avatar" => {
                if q.get("pixels").is_some_and(Value::is_null) {
                    tx.execute("DELETE FROM avatars WHERE user=?", [me])?;
                } else {
                    let pixels = field(q, "pixels")?;
                    if pixels.len() != 49152 {
                        return Err(Client("头像尺寸不正确"));
                    }
                    let rgba = STANDARD.decode(pixels).map_err(|_| Client("无效头像"))?;
                    if rgba.len() != 96 * 96 * 4 {
                        return Err(Client("无效头像"));
                    }
                    tx.execute(
                        "INSERT OR REPLACE INTO avatars(user,revision,pixels) VALUES(?,?,?)",
                        params![me, invite(), rgba],
                    )?;
                }
                json!({"ok":true})
            }
            "avatars" => {
                let ids = q["ids"]
                    .as_array()
                    .filter(|a| a.len() <= 100)
                    .ok_or(Client("一次最多加载 100 个头像"))?;
                if ids.iter().any(|v| v.as_i64().is_none_or(|id| id <= 0)) {
                    return Err(Client("头像编号无效"));
                }
                list(
                    &tx,
                    "SELECT a.user,a.revision,a.pixels FROM avatars a
                    WHERE a.user IN (SELECT value FROM json_each(?1)) AND
                     (a.user=?2 OR EXISTS(SELECT 1 FROM friends WHERE accepted=1 AND
                      ((sender=?2 AND recipient=a.user) OR (recipient=?2 AND sender=a.user)))
                     OR EXISTS(SELECT 1 FROM memberships x JOIN memberships y ON x.server=y.server
                       WHERE x.user=?2 AND y.user=a.user))",
                    params![q["ids"].to_string(), me],
                    |r| {
                        Ok(json!({"id":r.get::<_,Id>(0)?,
                    "avatar":r.get::<_,String>(1)?,"pixels":STANDARD.encode(r.get::<_,Vec<u8>>(2)?)}))
                    },
                )?
            }
            "logout_others" => {
                let count = tx.execute(
                    "DELETE FROM sessions WHERE user=? AND digest<>?",
                    params![me, key],
                )?;
                json!({"revoked":count})
            }
            "logout" => {
                tx.execute("DELETE FROM sessions WHERE digest=?", [&key])?;
                json!({"ok":true})
            }
            "add_friend" | "accept_friend" | "remove_friend" | "friends" => {
                friends(&tx, me, op, q)?
            }
            "send" | "messages" | "download" | "delete_message" | "edit_message" | "mark_read"
            | "set_pin" | "set_bookmark" | "set_reaction" => messages(&tx, me, op, q)?,
            "channels" => {
                let mut channels = community(&tx, me, op, q)?;
                self.calls.roster(&mut channels);
                channels
            }
            "web_join" | "web_leave" | "web_signal" | "web_poll" | "web_decline" | "rtc_join"
            | "rtc_leave" | "rtc_signal" | "rtc_poll" | "rtc_decline" => {
                let auth = if !q["user"].is_null() {
                    if !q["channel"].is_null() {
                        return Err(Client("请选择一个通话目标"));
                    }
                    let other = id(q, "user")?;
                    require_friend(&tx, me, other)?;
                    let name: String =
                        tx.query_row("SELECT name FROM users WHERE id=?", [me], |r| r.get(0))?;
                    json!({"server":0,"channel":other,"id":me,"name":name})
                } else {
                    community(&tx, me, "voice_auth", q)?
                };
                self.calls.rtc(auth, &key, q)
            }
            _ => community(&tx, me, op, q)?,
        };
        if matches!(op, "members" | "friends" | "servers" | "logout") {
            let mut activity = self.activity.lock().unwrap();
            activity.retain(|_, (_, seen)| seen.elapsed().as_secs() < 20);
            if op == "logout" {
                activity.remove(&key);
            } else {
                activity.insert(key.clone(), (me, Instant::now()));
            }
            if matches!(op, "members" | "friends") {
                let online: HashSet<Id> = activity.values().map(|(uid, _)| *uid).collect();
                for item in out["items"].as_array_mut().into_iter().flatten() {
                    if op == "members" || item["status"] == "friend" {
                        let uid = id(item, "id")?;
                        item["online"] = json!(online.contains(&uid));
                    }
                }
                if op == "friends" {
                    let avatar: Option<String> = tx
                        .query_row("SELECT revision FROM avatars WHERE user=?", [me], |r| {
                            r.get(0)
                        })
                        .optional()?;
                    out["me"] = json!({"id":me,"avatar":avatar,"online":true});
                    self.calls.incoming(me, &mut out);
                }
            }
        }
        let revoked = if matches!(op, "save_group" | "assign_group") {
            groups::blocked_voice(&tx, id(q, "server")?)?
        } else {
            Vec::new()
        };
        tx.commit()?;
        if let Some(history) = changed
            && out["duplicate"] != true
        {
            self.live.notify(history);
        }
        if op == "logout_others" {
            self.activity
                .lock()
                .unwrap()
                .retain(|k, (id, _)| *id != me || k == &key);
            self.calls.revoke(op, q, me, &key);
        }
        for uid in revoked {
            self.calls
                .revoke("kick", &json!({"server":q["server"],"user":uid}), me, &key);
        }
        if matches!(
            op,
            "kick" | "leave_server" | "delete_channel" | "logout" | "remove_friend"
        ) {
            self.calls.revoke(op, q, me, &key);
        }
        Ok(out)
    }
    fn change_password(&self, q: &Value, key: &[u8]) -> Result<Value> {
        let current = password_field(q, "password")?;
        let new = password_field(q, "new_password")?;
        if current == new {
            return Err(Client("新密码不能与当前密码相同"));
        }
        // Serialize with login, but release the DB during both Argon2 operations.
        let _guard = self.auth.lock().map_err(|_| Client("登录服务暂不可用"))?;
        let expired = || Client("登录已过期，请重新登录");
        let (me, hash): (Id, String) = self
            .db
            .lock()
            .map_err(|_| Client("服务暂不可用"))?
            .query_row(
                "SELECT id,password_hash FROM users JOIN sessions ON user=id
                        WHERE digest=? AND expires>unixepoch()",
                [key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or_else(expired)?;
        verify_password(current, &hash)?;
        let replacement = hash_password(new)?;
        let mut db = self.db.lock().map_err(|_| Client("服务暂不可用"))?;
        let tx = db.transaction()?;
        // A logout may have completed while the password was being hashed.
        if tx.execute("UPDATE users SET password_hash=? WHERE id=? AND password_hash=?
                       AND id IN (SELECT user FROM sessions WHERE digest=? AND expires>unixepoch())",
                       params![replacement,me,hash,key])? != 1 {
            return Err(expired());
        }
        tx.execute("DELETE FROM sessions WHERE user=?", [me])?;
        tx.commit()?;
        self.activity.lock().unwrap().retain(|_, (id, _)| *id != me);
        self.calls.revoke("change_password", q, me, key);
        Ok(json!({"ok":true}))
    }
    fn authenticate(&self, q: &Value, register: bool) -> Result<Value> {
        let username = label(q, "name", 24)?;
        let password = password_field(q, "password")?;
        let _guard = self.auth.lock().map_err(|_| Client("登录服务暂不可用"))?;
        let existing: Option<(Id, String, String)> = self
            .db
            .lock()
            .map_err(|_| Client("服务暂不可用"))?
            .query_row(
                "SELECT id,name,password_hash FROM users WHERE name=?",
                [&username],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let new_hash = if register {
            if existing.is_some() {
                return Err(Client("用户名已被使用"));
            }
            Some(hash_password(password)?)
        } else {
            let (_, _, hash) = existing.as_ref().ok_or(Client("用户名或密码错误"))?;
            verify_password(password, hash)?;
            None
        };
        let mut db = self.db.lock().map_err(|_| Client("服务暂不可用"))?;
        let tx = db.transaction()?;
        let (uid, name) = if let Some((uid, name, _)) = existing {
            (uid, name)
        } else {
            tx.execute(
                "INSERT INTO users(name,password_hash) VALUES(?,?)",
                params![username, new_hash],
            )?;
            (tx.last_insert_rowid(), username)
        };
        let token = format!("{}{}", invite(), invite());
        tx.execute("DELETE FROM sessions WHERE expires<=unixepoch()", [])?;
        tx.execute(
            "INSERT INTO sessions(digest,user,expires) VALUES(?,?,unixepoch()+2592000)",
            params![digest(&token), uid],
        )?;
        tx.commit()?;
        self.activity
            .lock()
            .unwrap()
            .insert(digest(&token), (uid, Instant::now()));
        Ok(json!({"id":uid,"name":name,"token":token}))
    }
}

fn role(db: &Connection, server: Id, user: Id) -> Result<String> {
    db.query_row(
        "SELECT role FROM memberships WHERE server=? AND user=?",
        [server, user],
        |r| r.get(0),
    )
    .optional()?
    .ok_or(Client("不是此社区的成员"))
}
fn community(db: &Connection, me: Id, op: &str, q: &Value) -> Result<Value> {
    match op {
        "servers" => {
            let mut result = list(
                db,
                "SELECT s.id,s.name,m.role,s.invite,
                 (SELECT coalesce(sum(
                     (SELECT count(*) FROM messages t WHERE t.channel=c.id
                      AND t.id>coalesce(r.last_id,0) AND t.sender!=?1)
                  ),0) FROM channels c LEFT JOIN channel_reads r ON r.reader=?1 AND r.channel=c.id
                  WHERE c.server=s.id),
                 CASE WHEN m.role!='member' THEN ?2 ELSE coalesce(g.permissions,?3) END
                 FROM memberships m JOIN servers s ON s.id=m.server
                 LEFT JOIN assigned_groups a ON m.server=a.server AND m.user=a.user
                 LEFT JOIN role_groups g ON g.server=a.server AND g.id=a.group_id
                 WHERE m.user=?1 ORDER BY s.id",
                [me, perm::ALL, perm::MEMBER],
                |r| {
                    Ok(
                        json!({"id":r.get::<_,Id>(0)?,"name":r.get::<_,String>(1)?,"role":r.get::<_,String>(2)?,"permissions":r.get::<_,i64>(5)?,"invite":r.get::<_,String>(3)?,"unread":r.get::<_,Id>(4)?}),
                    )
                },
            )?;
            for item in result["items"].as_array_mut().into_iter().flatten() {
                if item["permissions"].as_i64().unwrap_or_default() & perm::INVITE == 0 {
                    item["invite"] = Value::Null;
                }
            }
            return Ok(result);
        }
        "create_server" => {
            let name = label(q, "name", 48)?;
            let code = community_invite(db, q, None)?;
            db.execute(
                "INSERT INTO servers(name,invite) VALUES(?,?)",
                [&name, &code],
            )?;
            let server = db.last_insert_rowid();
            db.execute("INSERT INTO memberships VALUES(?,?,'owner')", [server, me])?;
            db.execute("INSERT INTO channels(server,name,kind) VALUES(?1,'综合讨论','text'),(?1,'语音大厅','voice')",[server])?;
            return Ok(json!({"id":server,"invite":code}));
        }
        "join_server" => {
            let code = field(q, "invite")?.trim().to_ascii_lowercase();
            let server: Id = db
                .query_row("SELECT id FROM servers WHERE invite=?", [code], |r| {
                    r.get(0)
                })
                .optional()?
                .ok_or(Client("社区邀请码无效"))?;
            let joined = db.execute(
                "INSERT INTO memberships VALUES(?,?,'member') ON CONFLICT DO NOTHING",
                [server, me],
            )?;
            if joined == 1 {
                db.execute(
                    "INSERT OR REPLACE INTO channel_reads(reader,channel,last_id)
                     SELECT ?1,c.id,coalesce((SELECT max(id) FROM messages WHERE channel=c.id),0)
                     FROM channels c WHERE c.server=?2",
                    [me, server],
                )?;
            }
            return Ok(json!({"id":server}));
        }
        "voice_auth" => {
            let channel = id(q, "channel")?;
            let (name, server, disabled): (String, Id, i64) = db
                .query_row(
                    "SELECT u.name,c.server,coalesce(v.disabled,0) FROM channels c
                 JOIN memberships m ON m.server=c.server JOIN users u ON u.id=m.user
                 LEFT JOIN voice_restrictions v ON v.channel=c.id
                 WHERE c.id=? AND m.user=? AND c.kind='voice'",
                    [channel, me],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?
                .ok_or(Client("不是语音频道或无权加入"))?;
            allow(rights(db, server, me)?, perm::VOICE)?;
            return Ok(
                json!({"id":me,"name":name,"channel":channel,"server":server,"voice_restrictions":disabled}),
            );
        }
        _ => (),
    }
    let server = id(q, "server")?;
    let mine = role(db, server, me)?;
    match op {
        "channels" => list(
            db,
            "SELECT c.id,c.name,c.kind,
             (SELECT count(*) FROM messages t WHERE t.channel=c.id AND t.sender!=?2
              AND t.id>coalesce(r.last_id,0)), coalesce(v.disabled,0)
             FROM channels c LEFT JOIN channel_reads r ON r.channel=c.id AND r.reader=?2
             LEFT JOIN voice_restrictions v ON v.channel=c.id
             WHERE c.server=?1 ORDER BY c.id",
            [server, me],
            |r| {
                let mut item = json!({"id":r.get::<_,Id>(0)?,"name":r.get::<_,String>(1)?,"kind":r.get::<_,String>(2)?,"unread":r.get::<_,Id>(3)?});
                if item["kind"] == "voice" {
                    item["voice_restrictions"] = json!(r.get::<_, i64>(4)?);
                }
                Ok(item)
            },
        ),
        "members" => {
            let mut result = list(
                db,
                "SELECT u.id,u.name,m.role,g.id,g.name,av.revision FROM memberships m JOIN users u ON u.id=m.user LEFT JOIN avatars av ON av.user=u.id LEFT JOIN assigned_groups a ON a.server=m.server AND a.user=m.user LEFT JOIN role_groups g ON g.server=m.server AND g.id=a.group_id WHERE m.server=? ORDER BY CASE m.role WHEN 'owner' THEN 0 WHEN 'admin' THEN 1 ELSE 2 END,u.name",
                [server],
                |r| {
                    Ok(
                        json!({"id":r.get::<_,Id>(0)?,"name":r.get::<_,String>(1)?,"role":r.get::<_,String>(2)?,"group":r.get::<_,Option<Id>>(3)?,"group_name":r.get::<_,Option<String>>(4)?,"avatar":r.get::<_,Option<String>>(5)?}),
                    )
                },
            )?;
            if mine == "owner" {
                result["groups"] = groups::list_groups(db, server)?;
            }
            Ok(result)
        }
        "save_group" | "assign_group" | "delete_group" => {
            if mine != "owner" {
                return Err(Client("只有所有者可以管理身份组"));
            }
            groups::modify(db, server, op, q)
        }
        "set_role" => {
            if mine != "owner" {
                return Err(Client("仅社区所有者可以更改权限"));
            }
            let target = id(q, "user")?;
            let next = field(q, "role")?;
            if role(db, server, target)? == "owner" || !matches!(next, "member" | "admin") {
                return Err(Client("无效的身份组变更"));
            }
            db.execute(
                "DELETE FROM assigned_groups WHERE server=? AND user=?",
                [server, target],
            )?;
            db.execute(
                "UPDATE memberships SET role=? WHERE server=? AND user=?",
                params![next, server, target],
            )?;
            Ok(json!({"ok":true}))
        }
        "kick" | "leave_server" => {
            let target = if op == "kick" { id(q, "user")? } else { me };
            let other = role(db, server, target)?;
            if other == "owner"
                || (op == "kick"
                    && (me == target
                        || !(mine == "owner"
                            || (other == "member"
                                && (mine == "admin"
                                    || (rights(db, server, me)? & perm::KICK != 0
                                        && !groups::assigned(db, server, target)?))))))
            {
                return Err(Client("无法移除此成员"));
            }
            db.execute(
                "DELETE FROM memberships WHERE server=? AND user=?",
                [server, target],
            )?;
            Ok(json!({"ok":true}))
        }
        "create_channel" => {
            allow(rights(db, server, me)?, perm::CHANNELS)?;
            let name = label(q, "name", 48)?;
            let kind = field(q, "kind")?;
            if !matches!(kind, "text" | "voice") {
                return Err(Client("请选择文字或语音频道"));
            }
            if db.execute(
                "INSERT OR IGNORE INTO channels(server,name,kind) VALUES(?,?,?)",
                params![server, name, kind],
            )? == 0
            {
                return Err(Client("同名频道已存在"));
            }
            let channel = db.last_insert_rowid();
            save_voice_rules(db, channel, q)?;
            Ok(json!({"id":channel}))
        }
        "edit_channel" => {
            allow(rights(db, server, me)?, perm::CHANNELS)?;
            let channel = id(q, "channel")?;
            let name = label(q, "name", 48)?;
            match db.execute(
                "UPDATE channels SET name=? WHERE server=? AND id=?",
                params![name, server, channel],
            ) {
                Ok(0) => Err(Client("频道不存在")),
                Ok(_) => {
                    save_voice_rules(db, channel, q)?;
                    Ok(json!({"ok":true}))
                }
                Err(e)
                    if e.sqlite_error_code() == Some(rusqlite::ErrorCode::ConstraintViolation) =>
                {
                    Err(Client("同名频道已存在"))
                }
                Err(e) => Err(e.into()),
            }
        }
        "delete_channel" => {
            allow(rights(db, server, me)?, perm::CHANNELS)?;
            if db.execute(
                "DELETE FROM channels WHERE server=? AND id=?",
                [server, id(q, "channel")?],
            )? == 0
            {
                return Err(Client("频道不存在"));
            }
            Ok(json!({"ok":true}))
        }
        "edit_server" | "rotate_invite" => {
            let mask = rights(db, server, me)?;
            if op == "edit_server" {
                allow(mask, perm::EDIT_SERVER)?;
                let name = label(q, "name", 48)?;
                db.execute(
                    "UPDATE servers SET name=? WHERE id=?",
                    params![name, server],
                )?;
                if q.get("invite").is_none() || field(q, "invite")?.trim().is_empty() {
                    return Ok(json!({"ok":true}));
                }
            }
            allow(mask, perm::ROTATE)?;
            let code = community_invite(db, q, Some(server))?;
            db.execute(
                "INSERT OR IGNORE INTO retired_invites(invite,server)
                 SELECT invite,id FROM servers WHERE id=? AND length(invite)<=24",
                [server],
            )?;
            db.execute(
                "UPDATE servers SET invite=? WHERE id=?",
                params![code, server],
            )?;
            Ok(json!({"invite":code}))
        }
        _ => Err(Client("未知的操作")),
    }
}

fn friends(db: &Connection, me: Id, op: &str, q: &Value) -> Result<Value> {
    match op{
        "friends"=>list(db,
            "SELECT u.id,u.name,CASE WHEN f.accepted THEN 'friend' WHEN f.sender=?1 THEN 'outgoing' ELSE 'incoming' END,
             CASE WHEN f.accepted THEN (SELECT count(*) FROM messages t WHERE t.sender=u.id
                 AND t.recipient=?1 AND t.id>coalesce(r.last_id,0)) ELSE 0 END, av.revision
             FROM friends f JOIN users u ON u.id=CASE WHEN f.sender=?1 THEN f.recipient ELSE f.sender END
             LEFT JOIN avatars av ON av.user=u.id AND f.accepted=1
             LEFT JOIN dm_reads r ON r.reader=?1 AND r.peer=u.id
             WHERE f.sender=?1 OR f.recipient=?1 ORDER BY u.name",
            [me], |r|Ok(json!({"id":r.get::<_,Id>(0)?,"name":r.get::<_,String>(1)?,"status":r.get::<_,String>(2)?,"unread":r.get::<_,Id>(3)?,"avatar":r.get::<_,Option<String>>(4)?}))),
        "add_friend"=>{
            let target:Id=db.query_row("SELECT id FROM users WHERE name=?",[label(q,"name",24)?],|r|r.get(0)).optional()?.ok_or(Client("找不到此用户"))?;
            if target==me{return Err(Client("不能添加自己为好友"));}
            if db.execute("INSERT OR IGNORE INTO friends(sender,recipient) VALUES(?,?)",[me,target])?==0{return Err(Client("已是好友或存在待处理申请"));}
            Ok(json!({"ok":true}))
        }
        "accept_friend"=>{
            let peer=id(q,"user")?;
            if db.execute("UPDATE friends SET accepted=1 WHERE sender=? AND recipient=? AND accepted=0",[peer,me])?==0{return Err(Client("找不到此好友申请"));}
            for pair in [[me,peer],[peer,me]] {
                db.execute("INSERT OR REPLACE INTO dm_reads(reader,peer,last_id)
                    SELECT ?1,?2,coalesce(max(id),0) FROM messages WHERE recipient=?1 AND sender=?2",pair)?;
            }
            Ok(json!({"ok":true}))
        }
        _=>{
            db.execute("DELETE FROM friends WHERE (sender=?1 AND recipient=?2) OR (sender=?2 AND recipient=?1)",[me,id(q,"user")?])?;
            Ok(json!({"ok":true}))
        }
    }
}
fn require_friend(db: &Connection, me: Id, user: Id) -> Result<()> {
    let allowed: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM friends WHERE accepted=1 AND
         ((sender=?1 AND recipient=?2) OR (sender=?2 AND recipient=?1)))",
        [me, user],
        |r| r.get(0),
    )?;
    if !allowed {
        return Err(Client("请先添加对方为好友"));
    }
    Ok(())
}
fn file(q: &Value) -> Result<(Option<String>, Option<Vec<u8>>)> {
    if q["filename"].is_null() && q["data"].is_null() {
        return Ok((None, None));
    }
    let name = label(q, "filename", 128)?;
    if name == "."
        || name == ".."
        || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
        || name.ends_with('.')
    {
        return Err(Client("无效的文件名"));
    }
    let data = STANDARD
        .decode(field(q, "data")?)
        .map_err(|_| Client("附件编码无效"))?;
    if data.len() > 8 * 1024 * 1024 {
        return Err(Client("附件不能超过 8 MiB"));
    }
    Ok((Some(name), Some(data)))
}
fn message_by_id(db: &Connection, me: Id, op: &str, q: &Value) -> Result<Value> {
    let download = op == "download";
    let msg = id(q, if download { "file" } else { "id" })?;
    let (sender, recipient, channel): (Id, Option<Id>, Option<Id>) = db
        .query_row(
            "SELECT sender,recipient,channel FROM messages WHERE id=?",
            [msg],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .ok_or(Client("消息不存在"))?;
    if let Some(ch) = channel {
        let mask = channel_rights(db, ch, me)?;
        if !download && sender != me {
            allow(mask, perm::MODERATE)?;
        }
    } else if let Some(recipient) = recipient {
        if me != sender && (me != recipient || !download) {
            return Err(Client("无权操作此消息"));
        }
        require_friend(db, me, if me == sender { recipient } else { sender })?;
    } else {
        return Err(Client("消息不存在"));
    }
    if download {
        let (name, data): (String, Vec<u8>) = db
            .query_row(
                "SELECT filename,payload FROM messages WHERE id=? AND payload IS NOT NULL",
                [msg],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .ok_or(Client("附件不存在"))?;
        Ok(json!({"filename":name,"data":STANDARD.encode(data)}))
    } else {
        db.execute("DELETE FROM messages WHERE id=?", [msg])?;
        Ok(json!({"ok":true}))
    }
}
fn valid_body(text: &str, has_file: bool) -> Result<&str> {
    let body = text.trim();
    if body.is_empty() && !has_file {
        return Err(Client("不能发送空消息"));
    }
    if body.len() > 8192 || body.contains(char::from(0)) {
        return Err(Client("消息过长或格式错误"));
    }
    Ok(body)
}

fn messages(db: &Connection, me: Id, op: &str, q: &Value) -> Result<Value> {
    if matches!(op, "download" | "delete_message") {
        return message_by_id(db, me, op, q);
    }
    // All read, edit and reply requests use the same authorized conversation.
    let (channel, user) = match (q["channel"].as_i64(), q["user"].as_i64()) {
        (Some(c), None) => {
            let mask = channel_rights(db, c, me)?;
            match op {
                "set_pin" => allow(mask, perm::PIN)?,
                "send" | "edit_message" => {
                    allow(mask, perm::SEND)?;
                    if op == "send" && (!q["filename"].is_null() || !q["data"].is_null()) {
                        allow(mask, perm::UPLOAD)?;
                    }
                }
                "set_reaction" if q["active"] == true => allow(mask, perm::REACT)?,
                _ => (),
            }
            (Some(c), None)
        }
        (None, Some(u)) => {
            if op == "set_pin" {
                return Err(Client("只能置顶频道消息"));
            }
            require_friend(db, me, u)?;
            (None, Some(u))
        }
        _ => return Err(Client("请指定一个频道或好友")),
    };
    let scope = if channel.is_some() {
        "m.channel=?1"
    } else {
        "m.recipient IS NOT NULL AND min(m.sender,m.recipient)=min(?1,?2)
         AND max(m.sender,m.recipient)=max(?1,?2)"
    };
    let target = channel.or(user).unwrap();
    let lookup = |mid: Id| -> Result<(Id, bool)> {
        let sql = format!(
            "SELECT m.sender,m.filename IS NOT NULL FROM messages m WHERE {scope} AND m.id=?3"
        );
        db.query_row(&sql, [target, me, mid], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?
            .ok_or(Client("消息不存在或已被删除"))
    };
    if matches!(op, "set_pin" | "set_bookmark" | "set_reaction") {
        let mid = id(q, "id")?;
        lookup(mid)?;
        let active = q["active"].as_bool().ok_or(Client("请指定操作状态"))?;
        // Explicit desired state makes retries from a second device idempotent.
        match op {
            "set_pin" => {
                let sql = if active {
                    "INSERT OR IGNORE INTO message_pins(message) VALUES(?)"
                } else {
                    "DELETE FROM message_pins WHERE message=?"
                };
                db.execute(sql, [mid])?;
            }
            "set_bookmark" => {
                let sql = if active {
                    "INSERT OR IGNORE INTO bookmarks(reader,message) VALUES(?,?)"
                } else {
                    "DELETE FROM bookmarks WHERE reader=? AND message=?"
                };
                db.execute(sql, [me, mid])?;
            }
            _ => {
                let emoji = field(q, "emoji")?;
                if !REACTIONS.contains(&emoji) {
                    return Err(Client("不支持此表情回应"));
                }
                let sql = if active {
                    "INSERT OR IGNORE INTO message_reactions(message,emoji,actor) VALUES(?,?,?)"
                } else {
                    "DELETE FROM message_reactions WHERE message=? AND emoji=? AND actor=?"
                };
                db.execute(sql, params![mid, emoji, me])?;
            }
        }
        return Ok(json!({"ok":true}));
    }
    if op == "mark_read" {
        let through = id(q, "id")?;
        lookup(through)?;
        let sql = if channel.is_some() {
            "INSERT INTO channel_reads(reader,channel,last_id) VALUES(?,?,?)
             ON CONFLICT(reader,channel) DO UPDATE SET last_id=max(last_id,excluded.last_id)"
        } else {
            "INSERT INTO dm_reads(reader,peer,last_id) VALUES(?,?,?)
             ON CONFLICT(reader,peer) DO UPDATE SET last_id=max(last_id,excluded.last_id)"
        };
        db.execute(sql, [me, target, through])?;
        return Ok(json!({"ok":true}));
    }
    if op == "edit_message" {
        let mid = id(q, "id")?;
        let (author, has_file) = lookup(mid)?;
        if author != me {
            return Err(Client("只能编辑自己发送的消息"));
        }
        let body = valid_body(field(q, "text")?, has_file)?;
        if db.execute(
            "UPDATE messages SET body=? WHERE id=? AND body!=?",
            params![body, mid, body],
        )? > 0
        {
            db.execute(
                "INSERT OR REPLACE INTO message_edits(message,edited_at) VALUES(?,unixepoch())",
                [mid],
            )?;
        }
        return Ok(json!({"id":mid}));
    }
    if op == "send" {
        let (filename, data) = file(q)?;
        let body = valid_body(q["text"].as_str().unwrap_or(""), filename.is_some())?;
        let parent = (!q["reply_to"].is_null())
            .then(|| id(q, "reply_to"))
            .transpose()?;
        // Authorization must precede the receipt lookup. Replays of edited
        // messages refer to the original request, never to the edited body.
        let receipt = if q.get("nonce").is_some() {
            let nonce = Uuid::parse_str(field(q, "nonce")?)
                .map_err(|_| Client("发送标识无效"))?
                .into_bytes();
            let mut hash = Sha256::new();
            hash.update(serde_json::to_vec(&(channel, user, parent, body, &filename)).unwrap());
            if let Some(bytes) = &data {
                hash.update(bytes);
            }
            let fingerprint = hash.finalize().to_vec();
            db.execute("DELETE FROM send_receipts WHERE expires<=unixepoch()", [])?;
            let previous = db
                .query_row(
                    "SELECT fingerprint,message FROM send_receipts WHERE sender=? AND nonce=?",
                    params![me, nonce],
                    |r| Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Option<Id>>(1)?)),
                )
                .optional()?;
            if let Some((saved, mid)) = previous {
                if saved != fingerprint {
                    return Err(Client("发送标识已用于其他消息"));
                }
                let mid = mid.ok_or(Client("已发送的消息已被删除"))?;
                return Ok(json!({"id":mid,"duplicate":true}));
            }
            Some((nonce, fingerprint))
        } else {
            None
        };
        if let Some(mid) = parent {
            lookup(mid)?;
        }
        db.execute("INSERT INTO messages(sender,recipient,channel,body,filename,payload) VALUES(?,?,?,?,?,?)",
            params![me,user,channel,body,filename,data])?;
        let mid = db.last_insert_rowid();
        if let Some((nonce, fingerprint)) = receipt {
            db.execute(
                "INSERT INTO send_receipts(sender,nonce,fingerprint,message) VALUES(?,?,?,?)",
                params![me, nonce, fingerprint, mid],
            )?;
        }
        if let Some(parent) = parent {
            db.execute(
                "INSERT INTO message_replies(message,parent) VALUES(?,?)",
                [mid, parent],
            )?;
        }
        return Ok(json!({"id":mid}));
    }
    let filter = match q.get("filter") {
        None => "",
        Some(value) => match value.as_str() {
            Some("files") => "AND m.filename IS NOT NULL",
            Some("pinned") if channel.is_some() => "AND pin.message IS NOT NULL",
            Some("saved") => "AND saved.message IS NOT NULL",
            _ => return Err(Client("无效的消息筛选条件")),
        },
    };
    let search = inbox::search(q)?;
    // The reply graph is acyclic: a new message may only reference an
    // existing message in this conversation. Deletion disconnects a branch.
    let (branch, root) = if q["thread"].is_null() {
        ("", None)
    } else {
        if !q["around"].is_null() {
            return Err(Client("讨论串不能同时定位消息"));
        }
        let root = id(q, "thread")?;
        match lookup(root) {
            Ok(_) => (),
            Err(Client(_)) => return Ok(json!({"items":[]})),
            Err(e) => return Err(e),
        }
        (
            "AND m.id IN (
            WITH RECURSIVE branch(mid) AS (
                SELECT ?6 UNION ALL
                SELECT r.message FROM branch JOIN message_replies r ON r.parent=branch.mid
                WHERE r.message>branch.mid
            ) SELECT mid FROM branch
         )",
            Some(root),
        )
    };
    let (after, before) = if q["around"].is_null() {
        (
            q["after"].as_i64().unwrap_or(0).max(0),
            q["before"].as_i64().unwrap_or(i64::MAX),
        )
    } else {
        let mid = id(q, "around")?;
        if !filter.is_empty()
            || !search.is_empty()
            || !q["before"].is_null()
            || !q["after"].is_null()
        {
            return Err(Client("定位消息时不能同时筛选、搜索或翻页"));
        }
        match lookup(mid) {
            Ok(_) => (),
            Err(Client(_)) => return Ok(json!({"items":[]})),
            Err(e) => return Err(e),
        }
        // A conversation's message IDs are interleaved with other rooms.
        let bounds = format!(
            "SELECT (SELECT m.id FROM messages m WHERE {scope} AND m.id<?3 ORDER BY m.id DESC LIMIT 1 OFFSET 10),
                    (SELECT m.id FROM messages m WHERE {scope} AND m.id>?3 ORDER BY m.id ASC LIMIT 1 OFFSET 10)"
        );
        db.query_row(&bounds, [target, me, mid], |r| {
            Ok((
                r.get::<_, Option<Id>>(0)?.unwrap_or(0),
                r.get::<_, Option<Id>>(1)?.unwrap_or(i64::MAX),
            ))
        })?
    };
    let desc = after == 0;
    let order = if desc { "DESC" } else { "ASC" };
    // instr treats %, _ and backslashes literally. No file data or prior
    // versions are included in search results or in quoted previews.
    let sql = format!(
        "SELECT m.id,m.sender,u.name,m.body,m.sent_at,m.filename,e.edited_at,
                q.message,q.parent,author.name,substr(coalesce(nullif(p.body,''),p.filename),1,160),
                pin.message IS NOT NULL,saved.message IS NOT NULL,
                (SELECT count(*) FROM message_replies children WHERE children.parent=m.id)
         FROM messages m JOIN users u ON u.id=m.sender
         LEFT JOIN message_pins pin ON pin.message=m.id
         LEFT JOIN bookmarks saved ON saved.message=m.id AND saved.reader=?2
         LEFT JOIN message_edits e ON e.message=m.id
         LEFT JOIN message_replies q ON q.message=m.id
         LEFT JOIN messages p ON p.id=q.parent
         LEFT JOIN users author ON author.id=p.sender
         WHERE {scope} {filter} {branch} AND m.id>?3 AND m.id<?4 AND
           (?5='' OR instr(lower(m.body),lower(?5)) OR instr(lower(u.name),lower(?5))
                  OR instr(lower(m.filename),lower(?5)))
         ORDER BY m.id {order} LIMIT 100"
    );
    let mut stmt = db.prepare_cached(&sql)?;
    let args = params![target, me, after, before, search, root];
    let args = &args[..stmt.parameter_count()];
    let mut items = stmt
        .query_map(args, |r| {
            let id: Id = r.get(0)?;
            let filename: Option<String> = r.get(5)?;
            let mut item = json!({
                "id": id,
                "sender": r.get::<_, Id>(1)?,
                "name": r.get::<_, String>(2)?,
                "text": r.get::<_, String>(3)?,
                "time": r.get::<_, Id>(4)?,
                "file": filename.as_ref().map(|_| id),
                "filename": filename,
                "pinned": r.get::<_,bool>(11)?,
                "saved": r.get::<_,bool>(12)?,
                "reply_count": r.get::<_,Id>(13)?,
                "reactions": []
            });
            if let Some(time) = r.get::<_, Option<Id>>(6)? {
                item["edited_at"] = json!(time);
            }
            if r.get::<_, Option<Id>>(7)?.is_some() {
                item["reply"] = match r.get::<_, Option<Id>>(8)? {
                    Some(mid) => json!({
                        "id": mid,
                        "name": r.get::<_, String>(9)?,
                        "text": r.get::<_, String>(10)?
                    }),
                    None => json!({"deleted": true}),
                };
            }
            Ok(item)
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    // Aggregate just the authorized page, in one query. No actor list is sent.
    if !items.is_empty() {
        let ids: Vec<_> = items.iter().map(|m| &m["id"]).collect();
        let mut stmt = db.prepare_cached(
            "SELECT page.key,r.emoji,count(*),max(r.actor=?2)
             FROM json_each(?1) page CROSS JOIN message_reactions r ON r.message=page.value
             GROUP BY page.key,r.emoji ORDER BY page.key,r.emoji",
        )?;
        let mut rows = stmt.query(params![json!(ids).to_string(), me])?;
        while let Some(r) = rows.next()? {
            let index: usize = r.get(0)?;
            items[index]["reactions"]
                .as_array_mut()
                .unwrap()
                .push(json!({
                    "emoji": r.get::<_,String>(1)?,
                    "count": r.get::<_,Id>(2)?,
                    "mine": r.get::<_,bool>(3)?
                }));
        }
    }
    if desc {
        items.reverse();
    }
    Ok(item_page(items))
}
