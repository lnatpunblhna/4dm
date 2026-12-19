//! The server relays WebRTC signaling only. Social dispatch checks the session
//! and voice-channel membership before accessing these in-memory calls.
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
    time::Instant,
};

// Keep a per-sender allowance so a noisy endpoint cannot consume all the
// slots. Reserve half of the RPC response budget for the roster and framing.
const SIGNAL_LIMIT: usize = 64 * 1024;
const INBOX_LIMIT: usize = crate::RPC_LIMIT / 2;
const SENDER_LIMIT: usize = 8;
const SIGNAL_OVERHEAD: usize = 96;

#[derive(Default)]
struct Inbox {
    pending: BTreeMap<i64, Vec<String>>,
    bytes: usize,
}
impl Inbox {
    fn enqueue(&mut self, from: i64, payload: String) -> bool {
        let cost = payload.len() + SIGNAL_OVERHEAD;
        if self.bytes + cost > INBOX_LIMIT {
            return false;
        }
        let queue = self.pending.entry(from).or_default();
        if queue.len() >= SENDER_LIMIT {
            return false;
        }
        self.bytes += cost;
        queue.push(payload);
        true
    }
    fn discard(&mut self, departed: &BTreeSet<i64>) {
        self.pending.retain(|sender, signals| {
            if !departed.contains(sender) {
                return true;
            }
            for signal in signals {
                self.bytes -= signal.len() + SIGNAL_OVERHEAD;
            }
            false
        });
    }
    fn drain(&mut self) -> Vec<Value> {
        let mut signals = vec![];
        for (from, queue) in std::mem::take(&mut self.pending) {
            for data in queue {
                if let Ok(data) = serde_json::from_str::<Value>(&data) {
                    signals.push(json!({"from":from,"data":data}));
                }
            }
        }
        self.bytes = 0;
        signals
    }
}

struct Peer {
    session: String,
    login_digest: Vec<u8>,
    name: String,
    seen: Instant,
    inbox: Inbox,
}

struct Channel {
    server: i64,
    members: BTreeMap<i64, Peer>,
}
impl Channel {
    fn retain(&mut self, keep: impl Fn(i64, &Peer) -> bool) {
        let mut departed = BTreeSet::new();
        self.members.retain(|id, peer| {
            if keep(*id, peer) {
                true
            } else {
                departed.insert(*id);
                false
            }
        });
        if !departed.is_empty() {
            for peer in self.members.values_mut() {
                peer.inbox.discard(&departed);
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct Calls(Mutex<BTreeMap<i64, Channel>>);

impl Calls {
    /// Only called after the database has authorized access to these channels.
    pub(crate) fn roster(&self, channels: &mut Value) {
        let calls = self.0.lock().unwrap();
        if let Some(items) = channels["items"].as_array_mut() {
            for item in items.iter_mut().filter(|item| item["kind"] == "voice") {
                let Some(room) = item["id"].as_i64().and_then(|id| calls.get(&id)) else {
                    continue;
                };
                let ids: Vec<_> = room
                    .members
                    .iter()
                    .filter(|(_, peer)| peer.seen.elapsed().as_secs() < 20)
                    .map(|(id, _)| *id)
                    .collect();
                item["participants"] = json!(ids);
            }
        }
    }

    // All callers hold the Social database lock before entering signaling.
    // Remove revoked identities and pending ICE/SDP before any subsequent poll.
    pub(crate) fn revoke(&self, op: &str, q: &Value, me: i64, key: &[u8]) {
        let mut calls = self.0.lock().unwrap();
        calls.retain(|id, channel| {
            match op {
                "delete_channel" if q["channel"] == *id => return false,
                "leave_server" if q["server"] == channel.server => channel.retain(|id, _| id != me),
                "kick" if q["server"] == channel.server => channel.retain(|id, _| q["user"] != id),
                "logout" => channel.retain(|_, peer| peer.login_digest != key),
                _ => (),
            }
            !channel.members.is_empty()
        });
    }

    pub(crate) fn rtc(&self, auth: Value, key: &[u8], command: &Value) -> Value {
        let (Some(user), Some(server), Some(channel), Some(session)) = (
            auth["id"].as_i64(),
            auth["server"].as_i64(),
            auth["channel"].as_i64(),
            command["session"].as_str(),
        ) else {
            return json!({"error":"语音频道验证失败"});
        };
        if session.len() != 32 {
            return json!({"error":"无效的通话标识"});
        }
        let mut calls = self.0.lock().unwrap();
        calls.retain(|_, channel| {
            channel.retain(|_, peer| peer.seen.elapsed().as_secs() < 20);
            !channel.members.is_empty()
        });
        let op = command["op"].as_str().unwrap_or_default();
        if op == "rtc_join" {
            let members = &mut calls
                .entry(channel)
                .or_insert_with(|| Channel {
                    server,
                    members: Default::default(),
                })
                .members;
            if members
                .get(&user)
                .is_some_and(|p| p.session != session || p.login_digest != key)
            {
                return json!({"error":"此账号已在通话中，请退出原通话或稍后重试"});
            }
            members.entry(user).or_insert_with(|| Peer {
                session: session.into(),
                login_digest: key.to_vec(),
                name: auth["name"].as_str().unwrap_or_default().into(),
                seen: Instant::now(),
                inbox: Inbox::default(),
            });
        }
        let Some(active) = calls.get_mut(&channel) else {
            return json!({"error":"通话已结束"});
        };
        let members = &mut active.members;
        let Some(me) = members
            .get_mut(&user)
            .filter(|p| p.session == session && p.login_digest == key)
        else {
            return json!({"error":"通话已过期"});
        };
        me.seen = Instant::now();
        match op {
            "rtc_leave" => {
                active.retain(|id, _| id != user);
                if active.members.is_empty() {
                    calls.remove(&channel);
                }
                json!({"ok":true})
            }
            "rtc_signal" => {
                let Some(to) = command["to"].as_i64() else {
                    return json!({"error":"未指定接收人"});
                };
                if to == user {
                    return json!({"error":"不能向自己发送信令"});
                }
                let Some(dst) = members.get_mut(&to) else {
                    return json!({"error":"对方已离开"});
                };
                let data = command["data"].to_string();
                if !command["data"].is_object() || data.len() > SIGNAL_LIMIT {
                    return json!({"error":"信令格式错误或过大"});
                }
                if !dst.inbox.enqueue(user, data) {
                    return json!({"ok":true,"retry":true});
                }
                json!({"ok":true})
            }
            "rtc_join" | "rtc_poll" => {
                let signals = me.inbox.drain();
                let peers: Vec<_> = members
                    .iter()
                    .filter(|(id, _)| **id != user)
                    .map(|(id, m)| json!({"id":id,"name":m.name}))
                    .collect();
                json!({"id":user,"name":auth["name"],"peers":peers,"signals":signals})
            }
            _ => json!({"error":"不支持的语音操作"}),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn signaling_budget_isolated_by_sender() {
        let mut inbox = Inbox::default();
        for id in 1..=128 {
            assert!(inbox.enqueue(id, json!({"message":id}).to_string()));
        }
        for _ in 1..SENDER_LIMIT {
            assert!(inbox.enqueue(1, "{}".into()));
        }
        assert!(!inbox.enqueue(1, "{}".into()));
        assert!(inbox.enqueue(129, "{}".into()));
        inbox.discard(&BTreeSet::from([1]));
        let signals = inbox.drain();
        assert_eq!(signals.len(), 128);
        assert!(signals.iter().all(|msg| msg["from"] != 1));
        assert_eq!(inbox.bytes, 0);
        let data = " ".repeat(SIGNAL_LIMIT);
        for id in 1..=(INBOX_LIMIT / (SIGNAL_LIMIT + SIGNAL_OVERHEAD)) {
            assert!(inbox.enqueue(id as i64, data.clone()));
        }
        assert!(!inbox.enqueue(999, data.clone()));
        inbox.discard(&BTreeSet::from([1]));
        assert!(inbox.enqueue(999, data));
    }
}
