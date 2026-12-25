//! Echo the fake browser microphone through the production signaling and
//! native Opus track. No desktop audio devices are opened.
use super::*;
use std::net::TcpListener;

#[test]
#[ignore = "requires node, playwright-core and a Chromium browser"]
fn browser_voice_round_trip() {
    let tcp = TcpListener::bind("127.0.0.1:0").unwrap();
    let http = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", http.local_addr().unwrap());
    let mut client = Client {
        addr: tcp.local_addr().unwrap().to_string(),
        ..Default::default()
    };
    let server = fourdm_server::Server::open(std::path::Path::new(":memory:")).unwrap();
    server.start_web(http, None).unwrap();
    thread::spawn(move || server.run(tcp));
    let user = client
        .rpc(json!({"op":"register","name":"Desktop","password":"test-password"}))
        .unwrap();
    client.token = user["token"].as_str().unwrap().to_owned();
    let me = user["id"].as_i64().unwrap();
    let group = client
        .rpc(json!({"op":"create_server","name":"Testing"}))
        .unwrap();
    let channels = client
        .rpc(json!({"op":"channels","server":group["id"]}))
        .unwrap();
    let channel = &channels["items"][1]["id"];
    let mut rtc = Session::browser(me).unwrap();
    let (signals, out) = mpsc::channel();
    let (input, roster) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let closed = stop.clone();
    let target = json!({"channel":channel});
    let sender = thread::spawn(move || signaling(client, target, None, closed, out, input, |_| {}));
    let mut child = std::process::Command::new("node")
        .args([
            "server/tests/mixed-voice.cjs",
            &url,
            group["invite"].as_str().unwrap(),
        ])
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(55);
    let mut mic = false;
    let mut echoed = 0;
    let mut decoded = false;
    let mut audio = Audio::configured(None, Some("4dm-test-no-speaker"));
    audio.deafen(true);
    let result = loop {
        if let Some(done) = child.try_wait().unwrap() {
            break done;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("browser timed out");
        }
        for reply in roster.try_iter() {
            let reply = reply.unwrap();
            rtc.update_roster(
                reply["peers"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|p| {
                        assert_eq!(p["web"], true);
                        (
                            p["id"].as_i64().unwrap(),
                            p["generation"].as_str().unwrap().to_owned(),
                        )
                    })
                    .collect(),
            );
            for msg in reply["signals"].as_array().unwrap() {
                rtc.signal(msg["from"].as_i64().unwrap(), msg["data"].clone());
            }
        }
        while let Some(e) = rtc.poll() {
            match e {
                Event::Signal(to, data) => signals.send((to, data)).unwrap(),
                Event::Connected(_, true) => {
                    rtc.send(STATE, json!({"mic":false}).to_string().into_bytes())
                }
                Event::Media(_, STATE, bytes) => {
                    mic = serde_json::from_slice::<V>(&bytes).unwrap()["mic"] == true;
                    rtc.send(STATE, bytes);
                }
                Event::Media(_, OPUS, bytes) if mic => {
                    assert_eq!(bytes[0], 0);
                    decoded |= audio.receive(1, &bytes[1..]);
                    rtc.send(OPUS, bytes);
                    echoed += 1;
                }
                _ => (),
            }
        }
        thread::sleep(Duration::from_millis(3));
    };
    stop.store(true, Ordering::Release);
    sender.join().unwrap();
    assert!(result.success(), "echoed {echoed} packets");
    println!("echoed {echoed} packets");
    assert!(echoed >= 10 && decoded);
}
