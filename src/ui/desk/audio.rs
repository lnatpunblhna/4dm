use super::*;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use std::collections::BTreeMap;

pub(super) struct Panel {
    pub prefs: settings::Sound,
    pub sliders: [Entity<SliderState>; 4],
    pub peers: BTreeMap<Id, u16>,
    devices: fourdm_audio::Devices,
    scanning: bool,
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
                    s.audio.peers.insert(peer, v);
                    s.command(Command::PeerVolume(peer, v));
                }
                cx.notify();
            })
            .detach();
            state
        });
        Self {
            prefs,
            sliders,
            devices: Default::default(),
            peers: Default::default(),
            scanning: false,
        }
    }
}
impl Desk {
    fn apply_audio(&self) {
        if let Some(call) = &self.call {
            call.send(Command::Configure(self.audio.prefs.clone()));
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
        self.audio.scanning = true;
        let task = cx
            .background_executor()
            .spawn(async { fourdm_audio::devices() });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |s, cx| {
                s.audio.scanning = false;
                match result {
                    Ok(d) => s.audio.devices = d,
                    Err(e) => s.notify(e),
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn slider(&self, i: usize, label: &'static str, cx: &App) -> Div {
        let slider = &self.audio.sliders[i];
        let value = slider.read(cx).value().start().round() as u16;
        row()
            .gap(px(14.))
            .h(px(37.))
            .flex_shrink_0()
            .child(text(label, 14., LIGHT).w(px(100.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Slider::new(slider).accessibility_label(label)),
            )
            .child(
                bold(
                    format!("{value}%"),
                    14.,
                    if value == 0 { RED } else { MINT },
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
                "只调整本次通话中你听到的该成员语音和共享声音。",
                13.,
                SOFT,
            ))
            .child(
                chip("peer-reset", "refresh-cw", "恢复 100%").on_click(cx.listener(
                    move |s, _, w, cx| {
                        s.audio.sliders[3].update(cx, |v, cx| v.set_value(100., w, cx));
                        s.audio.peers.remove(&id);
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
            let label = device.clone().unwrap_or_else(|| "跟随系统默认设备".into());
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
                        s.apply_audio();
                        s.persist_audio();
                        s.modal = Some(Dialog::Sound);
                        cx.notify();
                    })),
            );
        }
        col()
            .gap(px(15.))
            .child(list)
            .when(names.is_empty() && !self.audio.scanning, |r| {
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
                            if self.audio.scanning {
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
    pub(super) fn audio_options(&self, cx: &mut Context<Self>) -> Div {
        let mut controls = col().gap(px(10.));
        for (input, label, glyph) in [(true, "输入设备", "mic"), (false, "输出设备", "headphones")]
        {
            let (selected, names) = self.endpoints(input);
            let lost =
                !self.audio.scanning && selected.as_ref().is_some_and(|s| !names.contains(s));
            let name = selected
                .clone()
                .unwrap_or_else(|| "跟随系统默认设备".into());
            controls = controls.child(
                button(("picker", input as usize))
                    .h(px(49.))
                    .px(px(13.))
                    .bg(rgb(BUTTON))
                    .gap(px(10.))
                    .child(icon(glyph, 18., MINT))
                    .child(text(label, 13., LIGHT))
                    .child(bold(name, 14., WHITE).truncate().flex_1().text_right())
                    .when(lost, |r| r.child(text("离线", 12., RED)))
                    .child(icon("chevron-right", 16., SOFT))
                    .on_click(cx.listener(move |s, _, w, cx| s.open(Dialog::Device(input), w, cx))),
            );
        }
        controls = controls
            .child(
                col()
                    .py(px(5.))
                    .child(self.slider(0, "麦克风增益", cx))
                    .child(self.slider(1, "播放总音量", cx))
                    .child(self.slider(2, "共享声音", cx)),
            )
            .child(text("共享声音仅调节你听到的远端系统声音。", 12., SOFT))
            .child(bold("麦克风处理", 14., WHITE).mt(px(6.)));
        let mut switches = row().gap(px(9.));
        for (i, label) in ["背景降噪", "回声消除", "自动增益"].into_iter().enumerate() {
            let enabled = self.audio.prefs.effects[i];
            switches = switches.child(
                button(("effect", i))
                    .flex_1()
                    .h(px(41.))
                    .bg(rgb(if enabled { 0x203832 } else { BUTTON }))
                    .child(icon(
                        if enabled { "check" } else { "minus" },
                        15.,
                        if enabled { MINT } else { SOFT },
                    ))
                    .child(bold(label, 14., if enabled { MINT } else { LIGHT }))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.audio.prefs.effects[i] = !enabled;
                        s.apply_audio();
                        s.persist_audio();
                        cx.notify();
                    })),
            );
        }
        let ai = self.audio.prefs.ai;
        controls
            .child(switches)
            .child(
                button("denoiser")
                    .h(px(34.))
                    .bg(rgb(BUTTON))
                    .child(text(
                        if ai {
                            "降噪模式   ·   本地 AI  /  RNNoise"
                        } else {
                            "降噪模式   ·   标准  /  低占用"
                        },
                        13.,
                        if self.audio.prefs.effects[0] {
                            MINT
                        } else {
                            SOFT
                        },
                    ))
                    .child(icon("refresh-cw", 14., LIGHT))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.audio.prefs.ai = !ai;
                        s.apply_audio();
                        s.persist_audio();
                        cx.notify();
                    })),
            )
            .child(
                row()
                    .mt(px(10.))
                    .border_t_1()
                    .border_color(rgb(EDGE))
                    .pt(px(15.))
                    .child(text("设置自动保存  ·  Opus 48 kHz", 13., SOFT))
                    .child(fill())
                    .child(
                        chip("default-audio", "refresh-cw", "恢复默认").on_click(cx.listener(
                            |s, _, w, cx| {
                                let quality = s.audio.prefs.quality;
                                s.audio.prefs = settings::Sound {
                                    quality,
                                    bitrate: s.audio.prefs.bitrate,
                                    ..Default::default()
                                };
                                for slider in &s.audio.sliders[..3] {
                                    slider.update(cx, |v, cx| v.set_value(100., w, cx));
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
