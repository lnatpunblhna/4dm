use rustls::{
    ClientConfig, ClientConnection, RootCertStore, StreamOwned,
    pki_types::{CertificateDer, ServerName, pem::PemObject},
};
use serde_json::{Value, json};
use std::io::{self, Read, Write};
use std::{
    net::TcpStream,
    sync::{Arc, OnceLock},
    time::Duration,
};

#[derive(Clone, Default)]
pub struct Client {
    pub addr: String,
    pub token: String,
    #[cfg(test)]
    pub trust: Option<Arc<ClientConfig>>,
}
const MAX: usize = 12 * 1024 * 1024;
type Secure = StreamOwned<ClientConnection, TcpStream>;
pub(crate) trait Tunnel: Read + Write + Send {
    fn socket(&self) -> &TcpStream;
}
impl Tunnel for Secure {
    fn socket(&self) -> &TcpStream {
        &self.sock
    }
}
impl Tunnel for TcpStream {
    fn socket(&self) -> &TcpStream {
        self
    }
}

fn tls_config() -> io::Result<Arc<ClientConfig>> {
    static CONFIG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    if let Some(config) = CONFIG.get() {
        return Ok(config.clone());
    }
    let config = make_config(std::env::var_os("FOURDM_CA_FILE").map(Into::into))?;
    Ok(CONFIG.get_or_init(|| config).clone())
}
pub(crate) fn make_config(extra: Option<std::path::PathBuf>) -> io::Result<Arc<ClientConfig>> {
    let mut roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    if let Some(path) = extra {
        let mut count = 0;
        for cert in CertificateDer::pem_file_iter(path).map_err(io::Error::other)? {
            roots
                .add(cert.map_err(io::Error::other)?)
                .map_err(io::Error::other)?;
            count += 1;
        }
        if count == 0 {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    #[allow(
        deprecated,
        reason = "Use the ring provider on MSVC builds without a CMake dependency"
    )]
    let config =
        ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(io::Error::other)?
            .with_root_certificates(roots)
            .with_no_client_auth();
    Ok(Arc::new(config))
}
impl Client {
    pub fn secure(&self) -> bool {
        self.addr.starts_with("tls://")
    }
    fn tls(&self, action: u8) -> io::Result<Secure> {
        let addr = self
            .addr
            .strip_prefix("tls://")
            .ok_or(io::ErrorKind::InvalidInput)?;
        let (host, _) = addr.rsplit_once(':').ok_or(io::ErrorKind::InvalidInput)?;
        let name = ServerName::try_from(host.trim_matches(['[', ']']).to_owned())
            .map_err(|_| io::ErrorKind::InvalidInput)?;
        #[cfg(test)]
        let config = match self.trust.clone() {
            Some(config) => config,
            None => tls_config()?,
        };
        #[cfg(not(test))]
        let config = tls_config()?;
        let conn = ClientConnection::new(config, name).map_err(io::Error::other)?;
        let mut stream = StreamOwned::new(conn, crate::room::connect(addr)?);
        crate::room::header(&mut stream, action)?;
        Ok(stream)
    }
    pub fn tunnel(&self, action: u8, ticket: &str) -> io::Result<Box<dyn Tunnel>> {
        if ticket.len() != 32 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut stream: Box<dyn Tunnel> = if self.secure() {
            Box::new(self.tls(action)?)
        } else {
            Box::new(crate::room::handshake(&self.addr, action)?)
        };
        stream.write_all(ticket.as_bytes())?;
        stream.flush()?;
        let mut ack = [0];
        stream.read_exact(&mut ack)?;
        if ack[0] != 1 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        stream
            .socket()
            .set_read_timeout(Some(Duration::from_secs(12)))?;
        Ok(stream)
    }

    pub(crate) fn request(&self, mut req: Value) -> io::Result<Value> {
        req["token"] = json!(self.token);
        let bytes = serde_json::to_vec(&req)?;
        if bytes.len() > MAX {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let retry = req["op"] == "send" && req["nonce"].is_string();
        // A stalled signaling request must leave time to retry before the
        // server expires this call. Keep the longer timeout for other RPCs.
        let timeout = match req["op"].as_str() {
            Some("rtc_poll" | "rtc_signal" | "rtc_leave") => crate::room::TIMEOUT,
            _ => Duration::from_secs(12),
        };
        drop(req);
        let result = self.transmit(&bytes, timeout);
        if retry
            && result.as_ref().is_err_and(|e| {
                matches!(
                    e.kind(),
                    io::ErrorKind::TimedOut
                        | io::ErrorKind::WouldBlock
                        | io::ErrorKind::UnexpectedEof
                        | io::ErrorKind::BrokenPipe
                        | io::ErrorKind::ConnectionReset
                        | io::ErrorKind::ConnectionAborted
                )
            })
        {
            return self.transmit(&bytes, timeout);
        }
        result
    }
    fn transmit(&self, bytes: &[u8], timeout: Duration) -> io::Result<Value> {
        if self.secure() {
            let stream = self.tls(3)?;
            stream.sock.set_read_timeout(Some(timeout))?;
            Self::exchange(stream, bytes)
        } else {
            let stream = crate::room::handshake(&self.addr, 3)?;
            stream.set_read_timeout(Some(timeout))?;
            Self::exchange(stream, bytes)
        }
    }
    fn exchange(mut stream: impl Read + Write, bytes: &[u8]) -> io::Result<Value> {
        stream.write_all(&(bytes.len() as u32).to_be_bytes())?;
        stream.write_all(bytes)?;
        stream.flush()?;
        let mut header = [0; 4];
        stream.read_exact(&mut header)?;
        let size = u32::from_be_bytes(header) as usize;
        if size == 0 || size > MAX {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut data = vec![0; size];
        stream.read_exact(&mut data)?;
        Ok(serde_json::from_slice(&data)?)
    }
    pub(crate) fn connection_error(&self, e: &io::Error) -> String {
        match e.kind() {
            _ if self.secure() => format!("TLS 连接失败，请检查地址、证书和服务端 ({e})"),
            io::ErrorKind::InvalidInput => "请使用 IP:端口 或 域名:端口 格式".to_owned(),
            io::ErrorKind::InvalidData | io::ErrorKind::UnexpectedEof => {
                "服务端版本不兼容，请使用 4dm 1.0".to_owned()
            }
            _ => format!("连接失败，请检查服务端与网络 ({})", e.kind()),
        }
    }
    pub fn rpc(&self, req: Value) -> Result<Value, String> {
        let reply = self.request(req).map_err(|e| self.connection_error(&e))?;
        if let Some(err) = reply["error"].as_str() {
            return Err(err.to_string());
        }
        Ok(reply)
    }
}

#[test]
fn lost_send_ack_reuses_the_same_payload_and_nonce() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let client = Client {
        addr: listener.local_addr().unwrap().to_string(),
        ..Client::default()
    };
    let worker = std::thread::spawn(move || {
        let mut previous = Vec::new();
        for attempt in 0..2 {
            let (mut socket, _) = listener.accept().unwrap();
            let mut header = [0; 5];
            socket.read_exact(&mut header).unwrap();
            assert_eq!(&header, b"ECH2\x03");
            socket.write_all(b"ECH2").unwrap();
            let mut len = [0; 4];
            socket.read_exact(&mut len).unwrap();
            let mut bytes = vec![0; u32::from_be_bytes(len) as usize];
            socket.read_exact(&mut bytes).unwrap();
            if attempt == 0 {
                previous = bytes;
                continue;
            }
            assert_eq!(bytes, previous);
            let reply = br#"{"id":7,"duplicate":true}"#;
            socket
                .write_all(&(reply.len() as u32).to_be_bytes())
                .unwrap();
            socket.write_all(reply).unwrap();
        }
    });
    let result=client.rpc(json!({"op":"send","nonce":uuid::Uuid::new_v4().to_string(),"text":"retry","channel":1})).unwrap();
    assert_eq!(result["id"], 7);
    worker.join().unwrap();
}
