//! Browser TURN/TCP and the native protocol share a listener. A TURN allocation
//! is a pair of in-memory queues for two live seats, never an outbound socket.
use super::*;
use crate::api::WebRoute;
use async_trait::async_trait;
use std::{net::SocketAddr, sync::OnceLock, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWrite, BufReader},
    sync::mpsc,
    time::{sleep, timeout},
};
use turn::{
    auth::AuthHandler,
    relay::RelayAddressGenerator,
    server::config::{ConnConfig, ServerConfig},
};
use webrtc_util::{Conn, Error, Result as ConnResult};

pub(super) fn listen(server: &Server, listener: TcpListener) -> io::Result<()> {
    listener.set_nonblocking(true)?;
    server
        .relay_port
        .store(listener.local_addr()?.port(), Ordering::Release);
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?
        .block_on(async {
            let listener = tokio::net::TcpListener::from_std(listener)?;
            loop {
                let (stream, remote) = match listener.accept().await {
                    Ok(pair) => pair,
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::ConnectionReset
                                | io::ErrorKind::ConnectionAborted
                                | io::ErrorKind::Interrupted
                        ) =>
                    {
                        continue;
                    }
                    Err(e) => return Err(e),
                };
                let pending = Pending(server.pending.clone());
                if pending.0.fetch_add(1, Ordering::Relaxed) >= 128 {
                    continue;
                }
                let app = server.clone();
                tokio::spawn(async move {
                    let _ = dispatch(app, stream, remote, pending).await;
                });
            }
        })
}

async fn dispatch(
    app: Server,
    stream: tokio::net::TcpStream,
    remote: SocketAddr,
    pending: Pending,
) -> io::Result<()> {
    let local = stream.local_addr()?;
    stream.set_nodelay(true)?;
    if let Some(config) = app.tls {
        let tls = timeout(
            TIMEOUT,
            tokio_rustls::TlsAcceptor::from(config).accept(stream),
        )
        .await??;
        if let Some((tls, pending)) = classify(tls, local, remote, &app.social, pending).await? {
            let (socket, conn) = tls.into_inner();
            let socket = socket.into_std()?;
            socket.set_nonblocking(false)?;
            socket.set_read_timeout(Some(TIMEOUT))?;
            socket.set_write_timeout(Some(TIMEOUT))?;
            thread::Builder::new().spawn(move || {
                let _ = secure::serve_stream(
                    rustls::StreamOwned::new(conn, socket),
                    &app.social,
                    pending,
                    true,
                );
            })?;
        }
    } else if let Some((stream, pending)) =
        classify(stream, local, remote, &app.social, pending).await?
    {
        let socket = stream.into_std()?;
        thread::Builder::new().spawn(move || {
            let _ = serve(socket, &app.rooms, &app.social, pending, true);
            app.rooms
                .lock()
                .unwrap()
                .retain(|_, r| r.strong_count() != 0);
        })?;
    }
    Ok(())
}

// Peek one decrypted byte. Leave it buffered for TURN framing or pass the
// consumed ECH2 prefix to the existing blocking native connection handler.
async fn classify<S: AsyncRead + AsyncWrite + Send + Sync + Unpin + 'static>(
    stream: S,
    local: SocketAddr,
    remote: SocketAddr,
    social: &Arc<Social>,
    pending: Pending,
) -> io::Result<Option<(S, Pending)>> {
    let mut stream = BufReader::with_capacity(1, stream);
    match timeout(TIMEOUT, stream.fill_buf()).await??.first() {
        Some(b'E') => return Ok(Some((stream.into_inner(), pending))),
        Some(0) => (),
        _ => return Ok(None),
    }
    let link = Arc::new(Binding {
        social: social.clone(),
        route: OnceLock::new(),
        allocated: Default::default(),
    });
    let conn = turn::stream::stream_conn(stream, local, remote);
    let weak = Arc::downgrade(&conn);
    let turn = turn::server::Server::new(ServerConfig {
        conn_configs: vec![ConnConfig {
            conn,
            relay_addr_generator: Box::new(Generator(link.clone())),
        }],
        realm: "4dm".into(),
        auth_handler: link.clone(),
        channel_bind_timeout: Duration::ZERO,
        alloc_close_notify: None,
    })
    .await
    .map_err(io::Error::other)?;
    let started = std::time::Instant::now();
    let mut permit = Some(pending);
    while weak.strong_count() != 0 {
        sleep(Duration::from_millis(500)).await;
        if link.allocated.load(Ordering::Acquire) {
            permit.take();
            if !link
                .route
                .get()
                .is_some_and(|(_, route)| social.calls.web_live(route, None))
            {
                break;
            }
        } else if started.elapsed() > TIMEOUT {
            break;
        }
    }
    let _ = timeout(TIMEOUT, turn.close()).await;
    Ok(None)
}

struct Binding {
    social: Arc<Social>,
    route: OnceLock<(String, Arc<WebRoute>)>,
    allocated: std::sync::atomic::AtomicBool,
}

fn denied() -> turn::Error {
    turn::Error::Other("invalid call binding".into())
}

impl AuthHandler for Binding {
    fn auth_handle(
        &self,
        username: &str,
        realm: &str,
        _: SocketAddr,
    ) -> Result<Vec<u8>, turn::Error> {
        if realm != "4dm" || username.len() != 73 {
            return Err(denied());
        }
        let (route, password) = self.social.calls.web_route(username).ok_or_else(denied)?;
        let bound = self
            .route
            .get_or_init(|| (username.into(), Arc::new(route)));
        if bound.0 != username {
            return Err(denied());
        }
        Ok(turn::auth::generate_auth_key(username, realm, &password))
    }
}

struct Generator(Arc<Binding>);
#[async_trait]
impl RelayAddressGenerator for Generator {
    fn validate(&self) -> Result<(), turn::Error> {
        Ok(())
    }
    fn supports_family(&self, v4: bool) -> bool {
        v4
    }
    async fn allocate_conn(
        &self,
        v4: bool,
        port: u16,
    ) -> Result<(Arc<dyn Conn + Send + Sync>, SocketAddr), turn::Error> {
        let (_, route) = self.0.route.get().ok_or_else(denied)?;
        if !v4 || port != 0 || self.0.allocated.load(Ordering::Acquire) {
            return Err(denied());
        }
        let (tx, rx) = mpsc::channel(256);
        if !self.0.social.calls.bind_web(route, tx) {
            return Err(denied());
        }
        self.0.allocated.store(true, Ordering::Release);
        let conn = Pipe {
            social: self.0.social.clone(),
            route: route.clone(),
            rx: tokio::sync::Mutex::new(rx),
        };
        Ok((Arc::new(conn), virtual_address(route.from())))
    }
}

// Must match fourdm_rtc::virtual_address. Only the authenticated user IDs
// select the route. This address is used solely for the ICE packet headers.
fn virtual_address(id: i64) -> SocketAddr {
    let b = id.to_be_bytes();
    SocketAddr::from(([10, b[4], b[5], b[6]], 10000 + u16::from(b[7])))
}

struct Pipe {
    social: Arc<Social>,
    route: Arc<WebRoute>,
    rx: tokio::sync::Mutex<mpsc::Receiver<Vec<u8>>>,
}

#[async_trait]
impl Conn for Pipe {
    async fn connect(&self, _: SocketAddr) -> ConnResult<()> {
        Err(Error::Other("relay only".into()))
    }
    async fn recv(&self, buf: &mut [u8]) -> ConnResult<usize> {
        self.recv_from(buf).await.map(|p| p.0)
    }
    async fn recv_from(&self, buf: &mut [u8]) -> ConnResult<(usize, SocketAddr)> {
        let data = self
            .rx
            .lock()
            .await
            .recv()
            .await
            .ok_or_else(|| Error::Other("left call".into()))?;
        if !self.social.calls.web_live(&self.route, None) {
            return Err(Error::Other("expired call".into()));
        }
        buf.get_mut(..data.len())
            .ok_or(Error::ErrBufferShort)?
            .copy_from_slice(&data);
        Ok((data.len(), virtual_address(self.route.to)))
    }
    async fn send(&self, buf: &[u8]) -> ConnResult<usize> {
        self.send_to(buf, virtual_address(self.route.to)).await
    }
    async fn send_to(&self, buf: &[u8], target: SocketAddr) -> ConnResult<usize> {
        if target != virtual_address(self.route.to)
            || buf.len() > 4096
            || !self.social.calls.web_live(&self.route, Some(buf.to_vec()))
        {
            return Err(Error::Other("invalid relay destination".into()));
        }
        Ok(buf.len())
    }
    fn local_addr(&self) -> ConnResult<SocketAddr> {
        Ok(virtual_address(self.route.from()))
    }
    fn remote_addr(&self) -> Option<SocketAddr> {
        None
    }
    async fn close(&self) -> ConnResult<()> {
        Ok(())
    }
    fn as_any(&self) -> &(dyn std::any::Any + Send + Sync) {
        self
    }
}
