//! The server handles signaling and optional TLS datagram forwarding. Social checks the session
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

type Room = (i64, i64);
type Delivery = std::sync::mpsc::SyncSender<(i64, Vec<u8>)>;
pub(crate) struct Route {
    room: Room,
    from: i64,
    ticket: [u8; 32],
}
type WebDelivery = tokio::sync::mpsc::Sender<Vec<u8>>;
pub(crate) struct WebRoute {
    origin: Route,
    pub(crate) to: i64,
    target: uuid::Uuid,
    binding: uuid::Uuid,
}
impl WebRoute {
    pub(crate) fn from(&self) -> i64 {
        self.origin.from
    }
}
struct Peer {
    web: bool,
    web_pipes: BTreeMap<i64, (uuid::Uuid, WebDelivery)>,
    generation: uuid::Uuid,
    ticket: String,
    sending: bool,
    delivery: Option<Delivery>,
    session: String,
    login_digest: Vec<u8>,
    name: String,
    seen: Instant,
    inbox: Inbox,
}

struct Channel {
    ring: String,
    created: Instant,
    answered: bool,
    server: i64,
    members: BTreeMap<i64, Peer>,
}
impl Channel {
    fn active(&self) -> bool {
        !self.members.is_empty()
            && (self.server != 0
                || if self.answered {
                    self.members.len() == 2
                } else {
                    self.created.elapsed().as_secs() < 45
                })
    }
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
                peer.web_pipes.retain(|id, _| !departed.contains(id));
            }
        }
    }
}

#[derive(Default)]
pub(crate) struct Calls(Mutex<BTreeMap<Room, Channel>>);

impl Calls {
    pub(crate) fn attach(&self, ticket: &[u8; 32], delivery: Option<Delivery>) -> Option<Route> {
        let mut calls = self.0.lock().unwrap();
        for (&room, c) in calls.iter_mut().filter(|(_, c)| c.active()) {
            for (&from, p) in &mut c.members {
                if p.web || p.ticket.as_bytes() != ticket || p.seen.elapsed().as_secs() >= 20 {
                    continue;
                }
                if let Some(tx) = delivery {
                    if p.delivery.is_some() {
                        return None;
                    }
                    p.delivery = Some(tx);
                } else {
                    if p.sending {
                        return None;
                    }
                    p.sending = true;
                }
                return Some(Route {
                    room,
                    from,
                    ticket: *ticket,
                });
            }
        }
        None
    }
    fn authorized<'a>(calls: &'a BTreeMap<Room, Channel>, route: &Route) -> Option<&'a Channel> {
        let c = calls.get(&route.room)?;
        let user = c.members.get(&route.from)?;
        (user.ticket.as_bytes() == route.ticket && user.seen.elapsed().as_secs() < 20 && c.active())
            .then_some(c)
    }
    pub(crate) fn live(&self, route: &Route) -> bool {
        Self::authorized(&self.0.lock().unwrap(), route).is_some()
    }
    pub(crate) fn forward(&self, route: &Route, to: i64, data: Vec<u8>) -> bool {
        let calls = self.0.lock().unwrap();
        let Some(c) = Self::authorized(&calls, route) else {
            return false;
        };
        Self::deliver(c, route.from, to, data);
        true
    }
    fn deliver(c: &Channel, from: i64, to: i64, data: Vec<u8>) {
        if !data.is_empty()
            && data.len() <= 4096
            && to != from
            && let Some(peer) = c.members.get(&to)
            && peer.seen.elapsed().as_secs() < 20
        {
            if let Some((_, tx)) = peer.web_pipes.get(&from) {
                let _ = tx.try_send(data);
            } else if let Some(tx) = &peer.delivery {
                let _ = tx.try_send((from, data));
            }
        }
    }
    // A browser has one TURN allocation per remote WebRTC peer. Both
    // generations must still be present when the allocation is bound.
    pub(crate) fn web_route(&self, username: &str) -> Option<(WebRoute, String)> {
        let (source, dest) = username.split_once('.')?;
        let source = uuid::Uuid::parse_str(source).ok()?;
        let target = uuid::Uuid::parse_str(dest).ok()?;
        if source == target {
            return None;
        }
        let calls = self.0.lock().unwrap();
        for (&room, c) in calls.iter().filter(|(_, c)| c.active()) {
            let Some((&from, p)) = c
                .members
                .iter()
                .find(|(_, p)| p.web && p.generation == source && p.seen.elapsed().as_secs() < 20)
            else {
                continue;
            };
            let (&to, _) = c
                .members
                .iter()
                .find(|(_, p)| p.generation == target && p.seen.elapsed().as_secs() < 20)?;
            let origin = Route {
                room,
                from,
                ticket: p.ticket.as_bytes().try_into().ok()?,
            };
            return Some((
                WebRoute {
                    origin,
                    to,
                    target,
                    binding: uuid::Uuid::new_v4(),
                },
                p.ticket.clone(),
            ));
        }
        None
    }
    pub(crate) fn bind_web(&self, route: &WebRoute, tx: WebDelivery) -> bool {
        let mut calls = self.0.lock().unwrap();
        if Self::authorized(&calls, &route.origin)
            .and_then(|c| c.members.get(&route.to))
            .is_none_or(|p| p.generation != route.target || p.seen.elapsed().as_secs() >= 20)
        {
            return false;
        }
        let c = calls.get_mut(&route.origin.room).unwrap();
        let p = c.members.get_mut(&route.from()).unwrap();
        // Chromium may race allocations on different network adapters.
        // They would all advertise the same logical address. Keep the
        // first live allocation instead of displacing the selected route.
        if p.web_pipes
            .get(&route.to)
            .is_some_and(|(_, tx)| !tx.is_closed())
        {
            return false;
        }
        p.web_pipes.insert(route.to, (route.binding, tx));
        true
    }
    pub(crate) fn web_live(&self, route: &WebRoute, data: Option<Vec<u8>>) -> bool {
        let calls = self.0.lock().unwrap();
        let Some(c) = Self::authorized(&calls, &route.origin) else {
            return false;
        };
        if c.members
            .get(&route.to)
            .is_none_or(|p| p.generation != route.target || p.seen.elapsed().as_secs() >= 20)
            || c.members[&route.from()]
                .web_pipes
                .get(&route.to)
                .is_none_or(|(binding, tx)| *binding != route.binding || tx.is_closed())
        {
            return false;
        }
        if let Some(bytes) = data {
            Self::deliver(c, route.from(), route.to, bytes);
        }
        true
    }
    pub(crate) fn incoming(&self, me: i64, items: &mut Value) {
        let calls = self.0.lock().unwrap();
        for f in items["items"].as_array_mut().into_iter().flatten() {
            let Some(other) = f["id"].as_i64() else {
                continue;
            };
            if f["status"] == "friend" {
                let pair = (me.min(other), me.max(other));
                if let Some(c) = calls.get(&pair)
                    && !c.answered
                    && c.active()
                    && c.members
                        .get(&other)
                        .is_some_and(|p| p.seen.elapsed().as_secs() < 20)
                {
                    f["incoming_call"] = json!(c.ring);
                    f["web_incoming_call"] = json!(c.ring);
                }
            }
        }
    }

    /// Only called after the database has authorized access to these channels.
    pub(crate) fn roster(&self, channels: &mut Value) {
        let calls = self.0.lock().unwrap();
        if let Some(items) = channels["items"].as_array_mut() {
            for item in items.iter_mut().filter(|item| item["kind"] == "voice") {
                let Some(channel) = item["id"].as_i64() else {
                    continue;
                };
                if let Some(room) = calls.get(&(channel, 0)) {
                    let ids: Vec<_> = room
                        .members
                        .iter()
                        .filter(|(_, peer)| peer.seen.elapsed().as_secs() < 20)
                        .map(|(id, _)| *id)
                        .collect();
                    item["participants"] = json!(ids);
                    item["web_participants"] = json!(ids);
                }
            }
        }
    }

    // All callers hold the Social database lock before entering signaling.
    // Remove revoked identities and pending ICE/SDP before any subsequent poll.
    pub(crate) fn revoke(&self, op: &str, q: &Value, me: i64, key: &[u8]) {
        let mut calls = self.0.lock().unwrap();
        calls.retain(|id, channel| {
            match op {
                "delete_channel" if id.1 == 0 && q["channel"] == id.0 => return false,
                "leave_server" if q["server"] == channel.server => channel.retain(|id, _| id != me),
                "kick" if q["server"] == channel.server => channel.retain(|id, _| q["user"] != id),
                "remove_friend"
                    if channel.server == 0
                        && ((id.0 == me && q["user"] == id.1)
                            || (id.1 == me && q["user"] == id.0)) =>
                {
                    return false;
                }
                "change_password" => channel.retain(|id, _| id != me),
                "logout_others" => channel.retain(|id, peer| id != me || peer.login_digest == key),
                "logout" => channel.retain(|_, peer| peer.login_digest != key),
                _ => (),
            }
            channel.active()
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
            channel.active()
        });
        let op = command["op"].as_str().unwrap_or_default();
        // One seat per user. Bind the transport to the authenticated session.
        let web = op.starts_with("web_");
        let disabled = auth["voice_restrictions"].as_i64().unwrap_or_default();
        let screen_blocked = disabled & crate::social::voice_rules::SCREEN != 0;
        // Older clients cannot apply a new restriction, even mid-call.
        if (screen_blocked || (!web && disabled != 0))
            && command["voice_rules"] != true
            && !matches!(op, "rtc_leave" | "web_leave")
        {
            return json!({"error":"此频道限制了通话功能，请更新客户端或刷新网页"});
        }
        if op == "web_signal" && screen_blocked && command["data"]["source"] == "screen" {
            return json!({"error":"此频道已禁用屏幕共享"});
        }
        let op = match op {
            "web_join" => "rtc_join",
            "web_decline" => "rtc_decline",
            "web_leave" => "rtc_leave",
            "web_poll" => "rtc_poll",
            "web_signal" => "rtc_signal",
            other => other,
        };
        let channel = if server == 0 {
            (user.min(channel), user.max(channel))
        } else {
            (channel, 0)
        };
        if op == "rtc_join" && command["relay_only"] != true {
            return json!({"error":"通话仅支持服务器中继，请更新桌面客户端或刷新网页"});
        }
        if op == "rtc_decline" || (op == "rtc_join" && !command["answer"].is_null()) {
            let ringing = server == 0
                && calls.get(&channel).is_some_and(|c| {
                    !c.answered && !c.members.contains_key(&user) && command["answer"] == c.ring
                });
            if !ringing {
                return json!({"error":"来电已结束"});
            }
            if op == "rtc_decline" {
                calls.remove(&channel);
                return json!({"ok":true});
            }
        }
        if op == "rtc_join" {
            let members = &mut calls
                .entry(channel)
                .or_insert_with(|| Channel {
                    server,
                    ring: uuid::Uuid::new_v4().simple().to_string(),
                    created: Instant::now(),
                    answered: false,
                    members: Default::default(),
                })
                .members;
            if members
                .get(&user)
                .is_some_and(|p| p.session != session || p.login_digest != key || p.web != web)
            {
                return json!({"error":"此账号已在通话中，请退出原通话或稍后重试"});
            }
            members.entry(user).or_insert_with(|| Peer {
                web,
                web_pipes: Default::default(),
                generation: uuid::Uuid::new_v4(),
                ticket: uuid::Uuid::new_v4().simple().to_string(),
                sending: false,
                delivery: None,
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
        if server == 0 && active.members.len() == 2 {
            active.answered = true;
        }
        let members = &mut active.members;
        let Some(me) = members
            .get_mut(&user)
            .filter(|p| p.session == session && p.login_digest == key && p.web == web)
        else {
            return json!({"error":"通话已过期"});
        };
        me.seen = Instant::now();
        match op {
            "rtc_leave" => {
                active.retain(|id, _| id != user);
                if !active.active() {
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
                if (web != dst.web || !command["generation"].is_null())
                    && command["generation"] != dst.generation.to_string()
                {
                    return json!({"error":"对方已重新加入通话"});
                }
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
                // Renew only after checking the existing call, login and session.
                // Rotating the ticket invalidates both old routes atomically.
                let renew = !web && op == "rtc_poll" && command["renew_relay"] == true;
                if renew {
                    me.ticket = uuid::Uuid::new_v4().simple().to_string();
                    me.sending = false;
                    me.delivery = None;
                }
                let ticket = (!web && (op == "rtc_join" || renew)).then(|| me.ticket.clone());
                let turn = (web && op == "rtc_join").then(
                    || json!({"generation":me.generation.to_string(),"credential":me.ticket}),
                );
                let signals = me.inbox.drain();
                let peers: Vec<_> = members
                    .iter()
                    .filter(|(id, _)| **id != user)
                    .map(|(id, m)| json!({"id":id,"name":m.name,"web":m.web,"generation":m.generation.to_string()}))
                    .collect();
                json!({"id":user,"relay_only":true,"turn":turn,"name":auth["name"],"peers":peers,"signals":signals,"relay_ticket":ticket,"voice_restrictions":disabled})
            }
            _ => json!({"error":"不支持的语音操作"}),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_routes_are_call_scoped_and_revoked_on_rejoin() {
        let calls = Calls::default();
        let join = |id, channel| {
            calls.rtc(
                json!({"id":id,"channel":channel,"server":7}),
                &[id as u8],
                &json!({"op":"web_join","relay_only":true,"session":"s".repeat(32)}),
            )
        };
        let a = join(1, 5);
        let b = join(2, 5);
        let other = join(3, 6);
        let address = |a: &Value, b: &Value| {
            format!(
                "{}.{}",
                a["turn"]["generation"].as_str().unwrap(),
                b["turn"]["generation"].as_str().unwrap()
            )
        };
        assert!(
            calls
                .attach(
                    a["turn"]["credential"]
                        .as_str()
                        .unwrap()
                        .as_bytes()
                        .try_into()
                        .unwrap(),
                    None
                )
                .is_none()
        );
        assert!(calls.web_route(&address(&a, &other)).is_none());
        assert!(calls.web_route(&address(&a, &a)).is_none());
        let (ab, password) = calls.web_route(&address(&a, &b)).unwrap();
        assert_eq!(password, a["turn"]["credential"]);
        let (ba, _) = calls.web_route(&address(&b, &a)).unwrap();
        let (tx, _rx) = tokio::sync::mpsc::channel(2);
        assert!(calls.bind_web(&ab, tx.clone()));
        assert!(!calls.bind_web(&ab, tx));
        let (tx, mut rx) = tokio::sync::mpsc::channel(2);
        assert!(calls.bind_web(&ba, tx));
        assert!(calls.web_live(&ab, Some(vec![42])));
        assert_eq!(rx.try_recv().unwrap(), vec![42]);
        calls.revoke("logout", &Value::Null, 2, &[2]);
        let next = join(2, 5);
        assert_ne!(next["turn"]["generation"], b["turn"]["generation"]);
        assert!(calls.web_route(&address(&a, &b)).is_none());
        assert!(!calls.web_live(&ab, Some(vec![43])));
        assert!(!calls.web_live(&ba, None));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn relay_tickets_are_single_use_per_direction_and_revoked_on_exit() {
        let calls = Calls::default();
        let join = json!({"op":"rtc_join","relay_only":true,"session":"s".repeat(32)});
        let ticket = |uid, channel| -> [u8; 32] {
            let auth = json!({"id":uid,"channel":channel,"server":1,"name":"peer"});
            let result = calls.rtc(auth, &[uid as u8], &join);
            result["relay_ticket"]
                .as_str()
                .unwrap()
                .as_bytes()
                .try_into()
                .unwrap()
        };
        let a = ticket(1, 4);
        let b = ticket(2, 4);
        let other = ticket(3, 9);
        let (tx, rx) = std::sync::mpsc::sync_channel(2);
        assert!(calls.attach(&[0; 32], None).is_none());
        let send = calls.attach(&a, None).unwrap();
        assert!(calls.attach(&a, None).is_none());
        let recv = calls.attach(&b, Some(tx.clone())).unwrap();
        assert!(calls.attach(&b, Some(tx)).is_none());
        let outside = calls.attach(&other, None).unwrap();
        assert!(calls.forward(&outside, 2, vec![9]));
        assert!(rx.try_recv().is_err());
        assert!(calls.forward(&send, 2, vec![42]));
        assert_eq!(rx.try_recv().unwrap(), (1, vec![42]));
        calls.revoke("logout", &Value::Null, 1, &[1]);
        assert!(!calls.forward(&send, 2, vec![42]));
        assert!(calls.live(&recv));
        calls.revoke("delete_channel", &json!({"channel":4}), 2, &[2]);
        assert!(!calls.live(&recv));
    }

    #[test]
    fn relay_renewal_requires_the_live_session_and_revokes_both_routes() {
        let calls = Calls::default();
        let auth = json!({"id":1,"channel":4,"server":7,"name":"peer"});
        let mut command = json!({"op":"rtc_join","relay_only":true,"session":"a".repeat(32)});
        let ticket = |reply: Value| -> [u8; 32] {
            reply["relay_ticket"]
                .as_str()
                .unwrap()
                .as_bytes()
                .try_into()
                .unwrap()
        };
        let old = ticket(calls.rtc(auth.clone(), &[1], &command));
        let send = calls.attach(&old, None).unwrap();
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let receive = calls.attach(&old, Some(tx)).unwrap();
        command["op"] = json!("rtc_poll");
        assert!(calls.rtc(auth.clone(), &[1], &command)["relay_ticket"].is_null());
        command["renew_relay"] = json!(true);
        assert!(calls.rtc(auth.clone(), &[2], &command)["error"].is_string());
        let mut other = command.clone();
        other["session"] = json!("b".repeat(32));
        assert!(calls.rtc(auth.clone(), &[1], &other)["error"].is_string());
        assert!(calls.live(&send) && calls.live(&receive));
        let fresh = ticket(calls.rtc(auth.clone(), &[1], &command));
        assert_ne!(old, fresh);
        assert!(!calls.live(&send) && !calls.live(&receive));
        assert!(matches!(
            rx.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Disconnected)
        ));
        assert!(calls.attach(&old, None).is_none());
        let new_route = calls.attach(&fresh, None).unwrap();
        assert!(calls.attach(&fresh, None).is_none());
        calls.revoke("kick", &json!({"server":7,"user":1}), 2, &[2]);
        assert!(!calls.live(&new_route));
        assert!(calls.rtc(auth, &[1], &command)["error"].is_string());
        assert!(calls.0.lock().unwrap().is_empty());
    }

    #[test]
    fn unanswered_direct_call_expires_even_if_the_caller_polls() {
        let calls = Calls::default();
        let auth = json!({"id":1,"channel":2,"server":0,"name":"caller"});
        let mut op = json!({"op":"rtc_join","relay_only":true,"session":"s".repeat(32)});
        calls.rtc(auth.clone(), &[1], &op);
        calls.0.lock().unwrap().get_mut(&(1, 2)).unwrap().created -=
            std::time::Duration::from_secs(46);
        op["op"] = json!("rtc_poll");
        assert!(calls.rtc(auth, &[1], &op)["error"].is_string());
        assert!(calls.0.lock().unwrap().is_empty());
    }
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
