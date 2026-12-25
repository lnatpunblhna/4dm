use super::*;
use crate::keys::{self, ACTIONS, Action, Binding, MAX_DELAY_MS};
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};

pub(super) fn delay_sliders(
    bindings: &keys::Bindings,
    cx: &mut Context<Desk>,
) -> [Entity<SliderState>; 2] {
    let values = [bindings.talk_press_ms, bindings.talk_release_ms];
    std::array::from_fn(|i| {
        let state = cx.new(|_| {
            SliderState::new()
                .min(0.)
                .max(f32::from(MAX_DELAY_MS))
                .step(20.)
                .default_value(f32::from(values[i]))
        });
        cx.subscribe(&state, move |s, _, event: &SliderEvent, cx| {
            if let SliderEvent::Release(value) = event {
                let ms = (value.start().round() as u16).min(MAX_DELAY_MS);
                if i == 0 {
                    s.keys.bindings.talk_press_ms = ms;
                } else {
                    s.keys.bindings.talk_release_ms = ms;
                }
                s.persist_keys();
            }
            cx.notify();
        })
        .detach();
        state
    })
}

// Capture at the window level so settings and other occluding panels don't
// hide the button used to record a shortcut or the release of a held button.
pub(super) fn mouse_listener(cx: &Context<Desk>) -> impl IntoElement + use<> {
    let down = cx.listener(|s, e: &MouseDownEvent, w, cx| s.mouse_shortcut(e.button, true, w, cx));
    let up = cx.listener(|s, e: &MouseUpEvent, w, cx| s.mouse_shortcut(e.button, false, w, cx));
    canvas(
        |_, _, _| {},
        move |_, _, window, _| {
            window.on_mouse_event(move |e: &MouseDownEvent, phase, w, cx| {
                if phase == DispatchPhase::Capture && matches!(e.button, MouseButton::Navigate(_)) {
                    down(e, w, cx);
                }
            });
            window.on_mouse_event(move |e: &MouseUpEvent, phase, w, cx| {
                if phase == DispatchPhase::Capture && matches!(e.button, MouseButton::Navigate(_)) {
                    up(e, w, cx);
                }
            });
        },
    )
    .absolute()
    .size_full()
}

impl Desk {
    pub(super) fn ready(&self) -> bool {
        self.call.as_ref().is_some_and(|c| c.live.ready)
    }

    pub(super) fn apply_mic(&self) {
        self.command(Command::Mic(self.keys.mic(self.audio.voice.mic)));
    }

    pub(super) fn set_mic(&mut self, on: bool) {
        if !self.ready() {
            return;
        }
        self.keys.clear_talk();
        self.audio.voice.mic = on;
        self.apply_mic();
        self.persist_voice();
    }

    pub(super) fn call_key(&mut self, action: Action, down: bool) {
        if !self.ready() {
            return;
        }
        match action {
            Action::Talk | Action::Mute => {
                let old = self.keys.mic(self.audio.voice.mic);
                self.keys.hold(action, down);
                if old != self.keys.mic(self.audio.voice.mic) {
                    self.apply_mic();
                }
            }
            _ if !down => (),
            Action::Mic => self.set_mic(!self.audio.voice.mic && !self.keys.mic(false)),
            Action::Deaf => {
                self.audio.voice.deaf = !self.audio.voice.deaf;
                self.command(Command::Deaf(self.audio.voice.deaf));
                self.persist_voice();
            }
            Action::Noise => {
                self.audio.prefs.effects[0] ^= true;
                self.apply_audio();
                self.notify(if self.audio.prefs.effects[0] {
                    "背景降噪已开启"
                } else {
                    "背景降噪已关闭"
                });
                self.persist_audio();
            }
            Action::Stop => self.command(Command::Stop),
        }
    }

    pub(super) fn release_key(&mut self, key: Option<&Keystroke>) {
        if self.keys.release_local(key) && self.ready() {
            self.apply_mic();
        }
    }

    pub(super) fn poll_keys(&mut self, cx: &mut Context<Self>) {
        if self.keys.listen(self.ready()) {
            self.notify("部分后台快捷键被占用，详情见「设置 → 快捷键」");
            cx.notify();
        }
        if !self.ready() {
            return;
        }
        for (action, down) in self.keys.poll_events() {
            self.call_key(action, down);
            cx.notify();
        }
        if self.keys.advance_talk(Instant::now()) && !self.audio.voice.mic {
            self.apply_mic();
        }
    }

    fn reset_keys(&mut self) {
        let mic = self.audio.voice.mic;
        let changed = self.keys.mic(mic) != mic;
        self.keys.reset();
        if changed {
            self.apply_mic();
        }
    }

    fn persist_keys(&mut self) {
        self.error.clear();
        if settings::save_keys(&self.keys.bindings).is_err() {
            self.error = "无法保存快捷键，本次修改仅在当前窗口生效。".into();
        }
    }

    fn save_keys(&mut self) {
        self.reset_keys();
        self.persist_keys();
    }

    fn bind_key(&mut self, action: Action, key: Option<Binding>) {
        match self.keys.bindings.bind(action, key) {
            Ok(()) => self.save_keys(),
            Err(e) => self.error = e,
        }
    }

    fn mouse_shortcut(
        &mut self,
        button: MouseButton,
        down: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let MouseButton::Navigate(direction) = button else {
            return;
        };
        let side = direction.into();
        if let Some(action) = self.keys.recording {
            if down {
                self.bind_key(action, Some(Binding::Mouse(side)));
            }
        } else if self.ready()
            && (self.keys.bindings.global || w.is_window_active())
            && let Some(action) = self.keys.mouse_event(side, down)
        {
            self.call_key(action, down);
        } else {
            return;
        }
        w.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn call_shortcut(&mut self, event: &KeyDownEvent, typing: bool) -> bool {
        let stroke = &event.keystroke;
        if let Some(action) = self.keys.recording {
            if event.is_held {
                return true;
            }
            if stroke.key == "escape" {
                self.keys.recording = None;
                self.error.clear();
                return true;
            }
            let key = match stroke.key.as_str() {
                "backspace" | "delete" => None,
                _ => {
                    let Some(key) = keys::hotkey(stroke) else {
                        self.error = keys::KEY_HINT.into();
                        return true;
                    };
                    Some(Binding::Keyboard(key))
                }
            };
            self.bind_key(action, key);
            return true;
        }
        if !self.ready() || event.prefer_character_input {
            return false;
        }
        let Some(action) = self.keys.local(stroke, typing) else {
            return false;
        };
        if !event.is_held {
            self.call_key(action, true);
        }
        true
    }

    pub(super) fn shortcut_page(&self, cx: &mut Context<Self>) -> Div {
        let global = self.keys.bindings.global;
        let mut rows = col()
            .rounded(px(16.))
            .bg(rgb(PANEL))
            .p(px(16.))
            .gap(px(8.))
            .child(
                row()
                    .child(bold("通话快捷键", 16., WHITE))
                    .child(fill())
                    .child(
                        chip(
                            "global-keys",
                            if global { "check" } else { "minus" },
                            if global {
                                "后台生效 · 开"
                            } else {
                                "后台生效 · 关"
                            },
                        )
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.keys.bindings.global = !global;
                            s.save_keys();
                            cx.notify();
                        })),
                    ),
            );
        for action in ACTIONS {
            let editing = self.keys.recording == Some(action);
            let label = self.keys.bindings.label(action);
            rows = rows.child(
                row()
                    .h(px(38.))
                    .gap(px(10.))
                    .child(text(action.label(), 14., LIGHT))
                    .child(fill())
                    .when(self.keys.unavailable.contains(&action), |r| {
                        r.child(text("后台不可用", 12., RED))
                    })
                    .child(
                        chip(
                            ("bind", action as usize),
                            if matches!(self.keys.bindings.get(action), Some(Binding::Mouse(_))) {
                                "mouse"
                            } else {
                                "keyboard"
                            },
                            if editing {
                                "请按键盘或侧键…"
                            } else {
                                &label
                            },
                        )
                        .w(px(218.))
                        .justify_center()
                        .when(editing, |b| b.bg(rgb(PRIMARY)))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.reset_keys();
                            s.error.clear();
                            if !editing {
                                s.keys.recording = Some(action);
                            }
                            s.shortcuts.focus(w, cx);
                            cx.notify();
                        })),
                    ),
            );
        }
        let mut delays = col()
            .rounded(px(16.))
            .bg(rgb(PANEL))
            .p(px(16.))
            .gap(px(8.))
            .child(bold("按住说话延迟", 16., WHITE));
        for (slider, label) in self.talk_delays.iter().zip(["按下后开麦", "松开后关麦"]) {
            let ms = slider.read(cx).value().start().round() as u16;
            delays = delays.child(
                row()
                    .gap(px(14.))
                    .h(px(32.))
                    .child(text(label, 14., LIGHT).w(px(94.)))
                    .child(
                        fill().child(
                            Slider::new(slider)
                                .bg(rgb(ACCENT))
                                .text_color(rgb(WHITE))
                                .accessibility_label(label),
                        ),
                    )
                    .child(
                        bold(format!("{ms} 毫秒"), 14., ACCENT)
                            .w(px(82.))
                            .text_right(),
                    ),
            );
        }
        let reset =
            chip("default-keys", "refresh-cw", "恢复默认").on_click(cx.listener(|s, _, w, cx| {
                s.keys.bindings = Default::default();
                for slider in &s.talk_delays {
                    slider.update(cx, |v, cx| v.set_value(0., w, cx));
                }
                s.save_keys();
                cx.notify();
            }));
        col()
            .gap(px(11.))
            .when(!self.error.is_empty(), |c| c.child(text(self.error.clone(), 14., RED)))
            .child(rows)
            .child(delays)
            .child(text(
                "0 毫秒表示无延迟。松开后恢复原来的麦克风状态，按住静音始终立即生效。",
                13., LIGHT,
            ))
            .child(text(
                "后台支持鼠标侧键、功能键和带 Ctrl、Alt 或 Command 的组合键。单独的字母、数字和空格仅在前台且输入框未聚焦时生效。",
                13., SOFT,
            ))
            .child(
                row()
                    .child(text("搜索 Ctrl+K　未读 Ctrl+I　对话搜索 Ctrl+F　切换分区 Ctrl+↑ / ↓", 12., SOFT))
                    .child(fill())
                    .child(reset)
            )
    }
}
