//! Keep the same call and WebRTC session across transient transport failures.
use super::*;
use crate::{client::Tunnel, settings::log_voice};
use fourdm_rtc::Relay;
use fourdm_server::protocol::{RELAY_RECV, RELAY_SEND, read_datagram, write_datagram};
use std::{io, net::Shutdown};

const POLL: Duration = Duration::from_millis(380);
// Leave room before the server expires an inactive call at 20 seconds.
const GRACE: Duration = Duration::from_secs(15);
const TIMEOUT_MESSAGE: &str = "语音连接恢复超时，请重新加入通话";

fn transient(error: &io::Error) -> bool {
    use io::ErrorKind::*;
    matches!(
        error.kind(),
        TimedOut
            | WouldBlock
            | Interrupted
            | UnexpectedEof
            | ConnectionReset
            | ConnectionAborted
            | ConnectionRefused
            | BrokenPipe
            | NotConnected
            | NetworkDown
            | HostUnreachable
            | NetworkUnreachable
            | AddrNotAvailable
    )
}

// Both directions belong to one ticket. Stop the other half on failure and
// return the original WebRTC queues to the signaling thread for reattachment.
fn pump(
    relay: &Relay,
    mut down: Box<dyn Tunnel>,
    mut up: Box<dyn Tunnel>,
    stop: &AtomicBool,
) -> io::Result<()> {
    let interrupt = down.socket().try_clone()?;
    let incoming = &relay.incoming;
    let wake = &relay.wake;
    thread::scope(|scope| {
        let reader = scope.spawn(move || {
            while !stop.load(Ordering::Acquire) {
                let packet = read_datagram(&mut down)?;
                if packet.0 != 0 && incoming.try_send(packet).is_ok() {
                    let _ = wake.wake();
                }
            }
            Ok(())
        });
        let mut last = Instant::now();
        let result = loop {
            if reader.is_finished() || stop.load(Ordering::Acquire) {
                break Ok(());
            }
            let packet = match relay.outgoing.recv_timeout(Duration::from_millis(100)) {
                Ok(packet) => packet,
                Err(mpsc::RecvTimeoutError::Timeout) if last.elapsed() < Duration::from_secs(3) => {
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => (0, vec![]),
                Err(mpsc::RecvTimeoutError::Disconnected) => break Ok(()),
            };
            if let Err(e) = write_datagram(&mut up, packet.0, &packet.1) {
                break Err(e);
            }
            last = Instant::now();
        };
        let _ = interrupt.shutdown(Shutdown::Both);
        result.and(
            reader
                .join()
                .unwrap_or_else(|_| Err(io::Error::other("中继读取线程已退出"))),
        )
    })
}

type Worker = thread::JoinHandle<(Relay, io::Result<()>)>;

struct Connection<'a> {
    client: &'a Client,
    destination: V,
    stop: Arc<AtomicBool>,
    notify: &'a dyn Fn(&'static str),
    joined: bool,
    last_ok: Instant,
    recovering: bool,
}

impl Connection<'_> {
    fn request(&self, op: &str, to: Id, data: V, renew: bool) -> io::Result<V> {
        let mut req = self.destination.clone();
        if op != "rtc_join" {
            req.as_object_mut().unwrap().remove("answer");
        }
        req["op"] = json!(op);
        req["voice_rules"] = V::Bool(true);
        req["to"] = json!(to);
        if op == "rtc_join" {
            req["relay_only"] = V::Bool(true);
        }
        let mut data = data;
        if let Some(generation) = data.as_object_mut().and_then(|d| d.remove("generation")) {
            req["generation"] = generation;
        }
        req["data"] = data;
        if renew {
            req["renew_relay"] = V::Bool(true);
        }
        self.client.request(req)
    }

    fn failure(&mut self, stage: &str, error: io::Error) -> Result<(), String> {
        let temporary = self.joined && transient(&error);
        let retry = temporary && self.last_ok.elapsed() < GRACE;
        if !retry || !self.recovering {
            log_voice(&format!(
                "{stage} {:?} tls={} retry={retry} elapsed_ms={}",
                error.kind(),
                self.client.secure(),
                self.last_ok.elapsed().as_millis()
            ));
        }
        if !retry {
            if temporary {
                return Err(TIMEOUT_MESSAGE.into());
            }
            return Err(self.client.connection_error(&error));
        }
        if !self.recovering {
            (self.notify)("语音连接中断，正在重连…");
            self.recovering = true;
        }
        Ok(())
    }

    fn healthy(&mut self) {
        if self.recovering {
            log_voice(&format!(
                "recovered elapsed_ms={}",
                self.last_ok.elapsed().as_millis()
            ));
            (self.notify)("语音连接已恢复");
            self.recovering = false;
        }
        self.last_ok = Instant::now();
    }

    fn send_signals(&mut self, out: &Receiver<(Id, V)>) -> Result<(), String> {
        let deadline = Instant::now() + POLL;
        while Instant::now() < deadline && !self.stop.load(Ordering::Acquire) {
            let Ok((to, data)) =
                out.recv_timeout(deadline.saturating_duration_since(Instant::now()))
            else {
                break;
            };
            match self.request("rtc_signal", to, data, false) {
                Ok(v) => {
                    if let Some(reason) = v["error"].as_str()
                        && !matches!(reason, "对方已离开" | "对方已重新加入通话")
                    {
                        return Err(rejected("rtc_signal", reason));
                    }
                }
                // Delivery is ambiguous. WebRTC renegotiates on its own timer.
                Err(e) => {
                    self.failure("rtc_signal", e)?;
                    break;
                }
            }
        }
        Ok(())
    }

    fn run(
        &mut self,
        mut relay: Option<Relay>,
        out: Receiver<(Id, V)>,
        input: &Sender<Result<V, String>>,
    ) -> Result<(), String> {
        let mut worker: Option<Worker> = None;
        while !self.stop.load(Ordering::Acquire) {
            if self.recovering && self.last_ok.elapsed() >= GRACE {
                log_voice("recovery timeout");
                return Err(TIMEOUT_MESSAGE.into());
            }
            if worker.as_ref().is_some_and(|w| w.is_finished()) {
                let (io, result) = worker
                    .take()
                    .unwrap()
                    .join()
                    .map_err(|_| "中继线程已退出")?;
                let Err(e) = result else { break };
                self.failure("relay", e)?;
                relay = Some(io);
            }
            let op = if self.joined { "rtc_poll" } else { "rtc_join" };
            let renew = self.joined && relay.is_some();
            let mut reply = match self.request(op, 0, V::Null, renew) {
                Ok(v) => v,
                Err(e) => {
                    self.failure(op, e)?;
                    thread::sleep(POLL);
                    continue;
                }
            };
            if let Some(reason) = reply["error"].as_str() {
                return Err(rejected(op, reason));
            }
            if !reply["id"].is_i64() {
                log_voice("invalid call response");
                return Err("无效的通话响应".into());
            }
            if !self.joined {
                self.joined = true;
                if reply["relay_only"] != true {
                    return Err("请更新服务端以使用中继通话".into());
                }
                self.last_ok = Instant::now();
            }
            if self.stop.load(Ordering::Acquire) {
                break;
            }
            if let Some(io) = relay.take() {
                let Some(ticket) = reply["relay_ticket"].as_str() else {
                    log_voice("relay renewal unsupported");
                    return Err("服务器未提供中继凭证，请重新加入通话并检查服务端版本".into());
                };
                let streams = self
                    .client
                    .tunnel(RELAY_RECV, ticket)
                    .and_then(|down| self.client.tunnel(RELAY_SEND, ticket).map(|up| (down, up)));
                match streams {
                    Ok((down, up)) => {
                        let stop = self.stop.clone();
                        // Discard stale voice and screen packets accumulated while offline.
                        if renew {
                            while io.outgoing.try_recv().is_ok() {}
                        }
                        worker = Some(thread::spawn(move || {
                            let result = pump(&io, down, up, &stop);
                            (io, result)
                        }));
                    }
                    Err(e) => {
                        self.failure("relay_open", e)?;
                        relay = Some(io);
                        thread::sleep(POLL);
                        continue;
                    }
                }
            } else if !worker.as_ref().is_some_and(|w| w.is_finished()) {
                self.healthy();
            }
            reply["relay_ticket"] = V::Null;
            if input.send(Ok(reply)).is_err() {
                break;
            }
            self.send_signals(&out)?;
        }
        Ok(())
    }
}

fn rejected(stage: &str, reason: &str) -> String {
    let category = match reason {
        "通话已过期" | "通话已结束" | "登录已过期，请重新登录" | "不是语音频道或无权加入" => {
            reason
        }
        _ => "server rejected request",
    };
    log_voice(&format!("{stage} {category}"));
    reason.into()
}

pub(super) fn signaling(
    client: Client,
    mut destination: V,
    relay: Relay,
    stop: Arc<AtomicBool>,
    out: Receiver<(Id, V)>,
    input: Sender<Result<V, String>>,
    notify: impl Fn(&'static str),
) {
    destination["session"] = json!(uuid::Uuid::new_v4().simple().to_string());
    let mut link = Connection {
        client: &client,
        destination,
        stop,
        notify: &notify,
        joined: false,
        last_ok: Instant::now(),
        recovering: false,
    };
    if let Err(e) = link.run(Some(relay), out, &input)
        && !link.stop.load(Ordering::Acquire)
    {
        let _ = input.send(Err(e));
    }
    if link.joined {
        let _ = link.request("rtc_leave", 0, V::Null, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn retry_only_live_calls_and_stop_at_the_grace_limit() {
        for addr in ["127.0.0.1:1", "tls://127.0.0.1:1"] {
            let client = Client {
                addr: addr.into(),
                ..Default::default()
            };
            let notices = Cell::new(0);
            let mut link = Connection {
                client: &client,
                destination: json!({}),
                stop: Default::default(),
                notify: &|_| notices.set(notices.get() + 1),
                joined: false,
                last_ok: Instant::now(),
                recovering: false,
            };
            let reset = || io::Error::from(io::ErrorKind::ConnectionReset);
            assert!(link.failure("rtc_join", reset()).is_err());
            link.joined = true;
            assert!(
                link.failure("rtc_poll", io::ErrorKind::InvalidData.into())
                    .is_err()
            );
            assert!(
                link.failure("relay_open", io::ErrorKind::PermissionDenied.into())
                    .is_err()
            );
            assert_eq!(notices.get(), 0);
            link.failure("rtc_signal", reset()).unwrap();
            link.failure("rtc_poll", io::ErrorKind::TimedOut.into())
                .unwrap();
            assert_eq!(notices.get(), 1);
            link.healthy();
            assert_eq!(notices.get(), 2);
            link.last_ok -= GRACE;
            assert_eq!(
                link.failure("rtc_poll", reset()).unwrap_err(),
                TIMEOUT_MESSAGE
            );
        }
    }
}
