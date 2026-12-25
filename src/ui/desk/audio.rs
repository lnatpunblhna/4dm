use super::*;
use fourdm_audio::NoiseMode;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};

pub(super) struct Panel {
    pub prefs: settings::Sound,
    pub sliders: [Entity<SliderState>; 4],
    pub studio: studio::Studio,
    pub voice: settings::Voice,
    devices: fourdm_audio::Devices,
    scanning: bool,
    scanned: Option<Instant>,
}
impl Panel {
    pub fn new(cx: &mut Context<Desk>) -> Self {
        let prefs = settings::Sound::load();
        let sliders = std::array::from_fn(|i| {
            let level = prefs.volumes.get(i).copied().unwrap_or(100);
            let state = cx.new(|_| {
                SliderState::new()
                    .min(0.)
                    .max(200.)
                    .step(1.)
                    .default_value(level as f32)
            });
            cx.subscribe(&state, move |s, _, event: &SliderEvent, cx| {
                let v = match event {
                    SliderEvent::Change(v) | SliderEvent::Release(v) => {
                        v.start().round().clamp(0., 200.) as u16
                    }
                };
                if i < 3 {
                    if s.audio.prefs.volumes[i] != v {
                        s.audio.prefs.volumes[i] = v;
                        s.apply_audio();
                    }
                    if matches!(event, SliderEvent::Release(_)) {
                        s.persist_audio();
                    }
                } else if let Some(Dialog::Volume(peer)) = s.modal {
                    if v == 100 {
                        s.audio.voice.peers.remove(&peer);
                    } else {
                        s.audio.voice.peers.insert(peer, v);
                    }
                    if matches!(event, SliderEvent::Release(_)) {
                        s.persist_voice();
                    }
                    s.command(Command::PeerVolume(peer, v));
                }
                cx.notify();
            })
            .detach();
            state
        });
        Self {
            studio: studio::Studio::new(&prefs, cx),
            prefs,
            sliders,
            devices: Default::default(),
            voice: Default::default(),
            scanning: false,
            scanned: None,
        }
    }
}
impl Desk {
    pub(super) fn refresh_audio_panel(&mut self, cx: &mut Context<Self>) {
        if matches!(self.modal, Some(Dialog::Sound | Dialog::Device(_)))
            && self
                .audio
                .scanned
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(1))
        {
            self.scan_audio(cx);
        }
    }
    pub(super) fn apply_audio(&self) {
        if let Some(call) = &self.call {
            call.send(Command::Configure(self.audio.prefs.clone()));
        }
    }
    pub(super) fn persist_voice(&mut self) {
        if self
            .audio
            .voice
            .save(&self.client.addr, id(&self.user))
            .is_err()
        {
            self.notify("无法保存通话设置，请检查配置目录的写入权限");
        }
    }
    pub(super) fn persist_audio(&mut self) {
        if self.audio.prefs.save().is_err() {
            self.notify("无法保存音频设置，本次修改仅在当前窗口生效");
        }
    }
    pub(super) fn scan_audio(&mut self, cx: &mut Context<Self>) {
        if self.audio.scanning {
            return;
        }
        let initial = self.audio.scanned.is_none();
        self.audio.scanning = true;
        let task = cx
            .background_executor()
            .spawn(async { fourdm_audio::devices() });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |s, cx| {
                s.audio.scanning = false;
                s.audio.scanned = Some(Instant::now());
                match result {
                    Ok(d) if d != s.audio.devices => s.audio.devices = d,
                    Err(e) if initial => s.notify(e),
                    _ if !initial => return,
                    _ => (),
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn slider(&self, i: usize, label: &'static str, cx: &App) -> Div {
        let slider = &self.audio.sliders[i];
        let value = slider.read(cx).value().start().round() as u16;
        let color = motion::LEVEL_COLORS.get(i).copied().unwrap_or(ACCENT);
        row()
            .gap(px(14.))
            .h(px(37.))
            .flex_shrink_0()
            .child(text(label, 14., LIGHT).w(px(100.)))
            .child(
                div().flex_1().min_w_0().child(
                    Slider::new(slider)
                        .bg(rgb(color))
                        .text_color(rgb(WHITE))
                        .accessibility_label(label),
                ),
            )
            .child(
                bold(
                    format!("{value}%"),
                    14.,
                    if value == 0 { RED } else { color },
                )
                .w(px(53.))
                .text_right(),
            )
    }
    pub(super) fn peer_options(&self, id: Id, cx: &mut Context<Self>) -> Div {
        let p = self.call.as_ref().and_then(|c| c.live.people.get(&id));
        col()
            .gap(px(14.))
            .child(
                row().gap(px(10.)).child(self.avatar(id, 38.)).child(
                    bold(p.map(|p| p.name.clone()).unwrap_or_default(), 16., WHITE).truncate(),
                ),
            )
            .child(self.slider(3, "接收音量", cx))
            .child(text(
                "只影响你听到的语音和共享声音。下次通话自动沿用。",
                13.,
                SOFT,
            ))
            .child(
                chip("peer-reset", "refresh-cw", "恢复 100%").on_click(cx.listener(
                    move |s, _, w, cx| {
                        s.audio.sliders[3].update(cx, |v, cx| v.set_value(100., w, cx));
                        s.audio.voice.peers.remove(&id);
                        s.persist_voice();
                        s.command(Command::PeerVolume(id, 100));
                        cx.notify();
                    },
                )),
            )
    }
    fn endpoints(&self, input: bool) -> (&Option<String>, &[String]) {
        if input {
            (&self.audio.prefs.input, &self.audio.devices.inputs)
        } else {
            (&self.audio.prefs.output, &self.audio.devices.outputs)
        }
    }
    pub(super) fn device_options(&self, input: bool, cx: &mut Context<Self>) -> Div {
        let (current, names) = self.endpoints(input);
        let mut list = col()
            .id("device-options")
            .max_h(px(350.))
            .gap(px(6.))
            .overflow_y_scroll();
        for (i, device) in std::iter::once(None)
            .chain(names.iter().cloned().map(Some))
            .enumerate()
        {
            let active = *current == device;
            let label = device
                .clone()
                .unwrap_or_else(|| self.default_device_label(input));
            list = list.child(
                button(("device", i))
                    .w_full()
                    .min_h(px(44.))
                    .px(px(14.))
                    .py(px(8.))
                    .bg(rgb(if active { 0x203832 } else { BUTTON }))
                    .child(
                        text(label, 14., if active { MINT } else { WHITE })
                            .flex_1()
                            .min_w_0(),
                    )
                    .when(active, |b| b.child(icon("check", 17., MINT)))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if input {
                            s.audio.prefs.input = device.clone()
                        } else {
                            s.audio.prefs.output = device.clone()
                        }
                        if active {
                            s.command(Command::ReopenDevice(input));
                        } else {
                            s.apply_audio();
                        }
                        s.persist_audio();
                        s.modal = Some(Dialog::Sound);
                        cx.notify();
                    })),
            );
        }
        col()
            .gap(px(15.))
            .child(list)
            .when(names.is_empty() && self.audio.scanned.is_some(), |r| {
                r.child(text("未检测到可用设备，请连接后刷新。", 13., SOFT))
            })
            .child(
                row()
                    .child(chip("back", "chevron-left", "返回").on_click(cx.listener(
                        |s, _, _, cx| {
                            s.modal = Some(Dialog::Sound);
                            cx.notify();
                        },
                    )))
                    .child(fill())
                    .child(
                        chip(
                            "rescan",
                            "refresh-cw",
                            if self.audio.scanning && self.audio.scanned.is_none() {
                                "正在扫描…"
                            } else {
                                "刷新设备"
                            },
                        )
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.scan_audio(cx);
                            cx.notify();
                        })),
                    ),
            )
    }
    fn default_device_label(&self, input: bool) -> String {
        let devices = &self.audio.devices;
        let name = if input {
            &devices.default_input
        } else {
            &devices.default_output
        };
        name.as_ref()
            .map_or_else(|| "跟随系统默认设备".into(), |n| format!("系统默认 · {n}"))
    }
    pub(super) fn audio_options(&self, compact: bool, cx: &mut Context<Self>) -> Div {
        let mut devices = row().gap(px(14.));
        for (input, label, glyph, color) in [
            (true, "输入设备", "mic", 0x8ac8ff),
            (false, "输出设备", "headphones", ACCENT),
        ] {
            let (selected, names) = self.endpoints(input);
            let lost = self.audio.scanned.is_some()
                && selected.as_ref().is_some_and(|s| !names.contains(s));
            let name = selected
                .clone()
                .unwrap_or_else(|| self.default_device_label(input));
            devices = devices.child(
                quiet_button(("picker", input as usize))
                    .flex_1()
                    .min_w_0()
                    .gap(px(14.))
                    .h(px(if compact { 69. } else { 88. }))
                    .px(px(17.))
                    .rounded(px(16.))
                    .bg(rgb(PANEL))
                    .child(
                        row()
                            .size(px(40.))
                            .rounded(px(13.))
                            .bg(rgb(color).opacity(0.14))
                            .justify_center()
                            .child(icon(glyph, 20., color)),
                    )
                    .child(
                        col()
                            .min_w_0()
                            .flex_1()
                            .gap(px(3.))
                            .child(text(label, 12., SOFT))
                            .child(bold(name, 14., WHITE).truncate()),
                    )
                    .when(lost, |r| r.child(text("离线", 12., RED)))
                    .child(icon("chevron-down", 16., SOFT))
                    .on_click(cx.listener(move |s, _, w, cx| s.open(Dialog::Device(input), w, cx))),
            );
        }
        let card = || {
            col()
                .bg(rgb(PANEL))
                .rounded(px(17.))
                .px(px(20.))
                .py(px(if compact { 10. } else { 17. }))
                .gap(px(if compact { 6. } else { 10. }))
        };
        let controls = col()
            .gap(px(if compact { 10. } else { 17. }))
            .child(devices)
            .child(
                card()
                    .child(
                        row()
                            .child(bold("音量调节", 16., WHITE))
                            .child(fill())
                            .child(text("共享声音仅影响远端系统音频", 12., SOFT)),
                    )
                    .child(
                        row()
                            .gap(px(27.))
                            .child(
                                col()
                                    .flex_1()
                                    .min_w_0()
                                    .child(self.slider(0, "麦克风增益", cx))
                                    .child(self.slider(1, "播放总音量", cx))
                                    .child(self.slider(2, "共享声音", cx)),
                            )
                            .child(
                                self.motion
                                    .mixer(self.audio.prefs.volumes)
                                    .bg(rgb(0x252844))
                                    .rounded(px(13.))
                                    .overflow_hidden(),
                            ),
                    ),
            );
        let mut switches = row().gap(px(9.));
        for (i, label) in ["背景降噪", "回声消除", "自动增益"].into_iter().enumerate() {
            let enabled = self.audio.prefs.effects[i];
            switches = switches.child(
                quiet_button(("effect", i))
                    .flex_1()
                    .justify_between()
                    .px(px(12.))
                    .h(px(40.))
                    .bg(rgb(BUTTON))
                    .child(bold(label, 13., if enabled { WHITE } else { LIGHT }))
                    .child(
                        row()
                            .w(px(34.))
                            .h(px(20.))
                            .px(px(3.))
                            .rounded_full()
                            .with_spring(
                                ("effect-spring", i),
                                SpringAnimation::new(SpringConfig::new(520., 40., 1.))
                                    .to(if enabled { 1.0f32 } else { 0. })
                                    .with_epsilon(0.002),
                                |track, t| {
                                    let t = t.clamp(0., 1.);
                                    track
                                        .bg(rgb(0x505673).blend(rgb(PRIMARY).opacity(t)))
                                        .child(
                                            div()
                                                .ml(px(14. * t))
                                                .size(px(14.))
                                                .rounded_full()
                                                .bg(rgb(WHITE)),
                                        )
                                },
                            ),
                    )
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.audio.prefs.effects[i] = !enabled;
                        s.apply_audio();
                        s.persist_audio();
                        cx.notify();
                    })),
            );
        }
        let enabled = self.audio.prefs.effects[0];
        let selected = self.audio.prefs.noise_mode;
        let mut modes = row().gap(px(4.)).rounded(px(10.)).p(px(3.)).bg(rgb(BUTTON));
        for (id, mode, name, hint) in [
            (
                "light",
                NoiseMode::Light,
                "轻量",
                "RNNoise · 低延迟，处理器占用较低",
            ),
            (
                "smart",
                NoiseMode::Smart,
                "智能",
                "DeepFilterNet3 · 平衡人声和背景降噪",
            ),
            (
                "strong",
                NoiseMode::Strong,
                "强力",
                "DeepFilterNet3 + 噪声门 · 压低说话间隙的噪声",
            ),
        ] {
            let active = mode == selected;
            modes = modes.child(
                button(id)
                    .h(px(28.))
                    .px(px(12.))
                    .rounded(px(7.))
                    .when(active, |b| {
                        b.bg(rgb(if enabled { PRIMARY } else { SELECTED }))
                    })
                    .child(bold(name, 13., if active { WHITE } else { LIGHT }))
                    .tooltip(move |w, c| component::tooltip::Tooltip::new(hint).build(w, c))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.audio.prefs.noise_mode = mode;
                        s.apply_audio();
                        s.persist_audio();
                        cx.notify();
                    })),
            );
        }
        let status = match (enabled, selected) {
            (false, _) => "背景降噪已关闭",
            (_, NoiseMode::Light) => "RNNoise",
            (_, NoiseMode::Smart) => "DeepFilterNet3",
            (_, NoiseMode::Strong) => "DeepFilterNet3 + 噪声门",
        };
        controls
            .child(
                card()
                    .child(
                        row()
                            .child(bold("麦克风处理", 16., WHITE))
                            .child(fill())
                            .child(text(status, 12., if enabled { MINT } else { SOFT }).truncate())
                            .child(modes.ml(px(10.))),
                    )
                    .child(switches),
            )
            .child(
                row()
                    .gap(px(10.))
                    .when(self.call.is_none(), |r| {
                        let mic = self.audio.voice.mic;
                        r.child(
                            chip(
                                "join-mic",
                                if mic { "mic" } else { "mic-off" },
                                if mic {
                                    "下次加入 · 开麦"
                                } else {
                                    "下次加入 · 关麦"
                                },
                            )
                            .when(mic, |b| b.bg(rgb(0x204236)))
                            .on_click(cx.listener(|s, _, _, cx| {
                                if s.call.is_none() {
                                    s.audio.voice.mic ^= true;
                                    s.persist_voice();
                                    cx.notify();
                                }
                            })),
                        )
                    })
                    .child(
                        chip("audio-hotkeys", "keyboard", "通话快捷键").on_click(
                            cx.listener(|s, _, w, cx| s.preferences(Section::Keys, w, cx)),
                        ),
                    )
                    .when(!compact, |r| {
                        r.child(text("自动保存  ·  Opus 48 kHz", 12., SOFT))
                    })
                    .child(fill())
                    .child(
                        chip("default-audio", "refresh-cw", "恢复默认").on_click(cx.listener(
                            |s, _, w, cx| {
                                let quality = s.audio.prefs.quality;
                                let old = &s.audio.prefs;
                                s.audio.prefs = settings::Sound {
                                    quality,
                                    bitrate: old.bitrate,
                                    preset: old.preset,
                                    bypass: old.bypass,
                                    pitch: old.pitch,
                                    mix: old.mix,
                                    ..Default::default()
                                };
                                for slider in &s.audio.sliders[..3] {
                                    slider.update(cx, |v, cx| v.set_value(100., w, cx));
                                }
                                if s.call.is_none() {
                                    s.audio.voice.mic = false;
                                    s.audio.voice.deaf = false;
                                    s.persist_voice();
                                }
                                s.apply_audio();
                                s.persist_audio();
                                cx.notify();
                            },
                        )),
                    ),
            )
    }
}
