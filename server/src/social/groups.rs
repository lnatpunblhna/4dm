//! A single custom group replaces ordinary member permissions. Only the owner
//! may edit groups. Built-in roles always have precedence.
use super::*;
pub mod permissions {
    pub const SEND: i64 = 1;
    pub const UPLOAD: i64 = 2;
    pub const REACT: i64 = 4;
    pub const VOICE: i64 = 8;
    pub const INVITE: i64 = 16;
    pub const PIN: i64 = 32;
    pub const MODERATE: i64 = 64;
    pub const CHANNELS: i64 = 128;
    pub const ROTATE: i64 = 256;
    pub const KICK: i64 = 512;
    pub const EDIT_SERVER: i64 = 1024;
    pub const MEMBER: i64 = SEND | UPLOAD | REACT | VOICE | INVITE;
    pub const ALL: i64 = 2047;
}

pub(super) fn allow(mask: i64, bit: i64) -> Result<()> {
    if mask & bit != 0 {
        Ok(())
    } else {
        Err(Client("身份组没有此权限"))
    }
}
pub(super) fn rights(db: &Connection, server: Id, user: Id) -> Result<i64> {
    db.query_row(
        "SELECT CASE WHEN m.role!='member' THEN ?3 ELSE coalesce(g.permissions,?4) END
     FROM memberships m LEFT JOIN assigned_groups a ON m.server=a.server AND m.user=a.user
     LEFT JOIN role_groups g ON g.server=a.server AND g.id=a.group_id
     WHERE m.server=?1 AND m.user=?2",
        [server, user, perm::ALL, perm::MEMBER],
        |r| r.get(0),
    )
    .optional()?
    .ok_or(Client("不是此社区的成员"))
}
pub(super) fn channel_rights(db: &Connection, ch: Id, user: Id) -> Result<i64> {
    let server = db
        .query_row("SELECT server FROM channels WHERE id=?", [ch], |r| r.get(0))
        .optional()?
        .ok_or(Client("频道不存在或无权访问"))?;
    rights(db, server, user)
}
pub(super) fn assigned(db: &Connection, server: Id, user: Id) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM assigned_groups WHERE server=? AND user=?)",
        [server, user],
        |r| r.get(0),
    )?)
}
pub(super) fn blocked_voice(db: &Connection, server: Id) -> Result<Vec<Id>> {
    let mut stmt=db.prepare("SELECT a.user FROM assigned_groups a JOIN role_groups g ON a.server=g.server AND a.group_id=g.id WHERE a.server=? AND g.permissions & ? = 0")?;
    Ok(stmt
        .query_map([server, perm::VOICE], |r| r.get(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?)
}
pub(super) fn list_groups(db: &Connection, server: Id) -> Result<Value> {
    Ok(list(db,"SELECT id,name,permissions FROM role_groups WHERE server=? ORDER BY id",[server],|r|{
        Ok(json!({"id":r.get::<_,Id>(0)?,"name":r.get::<_,String>(1)?,"permissions":r.get::<_,i64>(2)?}))
    })?["items"].take())
}
pub(super) fn modify(db: &Connection, server: Id, op: &str, q: &Value) -> Result<Value> {
    let group = q["id"]
        .as_i64()
        .filter(|i| *i >= 0)
        .ok_or(Client("请指定身份组"))?;
    if group > 0
        && !db.query_row(
            "SELECT EXISTS(SELECT 1 FROM role_groups WHERE server=? AND id=?)",
            [server, group],
            |r| r.get::<_, bool>(0),
        )?
    {
        return Err(Client("此社区没有该身份组"));
    }
    match op {
        "save_group" => {
            let name = label(q, "name", 24)?;
            let mask = q["permissions"]
                .as_i64()
                .filter(|x| (0..=perm::ALL).contains(x))
                .ok_or(Client("权限值无效"))?;
            if matches!(name.as_str(), "所有者" | "管理员" | "普通成员" | "成员") {
                return Err(Client("请使用其他身份组名称"));
            }
            if mask & perm::UPLOAD != 0 && mask & perm::SEND == 0 {
                return Err(Client("上传附件需要发送消息权限"));
            }
            if mask & perm::ROTATE != 0 && mask & perm::INVITE == 0 {
                return Err(Client("重置邀请码需要查看邀请码权限"));
            }
            let changed = if group == 0 {
                db.execute(
                    "INSERT OR IGNORE INTO role_groups(server,name,permissions) VALUES(?,?,?)",
                    params![server, name, mask],
                )?
            } else {
                db.execute(
                    "UPDATE OR IGNORE role_groups SET name=?,permissions=? WHERE server=? AND id=?",
                    params![name, mask, server, group],
                )?
            };
            if changed == 0 {
                return Err(Client("已有同名身份组"));
            }
            return Ok(json!({"id":if group==0{db.last_insert_rowid()}else{group}}));
        }
        "assign_group" => {
            let user = id(q, "user")?;
            if role(db, server, user)? != "member" {
                return Err(Client("只能给普通成员分配自定义身份组"));
            }
            if group == 0 {
                db.execute(
                    "DELETE FROM assigned_groups WHERE server=? AND user=?",
                    [server, user],
                )?;
            } else {
                db.execute("INSERT INTO assigned_groups(server,user,group_id) VALUES(?,?,?) ON CONFLICT(server,user) DO UPDATE SET group_id=excluded.group_id",[server,user,group])?;
            }
        }
        "delete_group" if group > 0 => {
            db.execute(
                "DELETE FROM role_groups WHERE server=? AND id=?",
                [server, group],
            )?;
        }
        _ => return Err(Client("无效身份组操作")),
    }
    Ok(json!({"ok":true}))
}
