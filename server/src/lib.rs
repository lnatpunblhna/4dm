//! Community service and TCP media relay for trusted networks.
pub mod api;
pub mod protocol;
mod secure;
pub mod social;
mod web;
use protocol::*;
use social::Social;
use std::{
    collections::{BTreeMap, HashMap},
    io::{self, Read, Write},
    net::{Shutdown, TcpListener, TcpStream},
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicUsize, Ordering},
        mpsc::{SyncSender, TrySendError},
    },
    thread,
};
use uuid::Uuid;

struct Seat {
    name: Vec<u8>,
    mic: u8,
    tx: SyncSender<Arc<Packet>>,
    socket: TcpStream,
}
type Seats = BTreeMap<usize, Seat>;
type Rooms = Arc<Mutex<HashMap<Uuid, Weak<Mutex<Seats>>>>>;

fn relay(seats: &Seats, packet: Packet) {
    // Queued recipients share one copy of each screen or audio packet.
    let packet = Arc::new(packet);
    for (&id, s) in seats {
        if id == packet.1 {
            continue;
        }
        match s.tx.try_send(packet.clone()) {
            Ok(()) => (),
            // It's safe to skip old media, but a lost membership update
            // would leave a slow client with a permanently incorrect roster.
            Err(TrySendError::Full(_)) if matches!(packet.0, AUDIO | SCREEN) => (),
            Err(_) => {
                let _ = s.socket.shutdown(Shutdown::Both);
            }
        }
    }
}

const RPC: u8 = 3;
const RPC_LIMIT: usize = 12 * 1024 * 1024;
fn rpc(socket: &mut (impl Read + Write), social: &Social) -> io::Result<()> {
    let mut header = [0; 4];
    socket.read_exact(&mut header)?;
    let length = u32::from_be_bytes(header) as usize;
    if !(1..=RPC_LIMIT).contains(&length) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut input = vec![0; length];
    socket.read_exact(&mut input)?;
    let result = match serde_json::from_slice::<serde_json::Value>(&input) {
        Ok(command) => social.request(command),
        Err(_) => serde_json::json!({"error":"无效的请求格式"}),
    };
    let mut response = serde_json::to_vec(&result)?;
    if response.len() > RPC_LIMIT {
        response = serde_json::to_vec(&serde_json::json!({"error":"响应过大"}))?;
    }
    socket.write_all(&(response.len() as u32).to_be_bytes())?;
    socket.write_all(&response)
}
struct Pending(Arc<AtomicUsize>);
impl Drop for Pending {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}
fn serve(
    mut socket: TcpStream,
    rooms: &Rooms,
    social: &Social,
    pending: Pending,
) -> io::Result<()> {
    socket.set_nonblocking(false)?;
    socket.set_nodelay(true)?;
    socket.set_read_timeout(Some(TIMEOUT))?;
    socket.set_write_timeout(Some(TIMEOUT))?;
    let mut header = [0; 5];
    socket.read_exact(&mut header)?;
    if &header[..4] != MAGIC {
        return Ok(());
    }
    socket.write_all(MAGIC)?;
    let action = header[4];
    if action == RPC {
        socket.set_read_timeout(Some(IDLE_LIMIT))?;
        socket.set_write_timeout(Some(IDLE_LIMIT))?;
        return rpc(&mut socket, social);
    }
    if action == CHECK {
        return socket.write_all(&[0]);
    }
    let code = match action {
        CREATE => Uuid::new_v4(),
        ENTER => {
            let mut bytes = [0; 16];
            socket.read_exact(&mut bytes)?;
            Uuid::from_bytes(bytes)
        }
        _ => return Ok(()),
    };
    let Packet(JOIN, _, name) = Packet::read(&mut socket)? else {
        return Ok(());
    };
    if !std::str::from_utf8(&name).is_ok_and(|s| {
        !s.trim().is_empty() && s.chars().count() <= 12 && !s.contains(char::is_control)
    }) {
        return Ok(());
    }
    let seats = {
        let mut registry = rooms.lock().unwrap();
        if action == CREATE {
            let seats: Arc<Mutex<Seats>> = Default::default();
            registry.insert(code, Arc::downgrade(&seats));
            Some(seats)
        } else {
            registry.get(&code).and_then(Weak::upgrade)
        }
    };
    let Some(seats) = seats else {
        return socket.write_all(&[MISSING]);
    };
    drop(pending);
    let id = {
        let mut room = seats.lock().unwrap();
        let id = room
            .keys()
            .enumerate()
            .find_map(|(i, &key)| (i != key).then_some(i))
            .unwrap_or(room.len());
        write_status(&mut socket, id)?;
        socket.write_all(code.as_bytes())?;
        socket.set_read_timeout(Some(IDLE_LIMIT))?;
        let handle = socket.try_clone()?;
        let mut roster = Vec::with_capacity(2 * room.len());
        for (&peer, s) in room.iter() {
            roster.push(Packet(JOIN, peer, s.name.clone()));
            roster.push(Packet(MIC, peer, vec![s.mic]));
        }
        let tx = writer_with_roster(socket.try_clone()?, roster)?;
        relay(&room, Packet(JOIN, id, name.clone()));
        room.insert(
            id,
            Seat {
                name,
                mic: 0,
                tx,
                socket: handle,
            },
        );
        id
    };
    while let Ok(mut packet) = Packet::read(&mut socket) {
        if packet.0 == KEEPALIVE {
            continue;
        }
        if matches!(packet.0, JOIN | LEFT) {
            break;
        }
        packet.1 = id;
        let mut room = seats.lock().unwrap();
        if packet.0 == MIC {
            room.get_mut(&id).unwrap().mic = packet.2[0];
        }
        relay(&room, packet);
    }
    let mut room = seats.lock().unwrap();
    room.remove(&id);
    relay(&room, Packet(LEFT, id, vec![]));
    Ok(())
}

#[derive(Clone)]
pub struct Server {
    rooms: Rooms,
    pending: Arc<AtomicUsize>,
    social: Arc<Social>,
    tls: Option<Arc<rustls::ServerConfig>>,
}
impl Default for Server {
    fn default() -> Self {
        Self::open(std::path::Path::new(":memory:")).expect("create isolated database")
    }
}
impl Server {
    pub fn open(path: &std::path::Path) -> io::Result<Self> {
        Self::open_with_registration(path, true)
    }
    pub fn open_with_registration(path: &std::path::Path, registration: bool) -> io::Result<Self> {
        let mut social = Social::open(path)?;
        social.registration = registration;
        Ok(Self {
            rooms: Default::default(),
            pending: Default::default(),
            social: Arc::new(social),
            tls: None,
        })
    }
    // Bound simultaneous handshakes and RPCs. Joined room members no longer
    // occupy a handshake slot.
    pub fn accept(&self, mut socket: TcpStream) {
        let pending = Pending(self.pending.clone());
        if pending.0.fetch_add(1, Ordering::Relaxed) >= 128 {
            if self.tls.is_some() {
                return;
            }
            let _ = socket.set_write_timeout(Some(TIMEOUT));
            let _ = socket.write_all(MAGIC);
            let _ = socket.write_all(&[BUSY]);
            return;
        }
        let tls = self.tls.clone();
        let rooms = self.rooms.clone();
        let social = self.social.clone();
        let _ = thread::Builder::new().spawn(move || {
            if let Some(config) = tls {
                let _ = secure::serve(socket, &social, config, pending);
                return;
            }
            let _ = serve(socket, &rooms, &social, pending);
            rooms.lock().unwrap().retain(|_, r| r.strong_count() != 0);
        });
    }
    pub fn run(&self, listener: TcpListener) -> io::Result<()> {
        for incoming in listener.incoming() {
            match incoming {
                Ok(stream) => self.accept(stream),
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::Interrupted
                            | io::ErrorKind::ConnectionAborted
                            | io::ErrorKind::ConnectionReset
                    ) =>
                {
                    continue;
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }
}
