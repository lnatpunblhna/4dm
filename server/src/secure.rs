use super::*;
use rustls::{
    ServerConfig, ServerConnection, StreamOwned,
    pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
};
use std::{path::Path, sync::mpsc, time::Duration};

impl Server {
    pub fn with_tls(mut self, chain: &Path, key: &Path) -> io::Result<Self> {
        let certs = CertificateDer::pem_file_iter(chain)
            .map_err(io::Error::other)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(io::Error::other)?;
        let key = PrivateKeyDer::from_pem_file(key).map_err(io::Error::other)?;
        #[allow(
            deprecated,
            reason = "Use the ring provider on MSVC builds without a CMake dependency"
        )]
        let config =
            ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_protocol_versions(&[&rustls::version::TLS13])
                .map_err(io::Error::other)?
                .with_no_client_auth()
                .with_single_cert(certs, key)
                .map_err(io::Error::other)?;
        self.tls = Some(Arc::new(config));
        Ok(self)
    }
}

pub(super) fn serve(
    socket: TcpStream,
    social: &Social,
    config: Arc<ServerConfig>,
    pending: Pending,
) -> io::Result<()> {
    socket.set_nodelay(true)?;
    socket.set_read_timeout(Some(TIMEOUT))?;
    socket.set_write_timeout(Some(TIMEOUT))?;
    let conn = ServerConnection::new(config).map_err(io::Error::other)?;
    serve_stream(StreamOwned::new(conn, socket), social, pending, false)
}

pub(super) fn serve_stream(
    mut stream: StreamOwned<ServerConnection, TcpStream>,
    social: &Social,
    pending: Pending,
    prefixed: bool,
) -> io::Result<()> {
    let mut header = [MAGIC[0]; 5];
    stream.read_exact(&mut header[usize::from(prefixed)..])?;
    if &header[..4] != MAGIC {
        return Ok(());
    }
    stream.write_all(MAGIC)?;
    stream.flush()?;
    match header[4] {
        RPC => {
            stream.sock.set_read_timeout(Some(IDLE_LIMIT))?;
            rpc(&mut stream, social)?;
            stream.conn.send_close_notify();
            stream.flush()
        }
        RELAY_SEND | RELAY_RECV => {
            let socket = stream.sock.try_clone()?;
            relay(stream, &socket, social, pending, header[4])
        }
        _ => Ok(()),
    }
}

pub(super) fn relay(
    mut stream: impl Read + Write,
    socket: &TcpStream,
    social: &Social,
    pending: Pending,
    action: u8,
) -> io::Result<()> {
    let mut ticket = [0; 32];
    stream.read_exact(&mut ticket)?;
    let (tx, rx) = mpsc::sync_channel(256);
    let receive = action == RELAY_RECV;
    let route = social
        .calls
        .attach(&ticket, receive.then_some(tx))
        .ok_or(io::ErrorKind::PermissionDenied)?;
    drop(pending);
    stream.write_all(&[1])?;
    stream.flush()?;
    socket.set_read_timeout(Some(IDLE_LIMIT))?;
    if receive {
        loop {
            match rx.recv_timeout(Duration::from_secs(3)) {
                Ok((from, data)) if social.calls.live(&route) => {
                    write_datagram(&mut stream, from, &data)?
                }
                Ok(_) => break,
                Err(mpsc::RecvTimeoutError::Timeout) if social.calls.live(&route) => {
                    write_datagram(&mut stream, 0, &[])?
                }
                Err(_) => break,
            }
        }
    } else {
        loop {
            let (to, data) = read_datagram(&mut stream)?;
            if !social.calls.forward(&route, to, data) {
                break;
            }
        }
    }
    Ok(())
}
