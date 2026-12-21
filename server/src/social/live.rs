//! A revision signals a fresh read, never carries a message or grants access.
//! Subscribe and commit under the same DB lock so updates cannot be missed.
use super::*;
use tokio::sync::watch;

#[derive(Copy, Clone, PartialEq, Eq, Hash)]
pub(super) enum History {
    Channel(Id),
    Direct(Id, Id),
}
fn direct(a: Id, b: Id) -> History {
    History::Direct(a.min(b), a.max(b))
}

pub(super) fn mutation(db: &Connection, me: Id, op: &str, q: &Value) -> Result<Option<History>> {
    match op {
        "send" | "edit_message" | "set_pin" | "set_reaction" => {
            Ok(if let Some(ch) = q["channel"].as_i64() {
                Some(History::Channel(ch))
            } else {
                Some(direct(me, id(q, "user")?))
            })
        }
        // The deletion API only takes a message ID. Resolve its real history
        // before deleting, independent of any additional client fields.
        "delete_message" => Ok(db
            .query_row(
                "SELECT channel,sender,recipient FROM messages WHERE id=?",
                [id(q, "id")?],
                |r| {
                    Ok(match r.get::<_, Option<Id>>(0)? {
                        Some(ch) => History::Channel(ch),
                        None => direct(r.get(1)?, r.get(2)?),
                    })
                },
            )
            .optional()?),
        _ => Ok(None),
    }
}

#[derive(Default)]
pub(super) struct Changes(Mutex<HashMap<History, watch::Sender<Uuid>>>);
impl Changes {
    pub(super) fn notify(&self, key: History) {
        if let Some(tx) = self.0.lock().unwrap().get(&key) {
            tx.send_replace(Uuid::new_v4());
        }
    }
    fn subscribe(&self, key: History) -> watch::Receiver<Uuid> {
        let mut map = self.0.lock().unwrap();
        if map.len() >= 4096 {
            map.retain(|_, tx| tx.receiver_count() > 0)
        }
        map.entry(key)
            .or_insert_with(|| watch::channel(Uuid::new_v4()).0)
            .subscribe()
    }
}

impl Social {
    pub(crate) fn watch_history(
        &self,
        q: &Value,
    ) -> std::result::Result<watch::Receiver<Uuid>, Value> {
        self.subscribe(q).map_err(|e| match e {
            Client(s) => json!({"error":s}),
            Error::Database(_) => json!({"error":"无法订阅消息"}),
        })
    }
    fn subscribe(&self, q: &Value) -> Result<watch::Receiver<Uuid>> {
        let db = self.db.lock().map_err(|_| Client("服务暂不可用"))?;
        let me: Id = db
            .query_row(
                "SELECT user FROM sessions WHERE digest=? AND expires>unixepoch()",
                [digest(field(q, "token")?)],
                |r| r.get(0),
            )
            .optional()?
            .ok_or(Client("登录已过期，请重新登录"))?;
        let history = match (q["channel"].as_i64(), q["user"].as_i64()) {
            (Some(ch), None) => {
                channel_rights(&db, ch, me)?;
                History::Channel(ch)
            }
            (None, Some(peer)) => {
                require_friend(&db, me, peer)?;
                direct(me, peer)
            }
            _ => return Err(Client("请指定一个频道或好友")),
        };
        Ok(self.live.subscribe(history))
    }
}
