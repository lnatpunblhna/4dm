// Browser pairs use audio/video transceivers, with the lower ID offering.
// For mixed pairs the desktop offers audio and a microphone state channel.
// Switching from camera to display uses replaceTrack, without renegotiation.
export function browserCall({ $, el, btn, api, notice, refresh }) {
  let current = null;
  const request = (c, op, extra = {}, keepalive = false) =>
    api("web_" + op, { ...c.target, session: c.session, voice_rules: true, ...extra }, keepalive);
  function tile(name, local) {
    const video = el("video"),
      caption = el("figcaption", "truncate", name);
    video.playsInline = true;
    video.autoplay = true;
    video.muted = local;
    video.hidden = true;
    const fig = el("figure", "", video, caption);
    const expand = btn("全屏", "expand", () => video.requestFullscreen());
    expand.hidden = true;
    fig.append(expand);
    if (!local) {
      const volume = el("input", "volume");
      volume.type = "range";
      volume.min = 0;
      volume.max = 100;
      volume.value = 100;
      volume.setAttribute("aria-label", name + " 的音量");
      volume.oninput = () => {
        video.volume = Number(volume.value) / 100;
        video.muted = video.volume === 0;
      };
      fig.append(volume);
    }
    $("videos").append(fig);
    const play = btn(
      "播放声音",
      "voice",
      async () => {
        await video.play();
        play.remove();
      },
      "",
      "播放声音",
    );
    return {
      fig,
      video,
      caption,
      display(show) {
        video.hidden = !show;
        expand.hidden = !show;
      },
      play() {
        video
          .play()
          .then(() => play.remove())
          .catch(() => fig.append(play));
      },
    };
  }
  function controls(c) {
    if (c !== current) return;
    const online = [...c.peers.values()].filter((p) => p.pc.connectionState === "connected").length;
    const status = c.failures
      ? "正在重连…"
      : c.target.user && !c.peers.size
        ? "等待接听…"
        : online + "/" + c.peers.size + " 已连接";
    const buttons = [el("span", "stretch truncate", c.name + " · " + status)];
    for (const [device, label, image] of [
      ["audio", "麦克风", "mic"],
      ["camera", "摄像头", "camera"],
      ["screen", "共享屏幕", "screen"],
    ]) {
      if (device === "screen" && !navigator.mediaDevices?.getDisplayMedia) continue;
      const enabled = device === "audio" ? !!c.audio : device === c.source;
      const b = btn(
        (enabled ? "关闭" : "开启") + label,
        image,
        () => toggle(c, device),
        enabled ? "active" : "",
      );
      b.setAttribute("aria-pressed", enabled);
      b.disabled = c.changing || (device === "screen" && c.screenBlocked);
      if (device === "screen" && c.screenBlocked) b.title = "此频道已禁用屏幕共享";
      buttons.push(b);
    }
    buttons.push(btn("离开通话", "exit", () => leave(), "danger"));
    $("controls").replaceChildren(...buttons);
  }
  async function signal(c, p, data) {
    for (let attempt = 0; attempt < 4 && c === current && c.peers.get(p.id) === p; attempt++) {
      if (!(await request(c, "signal", { to: p.id, generation: p.generation, data })).retry) return;
      await new Promise((resolve) => setTimeout(resolve, 300));
    }
  }
  function media(c) {
    return { mic: !!c.audio, source: c.source };
  }
  function sendMic(c, p) {
    if (p.state?.readyState === "open") p.state.send(JSON.stringify({ mic: !!c.audio }));
  }
  async function toggle(c, device) {
    if (c !== current || c.changing) return;
    if (device === "screen" && c.screenBlocked) return;
    const kind = device === "audio" ? "audio" : "video";
    const enable = kind === "audio" ? !c.audio : c.source !== device;
    c.changing = true;
    controls(c);
    try {
      let next = null;
      if (enable) {
        const stream =
          device === "screen"
            ? await navigator.mediaDevices.getDisplayMedia({ video: true, audio: false })
            : await navigator.mediaDevices.getUserMedia(
                kind === "audio"
                  ? {
                      audio: {
                        echoCancellation: true,
                        noiseSuppression: true,
                        autoGainControl: true,
                        sampleRate: { ideal: 48000 },
                        channelCount: { ideal: 1 },
                      },
                    }
                  : { video: { width: { ideal: 960 } } },
              );
        next = stream.getTracks()[0];
        if (kind === "audio" && "contentHint" in next) next.contentHint = "speech";
        if (current !== c || (device === "screen" && c.screenBlocked)) {
          next.stop();
          return;
        }
        next.onended = () => {
          if (c[kind] === next) toggle(c, device);
        };
      }
      c[kind]?.stop();
      c[kind] = next;
      if (kind === "video") {
        c.source = next ? device : null;
        c.local.video.srcObject = next ? new MediaStream([next]) : null;
        c.local.display(!!next);
      }
      c.local.caption.textContent = c.audio ? "我 · 麦克风已开" : "我 · 已静音";
      controls(c);
      const results = await Promise.allSettled(
        [...c.peers.values()].map(async (p) => {
          if (!p[kind]) return;
          await p[kind].sender.replaceTrack(next);
          if (p.native) sendMic(c, p);
          else await signal(c, p, media(c));
        }),
      );
      if (results.some((x) => x.status === "rejected")) notice("部分连接未能切换设备，请重新加入");
    } catch (e) {
      notice(e.name === "NotAllowedError" ? "未授予采集权限" : e.message);
    } finally {
      c.changing = false;
      controls(c);
    }
  }
  function drop(c, id) {
    const p = c.peers.get(id);
    if (!p) return;
    c.peers.delete(id);
    p.pc.close();
    p.tile.video.srcObject = null;
    p.tile.fig.remove();
  }
  function peer(c, user) {
    const { host, port, tls, generation, credential } = c.turn;
    const endpoint = host || location.hostname + ":" + port;
    const pc = new RTCPeerConnection({
      iceTransportPolicy: "relay",
      bundlePolicy: "max-bundle",
      iceServers: [
        {
          urls: (tls ? "turns:" : "turn:") + endpoint + "?transport=tcp",
          username: generation + "." + user.generation,
          credential,
        },
      ],
    });
    const p = { id: user.id, generation: user.generation, pc, tile: tile(user.name, false) };
    c.peers.set(p.id, p);
    p.native = user.web === false;
    if (p.native) {
      p.tile.caption.textContent = user.name + " · 正在连接中继";
      pc.ondatachannel = ({ channel }) => {
        if (channel.label !== "echo/state") return channel.close();
        p.state = channel;
        channel.binaryType = "arraybuffer";
        channel.onopen = () => sendMic(c, p);
        channel.onmessage = ({ data }) => {
          if (data.byteLength > 512 || data.length > 512) return;
          try {
            const state = JSON.parse(typeof data === "string" ? data : new TextDecoder().decode(data));
            p.tile.caption.textContent = user.name + " · 桌面端" + (state.mic ? "" : " · 已静音");
          } catch {
            // Ignore malformed state without interrupting the media track.
          }
        };
        sendMic(c, p);
      };
    } else if (c.uid < user.id)
      for (const k of ["audio", "video"]) p[k] = pc.addTransceiver(c[k] || k, { direction: "sendrecv" });
    const remote = new MediaStream();
    p.tile.video.srcObject = remote;
    pc.ontrack = (event) => {
      if (p.native && event.track.kind !== "audio") return;
      remote.addTrack(event.track);
      p.tile.play();
    };
    pc.onconnectionstatechange = () => {
      controls(c);
      if (pc.connectionState === "failed" && current === c)
        notice(user.name + " 连接失败，请检查网络或中继配置");
    };
    return p;
  }
  async function describe(c, p) {
    const pc = p.pc;
    await pc.setLocalDescription();
    if (pc.iceGatheringState !== "complete")
      await new Promise((resolve) => {
        const finish = () => {
          clearTimeout(timer);
          pc.removeEventListener("icegatheringstatechange", done);
          resolve();
        };
        const done = () => {
          if (pc.iceGatheringState === "complete") finish();
        };
        const timer = setTimeout(finish, 5500);
        pc.addEventListener("icegatheringstatechange", done);
      });
    if (current !== c || c.peers.get(p.id) !== p) return;
    const candidates = pc.localDescription.sdp
      .split(/\r?\n/)
      .filter((line) => line.startsWith("a=candidate:"));
    if (!candidates.length || candidates.some((line) => !line.includes(" typ relay"))) {
      notice("无法连接语音中继，请检查服务器的 TCP 端口和证书后重新加入");
      return;
    }
    await signal(c, p, {
      description: pc.localDescription,
      ...(p.native ? { seq: p.seq } : media(c)),
    });
  }
  async function answer(c, p, sdp) {
    await p.pc.setRemoteDescription(sdp);
    for (const t of p.pc.getTransceivers()) {
      const k = t.receiver.track.kind;
      if (p.native && k !== "audio") {
        t.direction = "inactive";
        continue;
      }
      t.direction = "sendrecv";
      p[k] = t;
      await t.sender.replaceTrack(c[k] || null);
    }
    await describe(c, p);
  }
  async function update(c, { peers, signals, voice_restrictions = 0 }) {
    if (c !== current) return;
    c.screenBlocked = !!(voice_restrictions & 2);
    if (c.screenBlocked && c.source === "screen") {
      c.video.stop();
      c.video = c.source = null;
      c.local.video.srcObject = null;
      c.local.display(false);
      for (const p of c.peers.values()) {
        p.video?.sender.replaceTrack(null).catch(() => {});
        if (!p.native) signal(c, p, media(c)).catch(() => {});
      }
      notice("频道已禁用屏幕共享，已停止共享");
    }
    for (const [id, p] of c.peers)
      if (!peers.some((u) => u.id === id && u.generation === p.generation)) drop(c, id);
    const tasks = [];
    for (const user of peers) {
      let p = c.peers.get(user.id);
      if (!p) {
        p = peer(c, user);
        if (!p.native && c.uid < user.id) tasks.push(describe(c, p));
      }
      if (p.native) {
        // A retry is a fresh ICE/DTLS association. Answer only the latest offer.
        const offer = signals.findLast(
          ({ from, data }) =>
            from === user.id && data.description?.type === "offer" && Number.isSafeInteger(data.seq),
        )?.data;
        if (!offer) continue;
        if (p.seq !== undefined) {
          drop(c, user.id);
          p = peer(c, user);
        }
        p.seq = offer.seq;
        tasks.push(answer(c, p, offer.description));
        continue;
      }
      for (const { from, data } of signals) {
        if (from !== user.id) continue;
        p.source = data.source;
        p.tile.caption.textContent = user.name + (data.mic ? "" : " · 已静音");
        const sdp = data.description;
        if (!sdp || sdp.type !== (c.uid < from ? "answer" : "offer")) continue;
        tasks.push(sdp.type === "offer" ? answer(c, p, sdp) : p.pc.setRemoteDescription(sdp));
      }
    }
    for (const p of c.peers.values()) {
      if (c.screenBlocked && p.source === "screen") p.source = null;
      p.tile.display(!!p.source);
    }
    controls(c);
    const results = await Promise.allSettled(tasks);
    if (results.some((x) => x.status === "rejected") && c === current) notice("部分连接协商失败，请重新加入");
  }
  async function poll(c) {
    if (current !== c) return;
    try {
      const data = await request(c, "poll");
      c.failures = 0;
      c.lastSeen = Date.now();
      await update(c, data);
      if (current === c) setTimeout(() => poll(c), 850);
    } catch (e) {
      if (current === c) {
        if (e.transient && ++c.failures <= 2 && Date.now() - c.lastSeen < 10000) {
          controls(c);
          setTimeout(() => poll(c), 500 * c.failures);
          return;
        }
        notice(e.message);
        await leave();
      }
    }
  }
  async function leave() {
    const c = current;
    if (!c) return;
    current = null;
    c.audio?.stop();
    c.video?.stop();
    for (const id of c.peers.keys()) drop(c, id);
    $("call").hidden = true;
    $("videos").replaceChildren();
    $("controls").replaceChildren();
    await request(c, "leave", {}, true).catch(() => {});
    refresh();
  }
  async function join(room, answer) {
    if (current) return notice("请先离开当前通话");
    if (!window.isSecureContext || !window.RTCPeerConnection) return notice("通话需要 HTTPS 或本机浏览器");
    const c = {
      target: room.kind ? { channel: room.id } : { user: room.id },
      failures: 0,
      lastSeen: Date.now(),
      name: room.name,
      session: crypto.randomUUID().replaceAll("-", ""),
      peers: new Map(),
      source: null,
    };
    current = c;
    try {
      const result = await request(c, "join", { answer, relay_only: true });
      if (current !== c) {
        await request(c, "leave");
        return;
      }
      c.uid = result.id;
      c.turn = result.turn;
      if (!result.relay_only || !c.turn?.credential || !(c.turn.host || c.turn.port))
        throw new Error("语音中继不可用，请检查服务端版本和端口");
      $("incoming").replaceChildren();
      c.local = tile("我 · 已静音", true);
      $("call").hidden = false;
      controls(c);
      refresh();
      await update(c, result);
      await poll(c);
    } catch (e) {
      if (current === c) await leave();
      throw e;
    }
  }
  window.addEventListener("pagehide", () => leave());
  function incoming(friends) {
    const peer = friends.find((f) => f.incoming_call);
    const target = $("incoming");
    if (!peer || current) {
      target.replaceChildren();
      return;
    }
    const answer = peer.incoming_call;
    target.replaceChildren(
      el("strong", "stretch truncate", peer.name + " 来电"),
      btn("接听", "voice", () => join(peer, answer), "primary", "接听"),
      btn(
        "拒绝",
        "close",
        async () => {
          await api("web_decline", {
            user: peer.id,
            answer,
            session: crypto.randomUUID().replaceAll("-", ""),
          });
          target.replaceChildren();
          refresh();
        },
        "danger",
        "拒绝",
      ),
    );
  }
  function syncChannelName(channels) {
    if (!current?.target.channel) return;
    const channel = channels.find((c) => c.id === current.target.channel);
    if (channel && channel.name !== current.name) {
      current.name = channel.name;
      controls(current);
    }
  }
  return { join, leave, incoming, syncChannelName };
}
