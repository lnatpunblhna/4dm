//! End-to-end tests use an isolated loopback listener and a fresh DB per test.
use fourdm_server::Server;
use fourdm_server::protocol::{self, Packet};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

struct Database(PathBuf);
impl Database {
    fn new() -> Self {
        Self(std::env::temp_dir().join(format!("4dm-{}.sqlite3", uuid::Uuid::new_v4())))
    }
}
impl Drop for Database {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm"] {
            let mut path = self.0.as_os_str().to_owned();
            path.push(suffix);
            let _ = std::fs::remove_file(path);
        }
    }
}
struct Running {
    address: SocketAddr,
    stop: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}
impl Running {
    fn start(path: &Path) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = Server::open(path).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let done = stop.clone();
        let worker = thread::spawn(move || {
            for incoming in listener.incoming() {
                let stream = incoming.unwrap();
                if done.load(Ordering::Acquire) {
                    break;
                }
                server.accept(stream);
            }
        });
        Self {
            address,
            stop,
            worker: Some(worker),
        }
    }
    fn rpc(&self, bytes: &[u8]) -> Value {
        let mut socket = TcpStream::connect_timeout(&self.address, Duration::from_secs(2)).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        socket.set_nodelay(true).unwrap();
        socket.write_all(b"ECH2\x03").unwrap();
        let mut buf = [0; 4];
        socket.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"ECH2");
        socket
            .write_all(&(bytes.len() as u32).to_be_bytes())
            .unwrap();
        socket.write_all(bytes).unwrap();
        socket.read_exact(&mut buf).unwrap();
        let size = u32::from_be_bytes(buf) as usize;
        assert!((1..=12 * 1024 * 1024).contains(&size));
        let mut payload = vec![0; size];
        socket.read_exact(&mut payload).unwrap();
        assert_eq!(socket.read(&mut buf).unwrap(), 0);
        serde_json::from_slice(&payload).unwrap()
    }
    fn invoke(&self, user: &Value, mut req: Value) -> Value {
        req["token"] = user["token"].clone();
        self.rpc(&serde_json::to_vec(&req).unwrap())
    }
    fn ok(&self, user: &Value, req: Value) -> Value {
        let reply = self.invoke(user, req.clone());
        assert!(
            reply.is_object() && reply["error"].is_null(),
            "{} returned: {}",
            req["op"],
            reply
        );
        reply
    }
    fn deny(&self, user: &Value, req: Value) {
        let reply = self.invoke(user, req.clone());
        assert!(
            reply["error"].is_string(),
            "{} should have been denied",
            req["op"]
        );
    }
    fn register(&self, name: &str) -> Value {
        self.ok(
            &Value::Null,
            json!({"op":"register","name":name,"password":"sample-password"}),
        )
    }
}
impl Drop for Running {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = TcpStream::connect(self.address);
        self.worker.take().unwrap().join().unwrap();
    }
}

fn enter_room(
    server: &Running,
    code: Option<[u8; 16]>,
    name: &str,
) -> (TcpStream, usize, [u8; 16]) {
    let mut socket = TcpStream::connect(server.address).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    socket.set_nodelay(true).unwrap();
    let action = if code.is_some() {
        protocol::ENTER
    } else {
        protocol::CREATE
    };
    socket.write_all(&[b'E', b'C', b'H', b'2', action]).unwrap();
    let mut magic = [0; 4];
    socket.read_exact(&mut magic).unwrap();
    assert_eq!(&magic, protocol::MAGIC);
    if let Some(id) = code {
        socket.write_all(&id).unwrap();
    }
    Packet(protocol::JOIN, 0, name.as_bytes().to_vec())
        .write(&mut socket)
        .unwrap();
    let id = protocol::read_status(&mut socket).unwrap();
    let mut uuid = [0; 16];
    socket.read_exact(&mut uuid).unwrap();
    assert!(code.is_none_or(|requested| requested == uuid));
    (socket, id, uuid)
}

#[test]
fn temporary_room_extended_ids_full_roster_and_rejoin() {
    use protocol::{JOIN, LEFT, MIC, TEXT};
    let server = Running::start(Path::new(":memory:"));
    let (mut owner, id, code) = enter_room(&server, None, "user0");
    assert_eq!(id, 0);
    let mut guests = Vec::new();
    // Initial snapshot exceeds the 24-packet live media queue.
    for i in 1..=16 {
        let name = format!("user{i}");
        let (mut socket, id, _) = enter_room(&server, Some(code), &name);
        assert_eq!(id, i);
        let Packet(kind, actual, bytes) = Packet::read(&mut owner).unwrap();
        assert_eq!((kind, actual, bytes), (JOIN, id, name.into_bytes()));
        for j in 0..i {
            let Packet(kind, actual, bytes) = Packet::read(&mut socket).unwrap();
            assert_eq!(
                (kind, actual, bytes),
                (JOIN, j, format!("user{j}").into_bytes())
            );
            assert!(matches!(Packet::read(&mut socket).unwrap(), Packet(MIC,id,_) if id==j));
        }
        guests.push(socket);
    }
    // Identity comes from the connection, even when the packet claims a large ID.
    Packet(TEXT, 65537, b"hello".to_vec())
        .write(&mut guests[5])
        .unwrap();
    assert!(matches!(Packet::read(&mut owner).unwrap(), Packet(TEXT,6,body) if body==b"hello"));
    drop(guests.remove(3));
    assert!(matches!(
        Packet::read(&mut owner).unwrap(),
        Packet(LEFT, 4, _)
    ));
    let (_socket, id, _) = enter_room(&server, Some(code), "back");
    assert_eq!(id, 4);
    assert!(matches!(
        Packet::read(&mut owner).unwrap(),
        Packet(JOIN, 4, _)
    ));
}

#[test]
fn persistence_session_and_message_pagination() {
    let db = Database::new();
    let server = Running::start(&db.0);
    let guest = Value::Null;
    assert_eq!(
        server.ok(&guest, json!({"op":"hello"}))["version"],
        env!("CARGO_PKG_VERSION")
    );
    assert!(server.rpc(b"not JSON")["error"].is_string());
    server.deny(&guest, json!({"op":"servers"}));
    server.deny(
        &guest,
        json!({"op":"register","name":"user","password":"123"}),
    );
    let user = server.register("User");
    server.deny(
        &guest,
        json!({"op":"register","name":"user","password":"sample-password"}),
    );
    server.deny(
        &guest,
        json!({"op":"login","name":"User","password":"wrong-password"}),
    );
    let community = server.ok(&user, json!({"op":"create_server","name":"山海社区"}));
    let channels = server.ok(&user, json!({"op":"channels","server":community["id"]}));
    assert_eq!(channels["items"][0]["kind"], "text");
    assert_eq!(channels["items"][1]["kind"], "voice");
    let channel = &channels["items"][0]["id"];
    for i in 1..=103 {
        assert_eq!(
            server.ok(
                &user,
                json!({"op":"send","channel":channel,"text":i.to_string()})
            )["id"],
            i
        );
    }
    drop(server);
    let reopened = Running::start(&db.0);
    assert_eq!(
        reopened.ok(&user, json!({"op":"servers"}))["items"][0]["name"],
        "山海社区"
    );
    let recent = reopened.ok(&user, json!({"op":"messages","channel":channel}));
    assert_eq!(recent["items"].as_array().unwrap().len(), 100);
    assert_eq!(recent["items"][0]["text"], "4");
    assert_eq!(recent["items"][99]["text"], "103");
    let older = reopened.ok(&user, json!({"op":"messages","channel":channel,"before":4}));
    assert_eq!(older["items"].as_array().unwrap().len(), 3);
    let newer = reopened.ok(&user, json!({"op":"messages","channel":channel,"after":2}));
    assert_eq!(newer["items"][0]["text"], "3");
    assert_eq!(newer["items"][99]["text"], "102");
    reopened.ok(&user, json!({"op":"logout"}));
    reopened.deny(&user, json!({"op":"servers"}));
    let second = reopened.ok(
        &guest,
        json!({"op":"login","name":"user","password":"sample-password"}),
    );
    assert_eq!(second["id"], user["id"]);
    assert_ne!(second["token"], user["token"]);
}

#[test]
fn community_roles_attachments_and_private_messages() {
    let server = Running::start(Path::new(":memory:"));
    let owner = server.register("所有者");
    let member = server.register("朋友");
    let stranger = server.register("其他用户");
    let group = server.ok(&owner, json!({"op":"create_server","name":"开黑房"}));
    let id = &group["id"];
    let channel = server.ok(&owner, json!({"op":"channels","server":id}))["items"][0]["id"].clone();
    server.deny(&stranger, json!({"op":"members","server":id}));
    server.deny(
        &stranger,
        json!({"op":"send","channel":channel,"text":"hi"}),
    );
    server.deny(&owner, json!({"op":"leave_server","server":id}));
    let invite = server.ok(&owner, json!({"op":"rotate_invite","server":id}));
    server.deny(
        &member,
        json!({"op":"join_server","invite":group["invite"]}),
    );
    server.ok(
        &member,
        json!({"op":"join_server","invite":invite["invite"]}),
    );
    server.deny(
        &member,
        json!({"op":"create_channel","server":id,"name":"音乐","kind":"voice"}),
    );
    let file=server.ok(&owner,json!({"op":"send","channel":channel,"text":"图纸","filename":"file.txt","data":"SGVsbG8="}));
    let download = json!({"op":"download","file":file["id"]});
    assert_eq!(server.ok(&member, download.clone())["data"], "SGVsbG8=");
    server.deny(&stranger, download.clone());
    server.deny(&member, json!({"op":"delete_message","id":file["id"]}));
    server.deny(
        &member,
        json!({"op":"send","channel":channel,"filename":"../bad","data":"YQ=="}),
    );
    server.deny(
        &member,
        json!({"op":"send","channel":channel,"filename":"bad.png","data":"%%"}),
    );
    server.deny(
        &member,
        json!({"op":"set_role","server":id,"user":member["id"],"role":"admin"}),
    );
    server.ok(
        &owner,
        json!({"op":"set_role","server":id,"user":member["id"],"role":"admin"}),
    );
    server.deny(&member, json!({"op":"kick","server":id,"user":owner["id"]}));
    let new = server.ok(
        &member,
        json!({"op":"create_channel","server":id,"name":"音乐","kind":"voice"}),
    );
    server.ok(
        &member,
        json!({"op":"delete_channel","server":id,"channel":new["id"]}),
    );
    server.ok(&owner, json!({"op":"kick","server":id,"user":member["id"]}));
    server.deny(&member, download);
    server.deny(&member, json!({"op":"messages","channel":channel}));
    server.ok(&owner, json!({"op":"delete_message","id":file["id"]}));
    server.deny(
        &owner,
        json!({"op":"send","user":member["id"],"text":"未加好友"}),
    );
    server.ok(&owner, json!({"op":"add_friend","name":member["name"]}));
    server.deny(&owner, json!({"op":"accept_friend","user":member["id"]}));
    assert_eq!(
        server.ok(&member, json!({"op":"friends"}))["items"][0]["status"],
        "incoming"
    );
    server.ok(&member, json!({"op":"accept_friend","user":owner["id"]}));
    let dm = server.ok(
        &owner,
        json!({"op":"send","user":member["id"],"filename":"dm.txt","data":"YQ=="}),
    );
    let dm_download = json!({"op":"download","file":dm["id"]});
    server.deny(&stranger, dm_download.clone());
    server.deny(&member, json!({"op":"delete_message","id":dm["id"]}));
    assert_eq!(
        server.ok(&member, dm_download.clone())["filename"],
        "dm.txt"
    );
    assert_eq!(
        server.ok(&member, json!({"op":"messages","user":owner["id"]}))["items"][0]["file"],
        dm["id"]
    );
    server.ok(&owner, json!({"op":"remove_friend","user":member["id"]}));
    server.deny(&member, dm_download);
}

#[test]
fn voice_signals_lifecycle_and_revocation() {
    let server = Running::start(Path::new(":memory:"));
    let owner = server.register("房主");
    let guest = server.register("小明");
    let group = server.ok(&owner, json!({"op":"create_server","name":"聊天室"}));
    let channels = server.ok(&owner, json!({"op":"channels","server":group["id"]}));
    let channel = &channels["items"][1]["id"];
    let session = uuid::Uuid::new_v4().simple().to_string();
    let join = json!({"op":"rtc_join","channel":channel,"session":session});
    let poll = json!({"op":"rtc_poll","channel":channel,"session":session});
    let signal = json!({"op":"rtc_signal","channel":channel,"session":session,"to":guest["id"],"data":{"sdp":"synthetic"}});
    server.deny(&guest, join.clone());
    server.deny(
        &owner,
        json!({"op":"rtc_join","channel":channels["items"][0]["id"],"session":session}),
    );
    server.ok(&owner, join.clone());
    server.ok(&guest, json!({"op":"join_server","invite":group["invite"]}));
    assert_eq!(
        server.ok(&guest, join.clone())["peers"][0]["name"],
        owner["name"]
    );
    server.ok(&owner, signal.clone());
    assert_eq!(
        server.ok(&guest, poll.clone())["signals"],
        json!([{"from":owner["id"],"data":{"sdp":"synthetic"}}])
    );
    assert_eq!(server.ok(&guest, poll.clone())["signals"], json!([]));
    server.ok(
        &guest,
        json!({"op":"rtc_leave","channel":channel,"session":session}),
    );
    server.deny(&owner, signal.clone());
    server.ok(&guest, join);
    server.ok(&guest,json!({"op":"rtc_signal","channel":channel,"session":session,"to":owner["id"],"data":{"sdp":"obsolete"}}));
    server.ok(
        &owner,
        json!({"op":"kick","server":group["id"],"user":guest["id"]}),
    );
    server.deny(&guest, poll.clone());
    let after = server.ok(&owner, poll);
    assert_eq!(after["peers"], json!([]));
    assert_eq!(after["signals"], json!([]));
    server.deny(&owner, signal);
}

#[test]
fn six_voice_members_session_binding_and_logout() {
    let server = Running::start(Path::new(":memory:"));
    let users: Vec<_> = (0..6)
        .map(|i| server.register(&format!("user{i}")))
        .collect();
    let group = server.ok(&users[0], json!({"op":"create_server","name":"game"}));
    let channel =
        server.ok(&users[0], json!({"op":"channels","server":group["id"]}))["items"][1]["id"]
            .clone();
    let make =
        |op: &str, i: usize| json!({"op":op,"channel":channel,"session":format!("{i:032x}")});
    for (i, u) in users.iter().enumerate() {
        if i > 0 {
            server.ok(u, json!({"op":"join_server","invite":group["invite"]}));
        }
        let peers = server.ok(u, make("rtc_join", i));
        assert_eq!(peers["peers"].as_array().unwrap().len(), i);
    }
    for (i, u) in users.iter().enumerate() {
        let roster = server.ok(u, make("rtc_poll", i));
        let peers = roster["peers"].as_array().unwrap();
        assert_eq!(peers.len(), users.len() - 1);
        for peer in peers {
            assert_ne!(peer["id"], u["id"]);
            let mut message = make("rtc_signal", i);
            message["to"] = peer["id"].clone();
            message["data"] = json!({"offer":i});
            server.ok(u, message);
        }
        assert_eq!(roster["signals"].as_array().unwrap().len(), i);
    }
    let channels = server.ok(&users[0], json!({"op":"channels","server":group["id"]}));
    assert_eq!(
        channels["items"][1]["participants"]
            .as_array()
            .unwrap()
            .len(),
        6
    );
    server.ok(&users[5], make("rtc_leave", 5));
    let after = server.ok(&users[0], make("rtc_poll", 0));
    assert_eq!(after["peers"].as_array().unwrap().len(), 4);
    assert_eq!(after["signals"].as_array().unwrap().len(), 4);
    assert!(
        after["signals"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["from"] != users[5]["id"])
    );
    server.deny(&users[5], make("rtc_poll", 5));
    assert_eq!(
        server.ok(&users[5], make("rtc_join", 5))["peers"]
            .as_array()
            .unwrap()
            .len(),
        5
    );
    server.deny(&users[0], make("rtc_poll", 1));
    let alt = server.ok(
        &Value::Null,
        json!({"op":"login","name":"user1","password":"sample-password"}),
    );
    server.deny(&alt, make("rtc_poll", 1));
    server.deny(&alt, make("rtc_join", 1));
    server.ok(&users[1], json!({"op":"logout"}));
    server.deny(&users[1], make("rtc_poll", 1));
    server.ok(&users[4], make("rtc_join", 4));
    server.ok(&users[4], json!({"op":"leave_server","server":group["id"]}));
    server.ok(&alt, make("rtc_join", 1));
    server.ok(
        &users[0],
        json!({"op":"delete_channel","server":group["id"],"channel":channel}),
    );
    server.deny(&alt, make("rtc_poll", 1));
    server.deny(&users[0], make("rtc_join", 0));
}
