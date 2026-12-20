use std::{
    borrow::Borrow,
    io::{self, Read, Write},
    net::{Shutdown, TcpStream},
    sync::mpsc::{self, SyncSender},
    thread,
    time::Duration,
};

// Handshake prefix on each direction. Room media then uses length-prefixed packets.
pub const MAGIC: &[u8; 4] = b"ECH2";
pub const CHECK: u8 = 0;
pub const CREATE: u8 = 1;
pub const ENTER: u8 = 2;
pub const RELAY_SEND: u8 = 4;
pub const RELAY_RECV: u8 = 5;

/// A single WebRTC wire datagram. Zero length is reserved for a keepalive.
pub fn write_datagram(w: &mut impl Write, peer: i64, data: &[u8]) -> io::Result<()> {
    if data.len() > 4096 {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut frame = Vec::with_capacity(10 + data.len());
    frame.extend_from_slice(&peer.to_be_bytes());
    frame.extend_from_slice(&(data.len() as u16).to_be_bytes());
    frame.extend_from_slice(data);
    w.write_all(&frame)?;
    w.flush()
}
pub fn read_datagram(r: &mut impl Read) -> io::Result<(i64, Vec<u8>)> {
    let mut id = [0; 8];
    let mut len = [0; 2];
    r.read_exact(&mut id)?;
    r.read_exact(&mut len)?;
    let n = u16::from_be_bytes(len) as usize;
    if n > 4096 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut data = vec![0; n];
    r.read_exact(&mut data)?;
    Ok((i64::from_be_bytes(id), data))
}
pub const MISSING: u8 = 4;
pub const BUSY: u8 = 6;
const EXTENDED_ID: u8 = 255;
pub const JOIN: u8 = 1;
pub const LEFT: u8 = 2;
pub const TEXT: u8 = 3;
pub const AUDIO: u8 = 4;
pub const SCREEN: u8 = 5;
pub const STOP: u8 = 6;
pub const MIC: u8 = 7;
pub const KEEPALIVE: u8 = 8;
pub const TIMEOUT: Duration = Duration::from_secs(4);
pub const IDLE_LIMIT: Duration = Duration::from_secs(35);

// Preserve the original single-byte room handshake for existing seat IDs.
// In particular, seats 4 and 6 must never be mistaken for error codes.
pub fn read_status(stream: &mut impl Read) -> io::Result<usize> {
    let mut status = [0];
    stream.read_exact(&mut status)?;
    match status[0] {
        id @ 0..=3 => Ok(id.into()),
        EXTENDED_ID => extended_id(stream),
        MISSING => Err(io::ErrorKind::NotFound.into()),
        BUSY => Err(io::ErrorKind::ResourceBusy.into()),
        _ => Err(io::ErrorKind::InvalidData.into()),
    }
}

fn extended_id(stream: &mut impl Read) -> io::Result<usize> {
    let mut bytes = [0; 8];
    stream.read_exact(&mut bytes)?;
    usize::try_from(u64::from_be_bytes(bytes)).map_err(|_| io::ErrorKind::InvalidData.into())
}

pub(crate) fn write_status(stream: &mut impl Write, id: usize) -> io::Result<()> {
    if id <= 3 {
        return stream.write_all(&[id as u8]);
    }
    let mut response = [EXTENDED_ID; 9];
    response[1..].copy_from_slice(&(id as u64).to_be_bytes());
    stream.write_all(&response)
}

#[derive(Clone, Debug)]
pub struct Packet(pub u8, pub usize, pub Vec<u8>);
pub type Out = SyncSender<Packet>;
impl Packet {
    pub fn read(stream: &mut impl Read) -> io::Result<Self> {
        let mut h = [0; 6];
        stream.read_exact(&mut h)?;
        let n = u32::from_be_bytes(h[2..].try_into().unwrap()) as usize;
        let valid = match h[0] {
            JOIN => (1..=80).contains(&n),
            LEFT | STOP | KEEPALIVE => n == 0,
            TEXT => (1..=2048).contains(&n),
            AUDIO => n == 640,
            SCREEN => (1..=1024 * 1024).contains(&n),
            MIC => n == 1,
            _ => false,
        };
        if !valid {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let id = if h[1] == EXTENDED_ID {
            extended_id(stream)?
        } else {
            h[1].into()
        };
        let mut data = vec![0; n];
        stream.read_exact(&mut data)?;
        Ok(Self(h[0], id, data))
    }
    pub fn write(&self, stream: &mut impl Write) -> io::Result<()> {
        let mut bytes = Vec::with_capacity(self.2.len() + 14);
        bytes.extend([self.0, u8::try_from(self.1).unwrap_or(EXTENDED_ID)]);
        bytes.extend((self.2.len() as u32).to_be_bytes());
        if self.1 >= EXTENDED_ID as usize {
            bytes.extend((self.1 as u64).to_be_bytes());
        }
        bytes.extend(&self.2);
        stream.write_all(&bytes)
    }
}

pub fn writer(stream: TcpStream) -> io::Result<Out> {
    writer_with_roster(stream, Vec::new())
}

pub(crate) fn writer_with_roster<T: Borrow<Packet> + Send + 'static>(
    mut stream: TcpStream,
    roster: Vec<Packet>,
) -> io::Result<SyncSender<T>> {
    let (tx, rx) = mpsc::sync_channel::<T>(24);
    thread::Builder::new().spawn(move || {
        // A large roster is a snapshot and must not compete for space with
        // the bounded queue for in-flight messages.
        for packet in roster {
            if packet.write(&mut stream).is_err() {
                let _ = stream.shutdown(Shutdown::Both);
                return;
            }
        }
        loop {
            let result = match rx.recv_timeout(Duration::from_secs(10)) {
                Ok(packet) => packet.borrow().write(&mut stream),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    Packet(KEEPALIVE, 0, vec![]).write(&mut stream)
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            };
            if result.is_err() {
                break;
            }
        }
        let _ = stream.shutdown(Shutdown::Both);
    })?;
    Ok(tx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extended_member_ids_round_trip() {
        for id in [0, 3, 4, 5, 6, 254, 255, 256, 65537, usize::MAX] {
            let mut bytes = Vec::new();
            write_status(&mut bytes, id).unwrap();
            Packet(TEXT, id, b"abc".to_vec()).write(&mut bytes).unwrap();
            let mut input = bytes.as_slice();
            assert_eq!(read_status(&mut input).unwrap(), id);
            let Packet(kind, member, data) = Packet::read(&mut input).unwrap();
            assert_eq!((kind, member, data), (TEXT, id, b"abc".to_vec()));
            assert!(input.is_empty());
        }
        assert!(read_status(&mut [EXTENDED_ID, 0].as_slice()).is_err());
        assert!(Packet::read(&mut [TEXT, EXTENDED_ID, 0, 0, 0, 1, 1].as_slice()).is_err());
    }
}
