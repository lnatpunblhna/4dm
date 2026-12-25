use super::*;
use crate::keys::{self, ACTIONS, Action};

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
        for (action, down) in self.keys.global_events() {
            self.call_key(action, down);
            cx.notify();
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

    fn save_keys(&mut self) {
        self.reset_keys();
        self.error.clear();
        if settings::save_keys(&self.keys.bindings).is_err() {
            self.error = "无法保存快捷键，本次修改仅在当前窗口生效。".into();
        }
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
                        self.error = "请选择字母、数字、空格或 F1 至 F19。".into();
                        return true;
                    };
                    Some(key)
                }
            };
            match self.keys.bindings.bind(action, key) {
                Ok(()) => self.save_keys(),
                Err(e) => self.error = e,
            }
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
                            "keyboard",
                            if editing { "请按键…" } else { &label },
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
        let reset =
            chip("default-keys", "refresh-cw", "恢复默认").on_click(cx.listener(|s, _, _, cx| {
                s.keys.bindings = Default::default();
                s.save_keys();
                cx.notify();
            }));
        col()
            .gap(px(14.))
            .when(!self.error.is_empty(), |c| c.child(text(self.error.clone(), 14., RED)))
            .child(rows)
            .child(text(
                "松开按键会恢复之前的麦克风状态。手动开关麦和接收声音的选择会保留到下次通话。",
                13., LIGHT,
            ))
            .child(text(
                "后台支持功能键和带 Ctrl、Alt 或 Command 的组合键。单独的字母、数字和空格仅在前台且输入框未聚焦时生效。",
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
