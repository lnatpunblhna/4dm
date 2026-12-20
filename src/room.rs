pub use fourdm_server::protocol::*;
use std::{
    io::{self, Read, Write},
    net::{Shutdown, TcpStream, ToSocketAddrs},
    sync::mpsc::{self, Receiver},
    thread,
};
use uuid::Uuid;

pub(crate) fn connect(address: &str) -> io::Result<TcpStream> {
    let address = address.trim();
    let (host, port) = address
        .rsplit_once(':')
        .ok_or(io::ErrorKind::InvalidInput)?;
    if host.is_empty()
        || address.contains(['/', '\\'])
        || address.chars().any(char::is_whitespace)
        || !port.parse::<u16>().is_ok_and(|n| n > 0)
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let addrs = address.to_socket_addrs()?;
    let mut last = io::ErrorKind::AddrNotAvailable.into();
    for addr in addrs.take(4) {
        let socket = match TcpStream::connect_timeout(&addr, TIMEOUT) {
            Ok(s) => s,
            Err(e) => {
                last = e;
                continue;
            }
        };
        socket.set_nodelay(true)?;
        socket.set_read_timeout(Some(TIMEOUT))?;
        socket.set_write_timeout(Some(TIMEOUT))?;
        return Ok(socket);
    }
    Err(last)
}
pub(crate) fn header(socket: &mut (impl Read + Write), action: u8) -> io::Result<()> {
    let mut header = [0; 5];
    header[..4].copy_from_slice(MAGIC);
    header[4] = action;
    socket.write_all(&header)?;
    socket.flush()?;
    let mut magic = [0; 4];
    socket.read_exact(&mut magic)?;
    if &magic != MAGIC {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(())
}
pub(crate) fn handshake(address: &str, action: u8) -> io::Result<TcpStream> {
    let mut socket = connect(address)?;
    header(&mut socket, action)?;
    Ok(socket)
}
pub fn check(address: &str) -> io::Result<()> {
    let mut socket = handshake(address, CHECK)?;
    if read_status(&mut socket)? != 0 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(())
}

pub struct Room {
    pub invite: String,
    pub id: usize,
    pub tx: Out,
    pub rx: Receiver<Packet>,
    pub name: String,
    pub created: bool,
    socket: TcpStream,
}
impl Drop for Room {
    fn drop(&mut self) {
        let _ = self.socket.shutdown(Shutdown::Both);
    }
}
impl Room {
    pub fn connect(address: &str, invite: Option<&str>, name: &str) -> io::Result<Self> {
        let requested = invite
            .map(|s| Uuid::parse_str(s.trim()).map_err(|_| io::ErrorKind::InvalidInput))
            .transpose()?;
        let mut socket = handshake(address, if requested.is_some() { ENTER } else { CREATE })?;
        if let Some(id) = requested {
            socket.write_all(id.as_bytes())?;
        }
        Packet(JOIN, 0, name.as_bytes().to_vec()).write(&mut socket)?;
        let id = read_status(&mut socket)?;
        let mut bytes = [0; 16];
        socket.read_exact(&mut bytes)?;
        let code = Uuid::from_bytes(bytes);
        if requested.is_some_and(|r| r != code) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        socket.set_read_timeout(Some(IDLE_LIMIT))?;
        let tx = writer(socket.try_clone()?)?;
        let (events, rx) = mpsc::sync_channel(40);
        let mut reader = socket.try_clone()?;
        thread::spawn(move || {
            while let Ok(packet) = Packet::read(&mut reader) {
                if packet.0 == KEEPALIVE {
                    continue;
                }
                if events.send(packet).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            invite: code.simple().to_string(),
            id,
            tx,
            rx,
            socket,
            name: name.into(),
            created: requested.is_none(),
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use fourdm_server::Server;
    use std::{net::TcpListener, time::Duration};
    struct TestServer(String, Option<mpsc::Sender<()>>);
    impl TestServer {
        fn start() -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let (stop, rx) = mpsc::channel();
            thread::spawn(move || {
                let server = Server::default();
                for stream in listener.incoming() {
                    if rx.try_recv().is_ok() {
                        break;
                    }
                    server.accept(stream.unwrap());
                }
            });
            Self(addr.to_string(), Some(stop))
        }
    }
    impl Drop for TestServer {
        fn drop(&mut self) {
            let _ = self.1.take().unwrap().send(());
            let _ = TcpStream::connect(&self.0);
        }
    }
    fn next(room: &Room) -> Packet {
        room.rx.recv_timeout(Duration::from_secs(2)).unwrap()
    }
    #[test]
    fn check_needs_server_handshake() {
        for addr in [
            "",
            "localhost",
            ":80",
            "host:0",
            "host:99999",
            "http://localhost:80",
        ] {
            assert_eq!(check(addr).unwrap_err().kind(), io::ErrorKind::InvalidInput);
        }
        let other = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = other.local_addr().unwrap();
        thread::spawn(move || {
            let (mut socket, _) = other.accept().unwrap();
            socket.read_exact(&mut [0; 5]).unwrap();
            socket.write_all(b"NOPE").unwrap();
        });
        assert_eq!(
            check(&addr.to_string()).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        let server = TestServer::start();
        check(&server.0.replace("127.0.0.1", "localhost")).unwrap();
    }
    #[test]
    fn rooms_are_isolated_and_survive_creator_exit() {
        let server = TestServer::start();
        let addr = &server.0;
        let host = Room::connect(addr, None, "房主").unwrap();
        let other = Room::connect(addr, None, "另一间").unwrap();
        let code = host.invite.clone();
        assert_ne!(code, other.invite);
        let join = || Room::connect(addr, Some(&code), "访客");
        let guest = join().unwrap();
        assert!(matches!(next(&host), Packet(JOIN, 1, _)));
        assert!(matches!(next(&guest), Packet(JOIN, 0, _)));
        assert!(matches!(next(&guest), Packet(MIC, 0, _)));
        let mut jpeg = vec![];
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
            .encode(&[110; 16 * 16 * 3], 16, 16, image::ExtendedColorType::Rgb8)
            .unwrap();
        for (kind, data) in [
            (TEXT, "你好".as_bytes().to_vec()),
            (MIC, vec![1]),
            (AUDIO, vec![12; 640]),
            (SCREEN, jpeg),
            (STOP, vec![]),
        ] {
            guest.tx.send(Packet(kind, 3, data.clone())).unwrap();
            let Packet(k, id, d) = next(&host);
            assert_eq!((k, id, d), (kind, guest.id, data));
        }
        drop(host);
        assert!(matches!(next(&guest), Packet(LEFT, 0, _)));
        let peers: Vec<_> = (0..5).map(|_| join().unwrap()).collect();
        assert!(!peers[0].created);
        assert_eq!(peers[4].id, 5);
        assert!(matches!(next(&guest), Packet(JOIN, 0, _)));
        assert!(matches!(next(&guest), Packet(JOIN, 2, _)));
        assert!(matches!(next(&guest), Packet(JOIN, 3, _)));
        assert!(matches!(next(&guest), Packet(JOIN, 4, _)));
        assert!(matches!(next(&guest), Packet(JOIN, 5, _)));
        peers[4].tx.send(Packet(TEXT, 0, b"live".to_vec())).unwrap();
        assert!(matches!(next(&guest), Packet(TEXT, 5, _)));
        assert!(other.rx.try_recv().is_err());
        drop(peers);
        for _ in 0..5 {
            assert!(matches!(next(&guest), Packet(LEFT, _, _)));
        }
        drop(guest);
        for _ in 0..30 {
            thread::sleep(Duration::from_millis(10));
            if join()
                .err()
                .is_some_and(|e| e.kind() == io::ErrorKind::NotFound)
            {
                return;
            }
        }
        panic!("An empty room was not reclaimed");
    }
    #[test]
    fn rejects_bad_frames_before_allocating() {
        for header in [
            [SCREEN, 0, 255, 255, 255, 255],
            [MIC, 4, 0, 0, 0, 2],
            [TEXT, 0, 0, 0, 0, 0],
            [AUDIO, 0, 0, 0, 0, 2],
        ] {
            assert_eq!(
                Packet::read(&mut header.as_slice()).unwrap_err().kind(),
                io::ErrorKind::InvalidData
            );
        }
    }
}
