use super::*;
use crate::keys::Action;
use gpui_kit::component::slider::Slider;

const PRESETS: [(&str, u32, u32); 5] = [
    ("720p · 30", 720, 30),
    ("1080p · 60", 1080, 60),
    ("4K · 30", 2160, 30),
    ("1080p · 30", 1080, 30),
    ("720p · 60", 720, 60),
];

impl Desk {
    pub(super) fn voice_rules_editor(&self, disabled: i64, cx: &mut Context<Self>) -> Div {
        let mut editor = col()
            .gap(px(7.))
            .child(
                row()
                    .gap(px(7.))
                    .child(icon("shield", 16., ACCENT))
                    .child(bold("通话权限", 15., WHITE)),
            )
            .child(text(
                "设置本频道所有人可用的功能。保存后对当前通话生效。",
                13.,
                SOFT,
            ));
        for (bit, label, glyph) in [
            (voice_rules::EFFECTS, "变音工坊", "wand-sparkles"),
            (voice_rules::SCREEN, "屏幕共享", "screen-share"),
            (voice_rules::SYSTEM, "共享系统声音", "volume-2"),
        ] {
            let dependent = bit == voice_rules::SYSTEM && disabled & voice_rules::SCREEN != 0;
            let allowed = !dependent && disabled & bit == 0;
            let color = if allowed { MINT } else { SOFT };
            editor = editor.child(
                button(("voice-permission", bit as usize))
                    .h(px(40.))
                    .px(px(13.))
                    .bg(rgb(if allowed { 0x203832 } else { BUTTON }))
                    .child(icon(glyph, 16., color))
                    .child(text(label, 14., LIGHT))
                    .child(fill())
                    .child(text(
                        if dependent {
                            "需先允许屏幕共享"
                        } else if allowed {
                            "允许"
                        } else {
                            "禁用"
                        },
                        13.,
                        color,
                    ))
                    .child(icon(if allowed { "check" } else { "minus" }, 15., color))
                    .when(dependent, |r| r.cursor_default().opacity(0.65))
                    .when(!dependent && !self.busy, |r| {
                        r.on_click(cx.listener(move |s, _, _, cx| {
                            s.voice_rules_draft = Some(disabled ^ bit);
                            cx.notify();
                        }))
                    }),
            );
        }
        editor
    }

    pub(super) fn in_call(&self) -> bool {
        self.call
            .as_ref()
            .is_some_and(|c| self.data.server == c.server && self.data.target == c.channel)
    }
    pub(super) fn direct_call(&mut self, n: Id, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.call.is_some() || find(&self.data.friends, n)["status"] != "friend" {
            return;
        }
        if self.data.server != 0 || self.data.target != n {
            self.select(0, n, w, cx);
        }
        self.join_or_return(n, w, cx);
    }
    pub(super) fn join_or_return(&mut self, n: Id, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(call) = &self.call {
            self.select(call.server, call.channel, w, cx);
        } else {
            match Call::start(
                self.client.clone(),
                self.data.server,
                n,
                st(self.data.channel(), "name"),
                id(&self.user),
                (self.audio.prefs.clone(), self.audio.voice.clone()),
                self.data.channel()["incoming_call"]
                    .as_str()
                    .map(str::to_owned),
            ) {
                Ok(c) => {
                    self.keys.reset();
                    self.call = Some(c);
                    self.update_overlay();
                    self.show_chat = w.viewport_size().width > px(1180.);
                }
                Err(e) => self.notify(e),
            }
        }
        cx.notify();
    }
    pub(super) fn command(&self, c: Command) {
        if let Some(call) = &self.call {
            call.send(c);
        }
    }
    fn hangup(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.call = None;
        self.update_overlay();
        self.modal = None;
        if let Some(old) = self.frame.take() {
            let _ = w.drop_image(old);
        }
        cx.notify();
    }
    pub(super) fn call_strip(&self, c: &Call, cx: &mut Context<Self>) -> Div {
        let mic = c.live.mic;
        col()
            .bg(rgb(0x203832))
            .p(px(10.))
            .gap(px(6.))
            .child(
                row()
                    .gap(px(5.))
                    .child(
                        button("to-call")
                            .px(px(5.))
                            .justify_start()
                            .flex_1()
                            .min_w_0()
                            .flex_shrink(1.)
                            .child(icon("headphones", 16., MINT))
                            .child(bold(c.name.clone(), 13., MINT).truncate().flex_1())
                            .on_click(cx.listener(|s, _, w, cx| s.join_or_return(0, w, cx))),
                    )
                    .child(
                        tool(
                            "mute-strip",
                            if mic { "mic" } else { "mic-off" },
                            if mic { "静音" } else { "打开麦克风" },
                        )
                        .on_click(
                            cx.listener(move |s, _, _, _| {
                                s.call_key(crate::keys::Action::Mic, true)
                            }),
                        ),
                    )
                    .child(
                        button("hangup")
                            .size(px(29.))
                            .child(icon("phone-off", 18., RED))
                            .on_click(cx.listener(|s, _, w, cx| s.hangup(w, cx))),
                    ),
            )
            .when(c.live.sharing, |s| {
                s.child(
                    button("stop-strip")
                        .bg(rgb(0x542c37))
                        .h(px(33.))
                        .child(icon("screen-share-off", 16., RED))
                        .child(bold("停止共享", 13., RED))
                        .on_click(cx.listener(|s, _, _, _| s.command(Command::Stop))),
                )
            })
    }
    pub(super) fn share_options(&self, cx: &mut Context<Self>) -> Div {
        let changing = self.call.as_ref().is_some_and(|c| c.live.sharing);
        let mut quality = row().flex_wrap().gap(px(8.));
        for i in [0, 4, 3, 1, 2] {
            let label = PRESETS[i].0;
            let chosen = self.audio.prefs.quality == i;
            quality = quality.child(
                button(("preset", i))
                    .w(px(122.))
                    .h(px(44.))
                    .bg(rgb(if chosen { 0x204236 } else { BUTTON }))
                    .child(bold(label, 13., if chosen { MINT } else { LIGHT }))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.audio.prefs.quality = i;
                        s.persist_audio();
                        cx.notify();
                    })),
            );
        }
        let (_, h, f) = PRESETS[self.audio.prefs.quality];
        let mut rates = row().gap(px(8.));
        for (i, label) in ["省流", "标准", "高清"].into_iter().enumerate() {
            let selected = self.audio.prefs.bitrate == i;
            let rate = fourdm_screen::target_kbps(h, f, i).unwrap() as f32 / 1000.;
            rates = rates.child(
                button(("bitrate", i))
                    .flex_1()
                    .h(px(37.))
                    .bg(rgb(if selected { 0x204236 } else { BUTTON }))
                    .child(text(
                        format!("{label} {rate} Mbps"),
                        13.,
                        if selected { MINT } else { LIGHT },
                    ))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.audio.prefs.bitrate = i;
                        s.persist_audio();
                        cx.notify();
                    })),
            );
        }
        let system_allowed = self
            .call
            .as_ref()
            .is_some_and(|c| c.live.allows(voice_rules::SYSTEM));
        let sys = self.system_audio && system_allowed;
        col()
            .gap(px(15.))
            .when(cfg!(windows), |r| {
                r.child(quality)
                    .child(text("H.264 目标码率  ·  每位观看者", 13., LIGHT))
                    .child(rates)
            })
            .child(text(
                if cfg!(target_os = "macos") {
                    "共享主屏幕，包括通知。最高 720p / 10 FPS，不含系统声音。"
                } else if self.call.as_ref().is_some_and(|c| c.live.supports_h264()) {
                    "优先使用显卡编码。实际帧率取决于设备和网络。"
                } else {
                    "有设备不支持 H.264，将使用兼容模式（最高 720p / 10 FPS）。"
                },
                13.,
                SOFT,
            ))
            .when(!changing && cfg!(windows) && !system_allowed, |r| {
                r.child(text("此频道已禁用共享系统声音", 13., SOFT))
            })
            .when(!changing && cfg!(windows) && system_allowed, |r| {
                r.child(
                    button("sysaudio")
                        .h(px(38.))
                        .justify_start()
                        .child(icon(
                            if sys { "check" } else { "volume-2" },
                            17.,
                            if sys { MINT } else { SOFT },
                        ))
                        .child(text(
                            if sys {
                                "共享全部系统声音 · 已开启"
                            } else {
                                "共享全部系统声音 · 已关闭"
                            },
                            14.,
                            WHITE,
                        ))
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.system_audio = !s.system_audio;
                            cx.notify();
                        })),
                )
                .child(text(
                    "系统声音包含通知和通话中对方的声音，可能产生回音。",
                    13.,
                    if sys { RED } else { SOFT },
                ))
            })
            .child(
                solid(
                    "share-now",
                    if changing {
                        "应用画质"
                    } else {
                        "开始共享主屏幕"
                    },
                    "screen-share",
                )
                .on_click(cx.listener(move |s, _, _, cx| {
                    let (_, height, fps) = PRESETS[s.audio.prefs.quality];
                    s.command(Command::Share(
                        height,
                        fps,
                        s.audio.prefs.bitrate,
                        (!changing).then_some(s.system_audio),
                    ));
                    s.modal = None;
                    s.system_audio = false;
                    cx.notify();
                })),
            )
    }
    fn tiles(&self, c: &Call, small: bool, width: f32, cx: &mut Context<Self>) -> Div {
        let count = c.live.people.len();
        let available = width - 337. - if self.show_chat { 335. } else { 0. };
        let columns = ((available / if small { 148. } else { 190. }) as usize)
            .max(1)
            .min(if small {
                count.max(1)
            } else {
                (count as f32).sqrt().ceil() as usize
            });
        let mut grid = col()
            .gap(px(10.))
            .w_full()
            .min_h_0()
            .when(small, |g| g.h(px(110.)).flex_shrink_0())
            .when(!small, |g| g.flex_1());
        let mut tiles = row();
        for (index, (n, p)) in c.live.people.iter().enumerate() {
            if index % columns == 0 {
                tiles =
                    row()
                        .gap(px(10.))
                        .w_full()
                        .flex_1()
                        .min_h(px(if small { 108. } else { 154. }));
            }
            let peer = *n;
            let color = TINT[(*n as usize - 1) % 4];
            let fg = if p.talking { MINT } else { LIGHT };
            let name = if *n == c.me {
                format!("{} (我)", p.name)
            } else if p.web {
                format!("{} · 网页", p.name)
            } else {
                p.name.clone()
            };
            tiles = tiles.child(
                col()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .items_center()
                    .justify_center()
                    .relative()
                    .gap(px(9.))
                    .bg(rgb(if p.talking { SPEAKING } else { color }))
                    .rounded(px(14.))
                    .child(self.avatar(
                        *n,
                        if small {
                            48.
                        } else if count <= 4 {
                            94.
                        } else {
                            64.
                        },
                    ))
                    .when(peer != c.me, |r| {
                        r.child(
                            tool(("peer-volume", peer as usize), "volume-2", "调整此成员音量")
                                .absolute()
                                .right(px(8.))
                                .top(px(8.))
                                .on_click(cx.listener(move |s, _, w, cx| {
                                    s.open(Dialog::Volume(peer), w, cx)
                                })),
                        )
                    })
                    .child(
                        row()
                            .gap(px(6.))
                            .px(px(6.))
                            .max_w_full()
                            .child(bold(name, 13., if p.talking { MINT } else { WHITE }).truncate())
                            .child(icon(
                                if !p.connected {
                                    "refresh-cw"
                                } else if p.talking {
                                    "audio-lines"
                                } else if p.mic {
                                    "mic"
                                } else {
                                    "mic-off"
                                },
                                15.,
                                fg,
                            )),
                    )
                    .when(p.sharing, |s| {
                        s.child(div().absolute().top(px(9.)).left(px(10.)).child(icon(
                            "monitor-up",
                            16.,
                            MINT,
                        )))
                    })
                    .when(!p.connected, |s| {
                        s.child(text(
                            if p.web && !c.live.web_direct {
                                "等待允许直连"
                            } else if c.started.elapsed().as_secs() > 12 {
                                "等待网络连接"
                            } else {
                                "连接中…"
                            },
                            11.,
                            SOFT,
                        ))
                    }),
            );
            if (index + 1) % columns == 0 || index + 1 == count {
                grid = grid.child(std::mem::replace(&mut tiles, row()));
            }
        }
        col()
            .min_h_0()
            .w_full()
            .when(small, |g| g.h(px(110.)).flex_shrink_0())
            .when(!small, |g| g.flex_1())
            .child(grid.id("participant-grid").overflow_y_scroll())
    }
    fn shared_screen(&self, c: &Call, cx: &mut Context<Self>) -> Div {
        let p = c.live.source.and_then(|id| c.live.people.get(&id));
        let caption = p.map(|p| format!("{} 的屏幕", p.name)).unwrap_or_default();
        let codec = p.map(|p| p.codec.as_str()).unwrap_or_default();
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .bg(rgb(0x08090b))
            .rounded(px(15.))
            .overflow_hidden()
            .when(self.frame.is_none(), |s| {
                s.child(row().absolute().inset_0().justify_center().child(text(
                    "等待首帧…",
                    14.,
                    SOFT,
                )))
            })
            .when_some(self.frame.clone(), |s, f| {
                s.child(
                    img(f)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .rounded(px(15.))
                        .object_fit(ObjectFit::Contain),
                )
            })
            .child(
                row()
                    .absolute()
                    .left(px(13.))
                    .top(px(13.))
                    .rounded(px(9.))
                    .bg(rgba(0x101117da))
                    .p(px(9.))
                    .gap(px(8.))
                    .child(div().size(px(7.)).rounded_full().bg(rgb(RED)))
                    .child(bold(caption, 13., WHITE))
                    .child(text(format!("{}   {} FPS", codec, c.live.fps), 11., LIGHT)),
            )
            .child(
                button("expand")
                    .absolute()
                    .right(px(12.))
                    .bottom(px(12.))
                    .size(px(38.))
                    .bg(rgba(0x101117db))
                    .child(icon(
                        if c.expanded { "minimize" } else { "maximize" },
                        19.,
                        WHITE,
                    ))
                    .on_click(cx.listener(|s, _, _, cx| {
                        if let Some(c) = &mut s.call {
                            c.expanded = !c.expanded;
                            c.send(Command::Expand(c.expanded));
                            cx.notify();
                        }
                    })),
            )
    }
    fn volume_button(&self, c: &Call, input: bool, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let (i, id, action, label, glyph, hint, off) = if input {
            let mic = c.live.mic;
            (
                0,
                "mic",
                Action::Mic,
                "麦克风增益",
                if mic { "mic" } else { "mic-off" },
                if mic { "静音" } else { "开启麦克风" },
                !mic,
            )
        } else {
            let deaf = c.live.deaf;
            (
                1,
                "listen",
                Action::Deaf,
                "播放总音量",
                if deaf { "headphone-off" } else { "headphones" },
                if deaf {
                    "恢复声音"
                } else {
                    "关闭接收声音"
                },
                deaf,
            )
        };
        let open = w.use_keyed_state(("call-volume", i), cx, |_, _| false);
        let visible = *open.read(cx);
        let hover = open.clone();
        // Keep the button and popup in one hitbox. GPUI suspends hover during a drag.
        let control = col()
            .id(("volume-control", i))
            .absolute()
            .bottom_0()
            .w_full()
            .items_center()
            .gap(px(6.))
            .occlude()
            .on_hover(move |over, _, cx| {
                if !cx.has_active_drag() {
                    hover.write(cx, *over);
                }
            })
            .when(visible, |r| {
                let slider = &self.audio.sliders[i];
                let value = slider.read(cx).value().start().round() as u16;
                let color = motion::LEVEL_COLORS[i];
                let key = self.keys.bindings.label(action);
                r.on_mouse_up_out(MouseButton::Left, move |_, _, cx| open.write(cx, false))
                    .child(
                        text(format!("{hint}  {key}"), 12., LIGHT)
                            .whitespace_nowrap()
                            .rounded(px(7.))
                            .px(px(9.))
                            .py(px(4.))
                            .bg(rgb(BUTTON)),
                    )
                    .child(
                        col()
                            .w_full()
                            .items_center()
                            .rounded(px(13.))
                            .bg(rgb(BUTTON))
                            .shadow_md()
                            .pt(px(7.))
                            .pb(px(17.))
                            .gap(px(14.))
                            .child(bold(
                                format!("{value}%"),
                                12.,
                                if value == 0 { RED } else { color },
                            ))
                            .child(
                                Slider::new(slider)
                                    .vertical()
                                    .flex_none()
                                    .bg(rgb(color))
                                    .text_color(rgb(WHITE))
                                    .accessibility_label(label),
                            ),
                    )
            })
            .child(
                button(id)
                    .size(px(45.))
                    .rounded(px(13.))
                    .bg(rgb(if input && off { 0x462a32 } else { BUTTON }))
                    .child(icon(glyph, 21., if off { RED } else { WHITE }))
                    .on_click(cx.listener(move |s, _, _, _| s.call_key(action, true))),
            );
        div()
            .relative()
            .size(px(45.))
            .flex_shrink_0()
            .child(control)
    }

    pub(super) fn voice_view(&self, c: &Call, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let width = f32::from(w.viewport_size().width);
        let live = &c.live;
        let share = live.sharing;
        let n = live.people.len();
        let elapsed = c.started.elapsed().as_secs();
        let has_web = live.people.values().any(|p| p.web);
        let mut area = col().flex_1().min_w_0().h_full();
        if !c.expanded {
            area = area.child(
                section()
                    .child(icon("volume-2", 21., MINT))
                    .child(bold(c.name.clone(), 17., WHITE).truncate())
                    .child(text(
                        if c.server == 0 && n < 2 {
                            "等待对方接听…".to_string()
                        } else {
                            format!("{} 人  ·  {:02}:{:02}", n, elapsed / 60, elapsed % 60)
                        },
                        13.,
                        SOFT,
                    ))
                    .child(fill())
                    .child(text(
                        if self.client.secure() && has_web && live.web_direct {
                            "TLS 中继 · 网页 UDP 直连"
                        } else if self.client.secure() {
                            "TLS 中继"
                        } else {
                            "UDP 直连"
                        },
                        12.,
                        MINT,
                    ))
                    .when(c.server != 0 && self.data.can(perm::INVITE), |r| {
                        r.child(
                            tool("call-invite", "user-plus", "邀请成员")
                                .on_click(cx.listener(|s, _, w, cx| s.open(Dialog::Invite, w, cx))),
                        )
                    })
                    .when(
                        c.server != 0
                            && self.voice_rules_supported
                            && self.data.can(perm::CHANNELS),
                        |r| {
                            let channel = c.channel;
                            r.child(
                                tool("call-permissions", "shield", "管理频道通话权限").on_click(
                                    cx.listener(move |s, _, w, cx| {
                                        s.open(Dialog::EditChannel(channel), w, cx)
                                    }),
                                ),
                            )
                        },
                    )
                    .child(
                        tool("show-chat", "message-circle", "展开或收起文字聊天")
                            .relative()
                            .when(!self.show_chat && unread(self.data.channel()) > 0, |b| {
                                b.child(
                                    unread_badge(unread(self.data.channel()))
                                        .absolute()
                                        .top(px(-7.))
                                        .right(px(-9.)),
                                )
                            })
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.show_chat = !s.show_chat;
                                cx.notify();
                            })),
                    ),
            );
        }
        let mut stage = col()
            .flex_1()
            .min_h_0()
            .px(px(17.))
            .pt(px(16.))
            .gap(px(13.));
        if has_web && !live.web_direct {
            stage = stage.child(
                row()
                    .gap(px(10.))
                    .justify_center()
                    .child(text(
                        "网页语音需 UDP 直连，网页成员可见你的 IP 地址",
                        13.,
                        LIGHT,
                    ))
                    .child(
                        chip("web-direct", "volume-2", "本次通话允许直连")
                            .on_click(cx.listener(|s, _, _, _| s.command(Command::AllowWebDirect))),
                    ),
            );
        }
        if live.source.is_some() {
            stage = stage.child(self.shared_screen(c, cx));
            if !c.expanded {
                stage = stage.child(self.tiles(c, true, width, cx));
            }
        } else {
            if n == 0 {
                stage = stage.child(
                    row()
                        .flex_1()
                        .justify_center()
                        .gap(px(9.))
                        .child(icon("audio-lines", 20., MINT))
                        .child(text("正在连接语音…", 15., LIGHT)),
                );
            } else {
                stage = stage.child(self.tiles(c, false, width, cx));
                if n == 1 && c.server != 0 && self.data.can(perm::INVITE) {
                    stage = stage.child(
                        row()
                            .justify_center()
                            .gap(px(10.))
                            .child(text("等待朋友加入", 14., SOFT))
                            .child(chip("send-invite", "user-plus", "邀请成员").on_click(
                                cx.listener(|s, _, w, cx| s.open(Dialog::Invite, w, cx)),
                            )),
                    );
                }
            }
        }
        let mut actions = row()
            .justify_center()
            .h(px(83.))
            .flex_shrink_0()
            .gap(px(10.));
        if live.ready {
            actions = actions
                .child(self.volume_button(c, true, w, cx))
                .child(self.volume_button(c, false, w, cx))
                .when(!live.allows(voice_rules::SCREEN), |r| {
                    r.child(
                        tool("share-disabled", "screen-share-off", "此频道已禁用屏幕共享")
                            .size(px(45.))
                            .bg(rgb(BUTTON))
                            .cursor_default()
                            .opacity(0.6),
                    )
                })
                .when(live.allows(voice_rules::SCREEN), |r| {
                    r.child(
                        solid(
                            "share",
                            if share {
                                "停止共享"
                            } else {
                                "共享屏幕"
                            },
                            if share {
                                "screen-share-off"
                            } else {
                                "screen-share"
                            },
                        )
                        .h(px(45.))
                        .rounded(px(13.))
                        .when(share, |r| r.bg(rgb(RED)))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if share {
                                s.command(Command::Stop);
                            } else if s.call.as_ref().is_some_and(|c| c.live.source.is_some()) {
                                s.notify("已有成员正在共享屏幕");
                                cx.notify();
                            } else {
                                s.system_audio = false;
                                s.open(Dialog::Sharing, w, cx);
                            }
                        })),
                    )
                })
                .when(share && cfg!(windows), |r| {
                    r.child(
                        tool("live-quality", "screen-share", "调整共享画质")
                            .on_click(cx.listener(|s, _, w, cx| s.open(Dialog::Sharing, w, cx))),
                    )
                })
                .when(c.expanded || !self.show_chat || width >= 1210., |r| {
                    r.child(self.studio_button("live-studio", cx))
                })
                .child(
                    tool("sound-settings", "settings", "音频设置")
                        .size(px(45.))
                        .rounded(px(13.))
                        .bg(rgb(BUTTON))
                        .on_click(cx.listener(|s, _, w, cx| s.open(Dialog::Sound, w, cx))),
                );
        }
        area.child(stage)
            .child(
                actions.child(
                    button("leave-call")
                        .px(px(17.))
                        .h(px(45.))
                        .rounded(px(13.))
                        .bg(rgb(0xe6525e))
                        .child(icon("phone-off", 20., WHITE))
                        .child(bold("离开", 14., WHITE))
                        .on_click(cx.listener(|s, _, w, cx| s.hangup(w, cx))),
                ),
            )
            .when(live.system, |r| {
                r.child(text("系统声音正在共享", 13., RED).self_center().mb(px(9.)))
            })
    }
}
