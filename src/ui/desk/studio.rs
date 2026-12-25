use super::*;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use std::sync::atomic::AtomicU8;

const PRESETS: [(&str, &str, u32, i8, &str); 6] = [
    ("原声", "mic", 0xb7a3ff, 0, "保留自然音色"),
    ("深海", "mountain", 0x79bcff, -5, "低沉浑厚的暖声"),
    ("晴空", "sun", 0xffc278, 5, "明亮轻快的高音"),
    ("机甲", "bot", 0x70e2d5, -2, "金属质感的环形调制"),
    ("电台", "radio", 0xff96ae, 0, "复古窄频广播声"),
    ("星云", "sparkles", 0xe09dff, 3, "轻盈的高音与回响"),
];

pub(super) struct Studio {
    sliders: [Entity<SliderState>; 2],
    pub(super) preview: Option<Arc<AtomicU8>>,
}
impl Drop for Studio {
    fn drop(&mut self) {
        self.stop();
    }
}
impl Studio {
    pub fn stop(&mut self) {
        if let Some(p) = self.preview.take() {
            p.store(0, Ordering::Release);
        }
    }
    pub fn new(prefs: &settings::Sound, cx: &mut Context<Desk>) -> Self {
        let sliders = std::array::from_fn(|i| {
            let (min, max, value) = if i == 0 {
                (-12., 12., prefs.pitch as f32)
            } else {
                (0., 100., prefs.mix as f32)
            };
            let state = cx.new(|_| {
                SliderState::new()
                    .min(min)
                    .max(max)
                    .step(1.)
                    .default_value(value)
            });
            cx.subscribe(&state, move |s, _, event: &SliderEvent, cx| {
                let (SliderEvent::Change(v) | SliderEvent::Release(v)) = event;
                let val = v.start().round();
                s.audio.studio.stop();
                if i == 0 {
                    s.audio.prefs.pitch = val.clamp(-12., 12.) as i8;
                } else {
                    s.audio.prefs.mix = val.clamp(0., 100.) as u8;
                }
                s.apply_audio();
                if matches!(event, SliderEvent::Release(_)) {
                    s.persist_audio();
                }
                cx.notify();
            })
            .detach();
            state
        });
        Self {
            sliders,
            preview: None,
        }
    }
}

// An illustration of the selected parameters. No audio input or meter is
// polled to draw it. The motion preference is handled by GPUI.
fn ribbon(color: u32, pitch: i8, mix: u8, t: f32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, w, _| {
            let phase = t * std::f32::consts::TAU;
            let width = f32::from(bounds.size.width);
            let height = f32::from(bounds.size.height);
            for j in 0..24 {
                let v = j as f32 / 23.;
                let mut path = PathBuilder::stroke(px(if j % 8 == 0 { 1.5 } else { 0.8 }));
                for k in 0..=112 {
                    let u = k as f32 / 112.;
                    let envelope = (u * std::f32::consts::PI).sin().max(0.).powf(0.83);
                    let y = (u * (10. + pitch as f32 * 0.25) + v * 3.4 + phase).sin() * 0.68
                        + (u * 17. - v * 3. + phase).cos() * 0.25
                        + (v - 0.5) * 0.45;
                    let p = bounds.origin
                        + point(
                            px(u * width),
                            px(height * (0.5 + envelope * y * (0.18 + mix as f32 * 0.002))),
                        );
                    if k == 0 {
                        path.move_to(p)
                    } else {
                        path.line_to(p)
                    }
                }
                if let Ok(p) = path.build() {
                    w.paint_path(
                        p,
                        rgb(color)
                            .blend(rgb(0x97edff).opacity(v * 0.78))
                            .opacity(if j % 8 == 0 { 0.92 } else { 0.42 }),
                    );
                }
            }
        },
    )
    .size_full()
}

impl Desk {
    fn select_preset(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) {
        self.audio.studio.stop();
        self.audio.prefs.preset = index as u8;
        self.audio.prefs.bypass = false;
        self.audio.prefs.pitch = PRESETS[index].3;
        self.audio.prefs.mix = 100;
        for (i, val) in [self.audio.prefs.pitch as f32, 100.]
            .into_iter()
            .enumerate()
        {
            self.audio.studio.sliders[i].update(cx, |v, cx| v.set_value(val, w, cx));
        }
        self.apply_audio();
        self.persist_audio();
        cx.notify();
    }
    fn listen(&mut self, cx: &mut Context<Self>) {
        if self.call.is_some() {
            return;
        }
        if self.audio.studio.preview.is_some() {
            self.audio.studio.stop();
            cx.notify();
            return;
        }
        let phase = Arc::new(AtomicU8::new(1));
        self.audio.studio.preview = Some(phase.clone());
        let sound = self.audio.prefs.clone();
        let worker = phase.clone();
        let task = cx
            .background_executor()
            .spawn(async move { crate::call::preview(sound, worker) });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |s, cx| {
                if s.audio
                    .studio
                    .preview
                    .as_ref()
                    .is_some_and(|p| Arc::ptr_eq(p, &phase))
                {
                    s.audio.studio.stop();
                    if let Err(e) = result {
                        s.notify(e);
                    }
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn studio_allowed(&self) -> bool {
        self.call
            .as_ref()
            .is_none_or(|c| c.live.allows(voice_rules::EFFECTS))
    }

    pub(super) fn studio_button(&self, tag: &'static str, cx: &mut Context<Self>) -> Stateful<Div> {
        if !self.studio_allowed() {
            return tool(tag, "wand-sparkles", "此频道已禁用变音，当前使用原声")
                .size(px(45.))
                .rounded(px(14.))
                .bg(rgb(BUTTON))
                .cursor_default()
                .opacity(0.6);
        }
        let active = self.audio.prefs.effect().active();
        button(tag)
            .size(px(45.))
            .rounded(px(14.))
            .bg(rgb(if active { PRIMARY } else { BUTTON }))
            .child(icon(
                "wand-sparkles",
                21.,
                if active { WHITE } else { ACCENT },
            ))
            .when(self.modal.is_none(), |b| {
                b.tooltip(move |w, c| {
                    component::tooltip::Tooltip::new(if active {
                        "变音已开启 · 打开变音工坊"
                    } else {
                        "变音工坊"
                    })
                    .build(w, c)
                })
            })
            .on_click(cx.listener(|s, _, w, cx| s.preferences(Section::Studio, w, cx)))
    }
    pub(super) fn studio_page(&self, small: bool, cx: &mut Context<Self>) -> Div {
        if !self.studio_allowed() {
            return col()
                .gap(px(10.))
                .p(px(24.))
                .bg(rgb(PANEL))
                .rounded(px(16.))
                .child(icon("shield", 24., ACCENT))
                .child(bold("当前语音频道已禁用变音", 17., WHITE))
                .child(text(
                    "通话中使用原声。你的音色、音高和混合比例已保留，离开该频道后即可继续使用。",
                    14.,
                    LIGHT,
                ));
        }
        let prefs = &self.audio.prefs;
        let selected = prefs.preset as usize;
        let (name, _, color, base, desc) = PRESETS[selected];
        let active = prefs.effect().active();
        let label = if !active {
            "原声"
        } else if selected == 0 {
            "自定义"
        } else {
            name
        };
        let phase = self
            .audio
            .studio
            .preview
            .as_ref()
            .map_or(0, |v| v.load(Ordering::Acquire));
        let (pitch, mix) = (prefs.pitch, prefs.mix);
        let hero = row()
            .relative()
            .rounded(px(20.))
            .overflow_hidden()
            .h(px(if small { 122. } else { 170. }))
            .flex_shrink_0()
            .bg(linear_gradient(
                115.,
                linear_color_stop(rgb(0x28244a), 0.),
                linear_color_stop(rgb(0x14152b).blend(rgb(color).opacity(0.23)), 1.),
            ))
            .child(
                col()
                    .pl(px(28.))
                    .gap(px(5.))
                    .w(px(235.))
                    .flex_shrink_0()
                    .child(
                        row()
                            .gap(px(8.))
                            .child(icon("audio-lines", 15., color))
                            .child(bold(
                                if active {
                                    "变音已开启"
                                } else {
                                    "变音已关闭"
                                },
                                13.,
                                color,
                            )),
                    )
                    .child(bold(label, 32., WHITE))
                    .child(text(
                        if prefs.bypass {
                            "已保留调音参数"
                        } else if !active {
                            "麦克风保持原声"
                        } else if prefs.pitch != base {
                            "自定义音高"
                        } else {
                            desc
                        },
                        13.,
                        LIGHT,
                    )),
            )
            .child(
                div().flex_1().h_full().with_animation(
                    "sound-ribbon",
                    Animation::new(Duration::from_secs(9))
                        .repeat()
                        .with_max_fps(24.),
                    move |d, t| d.child(ribbon(color, pitch, mix, t)),
                ),
            );
        let mut choices = row().gap(px(10.));
        for (i, (title, glyph, tint, _, _)) in PRESETS.into_iter().enumerate() {
            let on = i == selected;
            choices = choices.child(
                quiet_button(("preset", i))
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .flex_col()
                    .h(px(if small { 82. } else { 105. }))
                    .gap(px(8.))
                    .rounded(px(15.))
                    .bg(rgb(PANEL).blend(rgb(tint).opacity(if on { 0.16 } else { 0.035 })))
                    .child(
                        row()
                            .size(px(if small { 34. } else { 43. }))
                            .justify_center()
                            .rounded_full()
                            .bg(rgb(tint).opacity(0.12))
                            .child(icon(glyph, 21., tint)),
                    )
                    .child(bold(
                        if i == 0 && on && prefs.pitch != 0 {
                            "自定义"
                        } else {
                            title
                        },
                        14.,
                        if on { WHITE } else { LIGHT },
                    ))
                    .when(on, |b| {
                        b.child(div().absolute().top(px(8.)).right(px(8.)).child(icon(
                            "circle-check",
                            14.,
                            tint,
                        )))
                    })
                    .on_click(cx.listener(move |s, _, w, cx| s.select_preset(i, w, cx))),
            );
        }
        let mut knobs = col()
            .gap(px(7.))
            .px(px(21.))
            .py(px(if small { 10. } else { 16. }))
            .bg(rgb(PANEL))
            .rounded(px(16.));
        for (i, (title, v)) in [
            (
                "音高",
                if prefs.pitch == 0 {
                    "0 半音".to_owned()
                } else {
                    format!("{:+} 半音", prefs.pitch)
                },
            ),
            ("效果混合", format!("{}%", prefs.mix)),
        ]
        .into_iter()
        .enumerate()
        {
            knobs = knobs.child(
                row()
                    .h(px(35.))
                    .gap(px(14.))
                    .child(text(title, 14., LIGHT).w(px(75.)))
                    .child(
                        fill().child(
                            Slider::new(&self.audio.studio.sliders[i])
                                .bg(rgb(color))
                                .text_color(rgb(WHITE))
                                .accessibility_label(title),
                        ),
                    )
                    .child(bold(v, 14., color).w(px(76.)).text_right()),
            );
        }
        let listen = match phase {
            1 => "启动中 · 停止",
            2 => "录音中 · 停止",
            3 => "回放中 · 停止",
            _ => "录音试听",
        };
        col()
            .gap(px(if small { 12. } else { 19. }))
            .child(hero)
            .child(
                row()
                    .child(bold("声音预设", 16., WHITE))
                    .child(fill())
                    .when((selected != 0 || pitch != 0) && mix > 0, |r| {
                        r.child(
                            quiet_button("bypass-effect")
                                .h(px(30.))
                                .px(px(10.))
                                .mr(px(6.))
                                .bg(rgb(BUTTON))
                                .child(icon("audio-lines", 15., if active { MINT } else { ACCENT }))
                                .child(text(
                                    if active {
                                        "暂用原声"
                                    } else {
                                        "启用变音"
                                    },
                                    13.,
                                    LIGHT,
                                ))
                                .on_click(cx.listener(|s, _, _, cx| {
                                    s.audio.studio.stop();
                                    s.audio.prefs.bypass = !s.audio.prefs.bypass;
                                    s.apply_audio();
                                    s.persist_audio();
                                    cx.notify();
                                })),
                        )
                    })
                    .child(
                        quiet_button("reset-effect")
                            .h(px(30.))
                            .px(px(9.))
                            .child(icon("rotate-ccw", 14., ACCENT))
                            .child(text("恢复原声", 13., ACCENT))
                            .on_click(cx.listener(|s, _, w, cx| s.select_preset(0, w, cx))),
                    ),
            )
            .child(choices)
            .child(knobs)
            .child(
                row()
                    .gap(px(14.))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(4.))
                            .child(bold(
                                if self.call.is_some() {
                                    "通话中 · 调整立即生效"
                                } else {
                                    "本地试听"
                                },
                                15.,
                                WHITE,
                            ))
                            .child(text(
                                if self.call.is_some() {
                                    "结束通话后可录音试听。"
                                } else {
                                    "录制 3 秒后自动回放，声音仅保留在内存中。"
                                },
                                13.,
                                SOFT,
                            )),
                    )
                    .when(self.call.is_none(), |r| {
                        r.child(
                            solid("listen", listen, if phase == 0 { "mic" } else { "square" })
                                .when(phase != 0, |b| b.bg(rgb(0x9c3754)))
                                .on_click(cx.listener(|s, _, _, cx| s.listen(cx))),
                        )
                    }),
            )
    }
}
