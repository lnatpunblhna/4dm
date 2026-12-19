//! Persistent community API. A request never trusts a client-supplied actor ID.
//! Foreign keys, authorization and mutations share one SQLite transaction.
use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier, password_hash::SaltString};
use base64::{Engine, engine::general_purpose::STANDARD};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{io, path::Path, sync::Mutex};
use uuid::Uuid;

type Id = i64;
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
    Ok(json!({"items":items}))
}
fn digest(key: &str) -> Vec<u8> {
    Sha256::digest(key.as_bytes()).to_vec()
}
fn invite() -> String {
    Uuid::new_v4().simple().to_string()
}

pub struct Social {
    pub(crate) calls: crate::api::Calls,
    db: Mutex<Connection>,
    // Never keep the database locked while hashing. Bound concurrent Argon2 memory.
    auth: Mutex<()>,
}
impl Social {
    pub fn open(path: &Path) -> io::Result<Self> {
        let db = Connection::open(path).map_err(io::Error::other)?;
        db.execute_batch(include_str!("schema.sql"))
            .map_err(io::Error::other)?;
        Ok(Self {
            db: Mutex::new(db),
            auth: Mutex::new(()),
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
            return Ok(json!({"version":env!("CARGO_PKG_VERSION")}));
        }
        if matches!(op, "register" | "login") {
            return self.authenticate(q, op == "register");
        }
        let key = digest(field(q, "token")?);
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
        let out = match op {
            "logout" => {
                tx.execute("DELETE FROM sessions WHERE digest=?", [&key])?;
                json!({"ok":true})
            }
            "add_friend" | "accept_friend" | "remove_friend" | "friends" => {
                friends(&tx, me, op, q)?
            }
            "send" | "messages" | "download" | "delete_message" => messages(&tx, me, op, q)?,
            "channels" => {
                let mut channels = community(&tx, me, op, q)?;
                self.calls.roster(&mut channels);
                channels
            }
            "rtc_join" | "rtc_leave" | "rtc_signal" | "rtc_poll" => {
                let auth = community(&tx, me, "voice_auth", q)?;
                self.calls.rtc(auth, &key, q)
            }
            _ => community(&tx, me, op, q)?,
        };
        tx.commit()?;
        if matches!(op, "kick" | "leave_server" | "delete_channel" | "logout") {
            self.calls.revoke(op, q, me, &key);
        }
        Ok(out)
    }
    fn authenticate(&self, q: &Value, register: bool) -> Result<Value> {
        let username = label(q, "name", 24)?;
        let password = field(q, "password")?;
        if !(8..=128).contains(&password.chars().count()) || password.trim().is_empty() {
            return Err(Client("密码长度应为 8 到 128 个字符"));
        }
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
        let hasher = Argon2::default();
        let hash_error = Client("账号服务暂不可用");
        let new_hash = if register {
            if existing.is_some() {
                return Err(Client("用户名已被使用"));
            }
            let salt = SaltString::encode_b64(Uuid::new_v4().as_bytes())
                .map_err(|_| Client("账号服务暂不可用"))?;
            Some(
                hasher
                    .hash_password(password.as_bytes(), &salt)
                    .map_err(|_| hash_error)?
                    .to_string(),
            )
        } else {
            let (_, _, hash) = existing.as_ref().ok_or(Client("用户名或密码错误"))?;
            let parsed = PasswordHash::new(hash).map_err(|_| hash_error)?;
            hasher
                .verify_password(password.as_bytes(), &parsed)
                .map_err(|_| Client("用户名或密码错误"))?;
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
fn channel_role(db: &Connection, channel: Id, me: Id) -> Result<String> {
    db.query_row("SELECT m.role FROM channels c JOIN memberships m ON m.server=c.server WHERE c.id=? AND m.user=?",[channel,me],|r|r.get(0)).optional()?.ok_or(Client("频道不存在或无权访问"))
}
fn manager(role: &str) -> Result<()> {
    if matches!(role, "admin" | "owner") {
        Ok(())
    } else {
        Err(Client("仅社区所有者和管理员可操作"))
    }
}
fn community(db: &Connection, me: Id, op: &str, q: &Value) -> Result<Value> {
    match op {
        "servers" => {
            return list(
                db,
                "SELECT s.id,s.name,m.role,s.invite FROM memberships m JOIN servers s ON s.id=m.server WHERE m.user=? ORDER BY s.id",
                [me],
                |r| {
                    Ok(
                        json!({"id":r.get::<_,Id>(0)?,"name":r.get::<_,String>(1)?,"role":r.get::<_,String>(2)?,"invite":r.get::<_,String>(3)?}),
                    )
                },
            );
        }
        "create_server" => {
            let name = label(q, "name", 48)?;
            let code = invite();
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
            let code = field(q, "invite")?.trim();
            let server: Id = db
                .query_row("SELECT id FROM servers WHERE invite=?", [code], |r| {
                    r.get(0)
                })
                .optional()?
                .ok_or(Client("社区邀请码无效"))?;
            db.execute(
                "INSERT INTO memberships VALUES(?,?,'member') ON CONFLICT DO NOTHING",
                [server, me],
            )?;
            return Ok(json!({"id":server}));
        }
        "voice_auth" => {
            let channel = id(q, "channel")?;
            let (name,server):(String,i64)=db.query_row("SELECT u.name,c.server FROM channels c JOIN memberships m ON m.server=c.server JOIN users u ON u.id=m.user WHERE c.id=? AND m.user=? AND c.kind='voice'",[channel,me],|r|Ok((r.get(0)?,r.get(1)?))).optional()?.ok_or(Client("不是语音频道或无权加入"))?;
            return Ok(json!({"id":me,"name":name,"channel":channel,"server":server}));
        }
        _ => (),
    }
    let server = id(q, "server")?;
    let mine = role(db, server, me)?;
    match op {
        "channels" => list(
            db,
            "SELECT id,name,kind FROM channels WHERE server=? ORDER BY id",
            [server],
            |r| {
                Ok(
                    json!({"id":r.get::<_,Id>(0)?,"name":r.get::<_,String>(1)?,"kind":r.get::<_,String>(2)?}),
                )
            },
        ),
        "members" => list(
            db,
            "SELECT u.id,u.name,m.role FROM memberships m JOIN users u ON u.id=m.user WHERE m.server=? ORDER BY CASE m.role WHEN 'owner' THEN 0 WHEN 'admin' THEN 1 ELSE 2 END,u.name",
            [server],
            |r| {
                Ok(
                    json!({"id":r.get::<_,Id>(0)?,"name":r.get::<_,String>(1)?,"role":r.get::<_,String>(2)?}),
                )
            },
        ),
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
                "UPDATE memberships SET role=? WHERE server=? AND user=?",
                params![next, server, target],
            )?;
            Ok(json!({"ok":true}))
        }
        "kick" | "leave_server" => {
            let target = if op == "kick" { id(q, "user")? } else { me };
            let other = role(db, server, target)?;
            if other == "owner"
                || (op == "kick" && !(mine == "owner" || mine == "admin" && other == "member"))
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
            manager(&mine)?;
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
            Ok(json!({"id":db.last_insert_rowid()}))
        }
        "delete_channel" => {
            manager(&mine)?;
            if db.execute(
                "DELETE FROM channels WHERE server=? AND id=?",
                [server, id(q, "channel")?],
            )? == 0
            {
                return Err(Client("频道不存在"));
            }
            Ok(json!({"ok":true}))
        }
        "rotate_invite" => {
            manager(&mine)?;
            let code = invite();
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
            "SELECT u.id,u.name,CASE WHEN f.accepted THEN 'friend' WHEN f.sender=?1 THEN 'outgoing' ELSE 'incoming' END
             FROM friends f JOIN users u ON u.id=CASE WHEN f.sender=?1 THEN f.recipient ELSE f.sender END
             WHERE f.sender=?1 OR f.recipient=?1 ORDER BY u.name",
            [me], |r|Ok(json!({"id":r.get::<_,Id>(0)?,"name":r.get::<_,String>(1)?,"status":r.get::<_,String>(2)?}))),
        "add_friend"=>{
            let target:Id=db.query_row("SELECT id FROM users WHERE name=?",[label(q,"name",24)?],|r|r.get(0)).optional()?.ok_or(Client("找不到此用户"))?;
            if target==me{return Err(Client("不能添加自己为好友"));}
            if db.execute("INSERT OR IGNORE INTO friends(sender,recipient) VALUES(?,?)",[me,target])?==0{return Err(Client("已是好友或存在待处理申请"));}
            Ok(json!({"ok":true}))
        }
        "accept_friend"=>{
            if db.execute("UPDATE friends SET accepted=1 WHERE sender=? AND recipient=? AND accepted=0",[id(q,"user")?,me])?==0{return Err(Client("找不到此好友申请"));}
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
        let role = channel_role(db, ch, me)?;
        if !download && sender != me {
            manager(&role)?;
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
fn messages(db: &Connection, me: Id, op: &str, q: &Value) -> Result<Value> {
    if matches!(op, "download" | "delete_message") {
        return message_by_id(db, me, op, q);
    }
    let (channel, user) = match (q["channel"].as_i64(), q["user"].as_i64()) {
        (Some(c), None) => {
            channel_role(db, c, me)?;
            (Some(c), None)
        }
        (None, Some(u)) => {
            require_friend(db, me, u)?;
            (None, Some(u))
        }
        _ => return Err(Client("请指定一个频道或好友")),
    };
    if op == "send" {
        let body = q["text"].as_str().unwrap_or("").trim();
        let (filename, data) = file(q)?;
        if body.is_empty() && filename.is_none() {
            return Err(Client("不能发送空消息"));
        }
        if body.len() > 8192 || body.contains(char::from(0)) {
            return Err(Client("消息过长或格式错误"));
        }
        db.execute("INSERT INTO messages(sender,recipient,channel,body,filename,payload) VALUES(?,?,?,?,?,?)",
            params![me,user,channel,body,filename,data])?;
        return Ok(json!({"id":db.last_insert_rowid()}));
    }
    let after = q["after"].as_i64().unwrap_or(0).max(0);
    let before = q["before"].as_i64().unwrap_or(i64::MAX);
    let desc = after == 0;
    let scope = if channel.is_some() {
        "m.channel=?3"
    } else {
        "((m.sender=?3 AND m.recipient=?4) OR (m.sender=?4 AND m.recipient=?3))"
    };
    let order = if desc { "DESC" } else { "ASC" };
    // Only fixed SQL fragments are substituted. User values are bound parameters.
    let sql = format!(
        "SELECT m.id,m.sender,u.name,m.body,m.sent_at,m.filename
         FROM messages m JOIN users u ON u.id=m.sender
         WHERE m.id>?1 AND m.id<?2 AND {scope} ORDER BY m.id {order} LIMIT 100"
    );
    let mut args = vec![after, before];
    if let Some(c) = channel {
        args.push(c);
    } else if let Some(u) = user {
        args.extend([me, u]);
    }
    let mut stmt = db.prepare_cached(&sql)?;
    let mut items=stmt.query_map(rusqlite::params_from_iter(args),|r|{
        let id:Id=r.get(0)?;
        let filename:Option<String>=r.get(5)?;
        Ok(json!({"id":id,"sender":r.get::<_,Id>(1)?,"name":r.get::<_,String>(2)?,"text":r.get::<_,String>(3)?,
            "time":r.get::<_,Id>(4)?,"file":filename.as_ref().map(|_|id),"filename":filename}))
    })?.collect::<rusqlite::Result<Vec<_>>>()?;
    if desc {
        items.reverse();
    }
    Ok(json!({"items":items}))
}
