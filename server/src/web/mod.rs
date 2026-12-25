//! Optional, same-origin browser interface to the exact same Social instance.
use super::{RPC_LIMIT, Server, Social};
use http_body_util::{BodyExt, Full, Limited};
use hyper::{
    Method, Request, Response, StatusCode,
    body::{Bytes, Incoming},
    header,
    server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::{TokioIo, TokioTimer};
use std::{convert::Infallible, io, net::TcpListener, sync::Arc, time::Duration};
use tokio::{sync::Semaphore, time::timeout};

struct Web {
    social: Arc<Social>,
    origins: Vec<String>,
    requests: Arc<Semaphore>,
    auth: Arc<Semaphore>,
    port: Arc<std::sync::atomic::AtomicU16>,
    tls: bool,
    relay_host: Option<String>,
}

type Reply = Response<Full<Bytes>>;
fn response(status: StatusCode, content: &str, data: impl Into<Bytes>) -> Reply {
    const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; \
        connect-src 'self'; img-src 'self' blob:; media-src 'self' blob:; \
        frame-ancestors 'none'; base-uri 'none'; form-action 'none'";
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, content)
        .header(header::CACHE_CONTROL, "no-store")
        .header("X-Content-Type-Options", "nosniff")
        .header("Referrer-Policy", "no-referrer")
        .header("Cross-Origin-Resource-Policy", "same-origin")
        .header("Content-Security-Policy", CSP)
        .body(Full::new(data.into()))
        .unwrap()
}
fn reject(status: StatusCode) -> Reply {
    response(
        status,
        "text/plain",
        status.canonical_reason().unwrap_or("Error"),
    )
}
fn origins(port: u16, public: Option<String>) -> io::Result<Vec<String>> {
    if let Some(url) = public {
        let authority = url
            .strip_prefix("https://")
            .and_then(|s| s.parse::<hyper::http::uri::Authority>().ok());
        if authority.is_none() || url.contains('@') {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Expected --web-origin https://hostname[:port] without a path",
            ));
        }
        return Ok(vec![url]);
    }
    let suffix = if port == 80 {
        String::new()
    } else {
        format!(":{port}")
    };
    Ok(["127.0.0.1", "localhost", "[::1]"]
        .map(|host| format!("http://{host}{suffix}"))
        .into())
}

impl Server {
    pub fn start_web(&self, listener: TcpListener, public: Option<String>) -> io::Result<()> {
        self.start_web_with_relay(listener, public, None)
    }
    pub fn start_web_with_relay(
        &self,
        listener: TcpListener,
        public: Option<String>,
        relay_host: Option<String>,
    ) -> io::Result<()> {
        if let Some(host) = &relay_host {
            let authority = host
                .parse::<hyper::http::uri::Authority>()
                .map_err(|_| io::ErrorKind::InvalidInput)?;
            if host.contains('@')
                || authority.port_u16().is_none_or(|p| p == 0)
                || authority.host().is_empty()
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "--web-relay requires HOST:PORT",
                ));
            }
        }
        let addr = listener.local_addr()?;
        let origins = origins(addr.port(), public)?;
        listener.set_nonblocking(true)?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()?;
        let web = Arc::new(Web {
            social: self.social.clone(),
            origins,
            port: self.relay_port.clone(),
            tls: self.tls.is_some(),
            relay_host,
            requests: Arc::new(Semaphore::new(32)),
            auth: Arc::new(Semaphore::new(3)),
        });
        println!(
            "4dm Web HTTP on {addr}. Allowed origins: {}",
            web.origins.join(", ")
        );
        std::thread::Builder::new()
            .name("web".into())
            .spawn(move || {
                runtime.block_on(async move {
                    let listener =
                        tokio::net::TcpListener::from_std(listener).expect("web listener");
                    let slots = Arc::new(Semaphore::new(256));
                    loop {
                        let permit = slots.clone().acquire_owned().await.unwrap();
                        let Ok((stream, _)) = listener.accept().await else {
                            tokio::time::sleep(Duration::from_millis(100)).await;
                            continue;
                        };
                        let web = web.clone();
                        tokio::spawn(async move {
                            let _permit = permit;
                            let service = service_fn(move |req| {
                                let web = web.clone();
                                async move { Ok::<_, Infallible>(web.handle(req).await) }
                            });
                            let connection = http1::Builder::new()
                                .timer(TokioTimer::new())
                                .header_read_timeout(Duration::from_secs(10))
                                .max_buf_size(32768)
                                .serve_connection(TokioIo::new(stream), service);
                            let _ = timeout(Duration::from_secs(120), connection).await;
                        });
                    }
                })
            })?;
        Ok(())
    }
}

impl Web {
    async fn watch(
        &self,
        body: Bytes,
        token: Option<String>,
        permit: tokio::sync::OwnedSemaphorePermit,
    ) -> Reply {
        use StatusCode as S;
        let Some(token) = token else {
            return reject(S::UNAUTHORIZED);
        };
        let Ok(mut q) = serde_json::from_slice::<serde_json::Value>(&body) else {
            return reject(S::BAD_REQUEST);
        };
        if !q.is_object() {
            return reject(S::BAD_REQUEST);
        }
        q["token"] = token.into();
        let social = self.social.clone();
        let Ok(result) = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            (social.watch_history(&q), q)
        })
        .await
        else {
            return reject(S::INTERNAL_SERVER_ERROR);
        };
        let (subscription, q) = result;
        let json = |v: serde_json::Value| response(S::OK, "application/json", v.to_string());
        let mut rx = match subscription {
            Ok(v) => v,
            Err(e) => return json(e),
        };
        let version = rx.borrow_and_update().to_string();
        if q["version"] != version {
            return json(serde_json::json!({"version":version}));
        }
        // Neither a DB connection nor a blocking worker is held while waiting.
        if timeout(Duration::from_secs(18), rx.changed())
            .await
            .is_err()
        {
            return json(serde_json::json!({"version":version}));
        }
        let social = self.social.clone();
        match tokio::task::spawn_blocking(move || social.watch_history(&q)).await {
            Ok(Ok(latest)) => json(serde_json::json!({"version":latest.borrow().to_string()})),
            Ok(Err(e)) => json(e),
            Err(_) => reject(S::INTERNAL_SERVER_ERROR),
        }
    }

    async fn handle(&self, req: Request<Incoming>) -> Reply {
        use StatusCode as S;
        let headers = req.headers();
        let Some(origin) = self.origins.iter().find(|url| {
            headers
                .get(header::HOST)
                .is_some_and(|h| h == url.split_once("://").unwrap().1)
        }) else {
            return reject(S::FORBIDDEN);
        };
        if req.method() == Method::GET {
            let (mime, body) = match req.uri().path() {
                "/" => ("text/html; charset=utf-8", include_str!("index.html")),
                "/style.css" => ("text/css; charset=utf-8", include_str!("style.css")),
                "/app.js" => ("text/javascript; charset=utf-8", include_str!("app.js")),
                "/community.js" => (
                    "text/javascript; charset=utf-8",
                    include_str!("community.js"),
                ),
                "/calls.js" => ("text/javascript; charset=utf-8", include_str!("calls.js")),
                "/station.jpg" => {
                    return response(
                        S::OK,
                        "image/jpeg",
                        Bytes::from_static(include_bytes!("station.jpg")),
                    );
                }
                "/logo.svg" => ("image/svg+xml", include_str!("logo.svg")),
                _ => return reject(S::NOT_FOUND),
            };
            return response(S::OK, mime, body);
        }
        let watch = req.uri().path() == "/watch";
        if req.method() != Method::POST || (!watch && req.uri().path() != "/api") {
            return reject(S::NOT_FOUND);
        }
        if !headers
            .get(header::ORIGIN)
            .is_some_and(|v| v == origin.as_str())
        {
            return reject(S::FORBIDDEN);
        }
        if !headers
            .get(header::CONTENT_TYPE)
            .is_some_and(|v| v == "application/json")
        {
            return reject(S::UNSUPPORTED_MEDIA_TYPE);
        }
        let token = headers
            .get(header::AUTHORIZATION)
            .and_then(|h| h.to_str().ok()?.strip_prefix("Bearer "))
            .map(str::to_owned);
        let Ok(permit) = self.requests.clone().try_acquire_owned() else {
            return reject(S::TOO_MANY_REQUESTS);
        };
        let body = match timeout(
            Duration::from_secs(30),
            Limited::new(req.into_body(), if watch { 1024 } else { RPC_LIMIT }).collect(),
        )
        .await
        {
            Ok(Ok(b)) => b.to_bytes(),
            Ok(Err(_)) => return reject(S::PAYLOAD_TOO_LARGE),
            Err(_) => return reject(S::REQUEST_TIMEOUT),
        };
        if watch {
            return self.watch(body, token, permit).await;
        }
        let social = self.social.clone();
        let auth = self.auth.clone();
        let relay_host = self.relay_host.clone();
        let port = self.port.load(std::sync::atomic::Ordering::Acquire);
        let tls = self.tls;
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            let Ok(mut q) = serde_json::from_slice::<serde_json::Value>(&body) else {
                return reject(S::BAD_REQUEST);
            };
            let Some(op) = q["op"].as_str() else {
                return reject(S::BAD_REQUEST);
            };
            let _auth = match op {
                "change_password" | "login" | "register" => {
                    if op == "change_password" {
                        let Some(token) = token else {
                            return reject(S::UNAUTHORIZED);
                        };
                        q["token"] = token.into();
                    }
                    match auth.try_acquire() {
                        Ok(p) => Some(p),
                        Err(_) => return reject(S::TOO_MANY_REQUESTS),
                    }
                }
                "hello" => None,
                "logout" | "logout_others" | "servers" | "channels" | "members"
                | "create_server" | "edit_server" | "join_server" | "create_channel"
                | "edit_channel" | "add_friend" | "accept_friend" | "remove_friend" | "friends"
                | "avatars" | "messages" | "inbox" | "send" | "download" | "edit_message"
                | "delete_message" | "mark_read" | "set_pin" | "set_bookmark" | "save_group"
                | "assign_group" | "delete_group" | "set_avatar" | "rotate_invite" | "kick"
                | "set_role" | "leave_server" | "delete_channel" | "web_decline"
                | "set_reaction" | "web_join" | "web_signal" | "web_poll" | "web_leave" => {
                    let Some(token) = token else {
                        return reject(S::UNAUTHORIZED);
                    };
                    q["token"] = token.into();
                    None
                }
                _ => return reject(S::FORBIDDEN),
            };
            let joining = q["op"] == "web_join";
            let mut result = social.request(q);
            if joining && result["error"].is_null() {
                result["turn"]["host"] = serde_json::json!(relay_host);
                result["turn"]["port"] = port.into();
                result["turn"]["tls"] = tls.into();
            }
            let Ok(bytes) = serde_json::to_vec(&result) else {
                return reject(S::INTERNAL_SERVER_ERROR);
            };
            if bytes.len() > RPC_LIMIT {
                return reject(S::PAYLOAD_TOO_LARGE);
            }
            response(S::OK, "application/json", bytes)
        })
        .await
        .unwrap_or_else(|_| reject(S::INTERNAL_SERVER_ERROR))
    }
}
