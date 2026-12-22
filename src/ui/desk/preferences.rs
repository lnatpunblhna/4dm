use super::motion::{Art, Scene};
use super::*;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Section {
    Account,
    Audio,
    Screen,
    Studio,
    Game,
    Keys,
    Plugins,
    Updates,
}

impl Section {
    fn all() -> [Self; 8] {
        [
            Self::Account,
            Self::Audio,
            Self::Screen,
            Self::Studio,
            Self::Game,
            Self::Keys,
            Self::Plugins,
            Self::Updates,
        ]
    }
    pub fn adjacent(self, forward: bool) -> Self {
        let all = Self::all();
        let step = if forward { 1 } else { all.len() - 1 };
        all[(self as usize + step) % all.len()]
    }

    pub fn scene(self, volumes: [u16; 3]) -> Scene {
        match self {
            Self::Account => Scene::new(
                "个人资料",
                "管理头像、账号和当前连接。",
                "user",
                0x41438b,
                Art::Orbit,
            ),
            Self::Audio => Scene::new(
                "语音与音频",
                "选择通话设备，调整音量和麦克风处理。",
                "headphones",
                0x225da1,
                Art::Mixer(volumes),
            ),
            Self::Screen => Scene::new(
                "屏幕共享",
                "管理共享屏幕所需的 FFmpeg 组件。",
                "screen-share",
                0x3252ad,
                Art::Layers,
            ),
            Self::Studio => Scene::new(
                "变音工坊",
                "为麦克风选择音色，独立调整音高和混合比例。",
                "wand-sparkles",
                0x7652da,
                Art::Wave,
            ),
            Self::Game => Scene::new(
                "游戏浮窗",
                "在游戏中查看发言人、静音和共享状态。",
                "gamepad-2",
                0x8a427b,
                Art::Wave,
            ),
            Self::Keys => Scene::new(
                "快捷键",
                "快速搜索消息，在通话中切换麦克风和耳机。",
                "keyboard",
                0x525796,
                Art::Keys,
            ),
            Self::Plugins => Scene::new(
                "命令与扩展",
                "在聊天输入框中使用已加载的命令。",
                "puzzle",
                0x804589,
                Art::Network,
            ),
            Self::Updates => Scene::new(
                "版本更新",
                "检查新版本并设置自动下载。",
                "refresh-cw",
                0x126766,
                Art::Layers,
            ),
        }
    }
}

impl Desk {
    fn download_component(&mut self, cx: &mut Context<Self>) {
        if self.component.progress.is_some() || crate::ffmpeg::ready() {
            return;
        }
        let progress = Arc::default();
        self.component.progress = Some(Arc::clone(&progress));
        self.component.error = None;
        let task = cx
            .background_executor()
            .spawn(async move { crate::ffmpeg::install(&progress) });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |s, cx| {
                s.component.progress = None;
                match result {
                    Err(e) => s.component.error = Some(e),
                    Ok(()) => {
                        let resume = s.share_after_install.take();
                        if s.section == Section::Screen
                            && s.modal == Some(Dialog::Settings)
                            && s.in_call()
                            && s.call.as_ref().is_some_and(|c| {
                                resume == Some(c.started)
                                    && c.live.source.is_none()
                                    && !c.live.sharing
                            })
                        {
                            // Never start capture or enable loopback on download completion.
                            s.system_audio = false;
                            s.modal = Some(Dialog::Sharing);
                        } else {
                            s.notify("FFmpeg 已就绪，可以共享屏幕");
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn preferences(&mut self, section: Section, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.open(
            if section == Section::Audio {
                Dialog::Sound
            } else {
                Dialog::Settings
            },
            w,
            cx,
        );
        self.section = section;
    }

    fn account_page(&self, small: bool, cx: &mut Context<Self>) -> Div {
        let uid = id(&self.user);
        let name = st(&self.user, "name");
        let link = self.client.secure();
        let profile = col()
            .rounded(px(20.))
            .bg(rgb(PANEL))
            .overflow_hidden()
            .flex_shrink_0()
            .child(
                img(self.station.horizon.clone())
                    .w_full()
                    .h(px(if small { 126. } else { 185. }))
                    .object_fit(ObjectFit::Cover)
                    .rounded_t(px(20.)),
            )
            .child(
                row()
                    .px(px(25.))
                    .pb(px(21.))
                    .gap(px(17.))
                    .items_end()
                    .child(
                        row()
                            .relative()
                            .mt(px(-35.))
                            .size(px(102.))
                            .rounded_full()
                            .justify_center()
                            .bg(rgb(PANEL))
                            .child(self.avatar(uid, 92.))
                            .child(
                                div()
                                    .absolute()
                                    .right(px(5.))
                                    .bottom(px(5.))
                                    .size(px(23.))
                                    .rounded_full()
                                    .border_4()
                                    .border_color(rgb(PANEL))
                                    .bg(rgb(if self.online { MINT } else { RED })),
                            ),
                    )
                    .child(
                        col()
                            .pt(px(10.))
                            .gap(px(2.))
                            .flex_1()
                            .min_w_0()
                            .child(bold(name, 23., WHITE).truncate())
                            .child(text(
                                format!(
                                    "{}   ·   ID  {uid}",
                                    if self.online { "在线" } else { "离线" }
                                ),
                                13.,
                                SOFT,
                            )),
                    )
                    .when(self.profiles, |r| {
                        r.child(
                            chip("portrait", "image", "更换头像")
                                .mb(px(4.))
                                .bg(rgb(PRIMARY))
                                .on_click(cx.listener(|s, _, _, cx| s.choose_avatar(cx))),
                        )
                        .when(
                            self.data.portraits.contains_key(&uid),
                            |r| {
                                r.child(
                                    tool("reset-portrait", "rotate-ccw", "恢复默认头像")
                                        .mb(px(6.))
                                        .on_click(cx.listener(|s, _, _, cx| {
                                            s.run(json!({"op":"set_avatar","pixels":null}), cx)
                                        })),
                                )
                            },
                        )
                    }),
            );
        let mut links = row().gap(px(14.));
        for (i, (section, copy, tint)) in [
            (Section::Audio, "设备与麦克风处理", 0x87caff),
            (Section::Studio, "音色预设与本地试听", 0xc0a3ff),
        ]
        .into_iter()
        .enumerate()
        {
            let entry = section.scene(self.audio.prefs.volumes);
            links = links.child(
                quiet_button(("account-link", i))
                    .flex_1()
                    .min_w_0()
                    .gap(px(14.))
                    .h(px(if small { 72. } else { 92. }))
                    .px(px(18.))
                    .rounded(px(16.))
                    .bg(rgb(PANEL))
                    .border_1()
                    .border_color(rgb(EDGE))
                    .child(
                        row()
                            .size(px(43.))
                            .rounded(px(14.))
                            .bg(rgb(tint).opacity(0.14))
                            .justify_center()
                            .child(icon(entry.icon, 22., tint)),
                    )
                    .child(
                        col()
                            .flex_1()
                            .gap(px(4.))
                            .child(bold(entry.title, 15., WHITE))
                            .child(text(copy, 12., SOFT)),
                    )
                    .child(icon("chevron-right", 16., SOFT))
                    .on_click(cx.listener(move |s, _, w, cx| s.preferences(section, w, cx))),
            );
        }
        col()
            .gap(px(if small { 14. } else { 22. }))
            .child(profile)
            .child(links)
            .child(
                col()
                    .gap(px(12.))
                    .child(bold("账号与连接", 16., WHITE))
                    .child(
                        col()
                            .rounded(px(16.))
                            .bg(rgb(PANEL))
                            .border_1()
                            .border_color(rgb(EDGE))
                            .px(px(21.))
                            .child(
                                row()
                                    .gap(px(13.))
                                    .h(px(66.))
                                    .child(icon("server", 19., ACCENT))
                                    .child(text("当前服务器", 14., LIGHT))
                                    .child(fill())
                                    .child(
                                        text(self.client.addr.clone(), 14., WHITE)
                                            .max_w(px(310.))
                                            .truncate(),
                                    )
                                    .child(badge(
                                        if link { "TLS 1.3" } else { "明文连接" },
                                        if link { MINT } else { 0xffc079 },
                                        BUTTON,
                                    )),
                            )
                            .when(self.account_controls, |panel| {
                                panel.child(
                                    row()
                                        .gap(px(12.))
                                        .h(px(60.))
                                        .border_t_1()
                                        .border_color(rgb(EDGE))
                                        .child(chip("password", "lock", "修改密码").on_click(
                                            cx.listener(|s, _, w, cx| {
                                                s.open(Dialog::Password, w, cx)
                                            }),
                                        ))
                                        .child(
                                            chip("logout-others", "log-out", "退出其他登录")
                                                .on_click(cx.listener(|s, _, w, cx| {
                                                    s.open(
                                                        Dialog::Confirm("logout_others", 0),
                                                        w,
                                                        cx,
                                                    )
                                                })),
                                        ),
                                )
                            })
                            .child(
                                row().h(px(60.)).border_t_1().border_color(rgb(EDGE)).child(
                                    quiet_button("logout")
                                        .px(px(7.))
                                        .h(px(34.))
                                        .child(icon("log-out", 16., RED))
                                        .child(bold("退出账号", 14., RED))
                                        .on_click(cx.listener(|s, _, _, cx| {
                                            s.logout();
                                            cx.notify();
                                        })),
                                ),
                            ),
                    ),
            )
    }
    pub(super) fn settings_view(&self, size: Size<Pixels>, cx: &mut Context<Self>) -> Div {
        let compact = f32::from(size.height) < 800.;
        let narrow = f32::from(size.width) < 1160.;
        let scene = self.section.scene(self.audio.prefs.volumes);
        let step = if compact { 41. } else { 47. };
        let group = if compact { 32. } else { 42. };
        let offset = |i: usize| {
            i as f32 * step
                + group * (1. + (i >= 1) as u8 as f32 + (i >= Section::Keys as usize) as u8 as f32)
        };
        let idx = self.motion.row.floor() as usize;
        let top = offset(idx) + (offset(idx + 1) - offset(idx)) * self.motion.row.fract();
        let mut menu = col().relative().child(
            div()
                .absolute()
                .top(px(top))
                .w_full()
                .h(px(step - 4.))
                .rounded(px(12.))
                .bg(linear_gradient(
                    90.,
                    linear_color_stop(rgb(0x41366d), 0.),
                    linear_color_stop(rgb(0x302b50), 1.),
                ))
                .child(
                    div()
                        .absolute()
                        .left(px(0.))
                        .top(px((step - 22.) * 0.5))
                        .h(px(18.))
                        .w(px(3.))
                        .rounded_full()
                        .bg(rgb(ACCENT)),
                ),
        );
        for (i, section) in Section::all().into_iter().enumerate() {
            if let Some(label) = match i {
                0 => Some("我的账号"),
                1 => Some("语音与游戏"),
                5 => Some("应用设置"),
                _ => None,
            } {
                menu = menu.child(
                    col()
                        .h(px(group))
                        .justify_end()
                        .pb(px(7.))
                        .pl(px(14.))
                        .child(bold(label, 12., SOFT)),
                );
            }
            let entry = section.scene(self.audio.prefs.volumes);
            let on = self.section == section;
            menu = menu.child(
                quiet_button(("section", i))
                    .justify_start()
                    .gap(px(14.))
                    .h(px(step - 4.))
                    .mb(px(4.))
                    .px(px(15.))
                    .child(icon(entry.icon, 19., if on { ACCENT } else { SOFT }))
                    .child(bold(entry.title, 14., if on { WHITE } else { LIGHT }))
                    .when(
                        section == Section::Studio && self.audio.prefs.effect().active(),
                        |b| {
                            b.child(fill())
                                .child(div().size(px(7.)).rounded_full().bg(rgb(MINT)))
                        },
                    )
                    .on_click(cx.listener(move |s, _, w, cx| s.preferences(section, w, cx))),
            );
        }
        let sidebar = col()
            .w(px(if narrow { 220. } else { 249. }))
            .h_full()
            .flex_shrink_0()
            .px(px(16.))
            .py(px(if compact { 12. } else { 22. }))
            .bg(rgb(0x161725))
            .border_r_1()
            .border_color(rgb(EDGE))
            .child(
                row()
                    .h(px(48.))
                    .pl(px(11.))
                    .gap(px(13.))
                    .child(
                        row()
                            .size(px(36.))
                            .justify_center()
                            .rounded(px(12.))
                            .bg(rgb(PRIMARY))
                            .child(icon("settings", 21., WHITE)),
                    )
                    .child(bold("设置", 22., WHITE)),
            )
            .child(menu)
            .child(fill())
            .when(!compact, |r| {
                r.child(
                    row()
                        .gap(px(6.))
                        .pl(px(12.))
                        .pb(px(20.))
                        .child(badge("Ctrl", LIGHT, BUTTON))
                        .child(badge("↑", LIGHT, BUTTON))
                        .child(badge("↓", LIGHT, BUTTON))
                        .child(text("切换分区", 12., SOFT)),
                )
            })
            .child(
                quiet_button("return")
                    .h(px(46.))
                    .justify_start()
                    .px(px(12.))
                    .gap(px(11.))
                    .child(icon("arrow-left", 18., LIGHT))
                    .child(bold("返回社区", 14., LIGHT))
                    .child(fill())
                    .child(badge("Esc", SOFT, BUTTON))
                    .on_click(cx.listener(|s, _, _, cx| {
                        if !s.busy {
                            s.modal = None;
                            s.error.clear();
                            cx.notify();
                        }
                    })),
            );
        let mut content = col().gap(px(if compact { 12. } else { 17. }));
        content = match self.section {
            Section::Account => self.account_page(compact, cx),
            Section::Studio => self.studio_page(compact, cx),
            Section::Audio => {
                if let Some(Dialog::Device(input)) = self.modal {
                    content
                        .child(bold(
                            if input {
                                "选择输入设备"
                            } else {
                                "选择输出设备"
                            },
                            16.,
                            WHITE,
                        ))
                        .child(self.device_options(input, cx))
                } else {
                    content.child(self.audio_options(compact, cx))
                }
            }
            Section::Screen => {
                let downloading = self.component.progress.is_some();
                let installed = crate::ffmpeg::ready() && !downloading;
                let status = if installed {
                    badge("已安装", MINT, BUTTON)
                } else if downloading {
                    badge("安装中", ACCENT, BUTTON)
                } else {
                    badge("未安装", ACCENT, BUTTON)
                };
                let description = "从 Gyan 下载，校验通过后安装到当前 Windows 用户目录。语音和聊天无需安装此组件。";
                content
                    .child(
                        row()
                            .gap(px(10.))
                            .child(bold("FFmpeg 9.1", 17., WHITE))
                            .child(fill())
                            .child(status),
                    )
                    .child(text(description, 14., LIGHT))
                    .when(!installed, |c| {
                        c.child(
                            solid("get-ffmpeg", self.component.label(), "download")
                                .when(downloading, |b| b.opacity(0.7))
                                .on_click(cx.listener(|s, _, _, cx| s.download_component(cx))),
                        )
                    })
                    .when_some(self.component.error.clone(), |c, e| {
                        c.child(text(e, 13., RED))
                    })
                    .when(installed && self.in_call(), |c| {
                        c.child(
                            chip("back-call", "headphones", "返回通话").on_click(cx.listener(
                                |s, _, _, cx| {
                                    s.modal = None;
                                    cx.notify();
                                },
                            )),
                        )
                    })
            }
            Section::Game => content
                .child(bold("浮窗显示", 15., WHITE))
                .child(
                    row()
                        .gap(px(8.))
                        .child(
                            chip(
                                "toggle",
                                "gamepad-2",
                                if self.overlay.is_some() {
                                    "关闭游戏浮窗"
                                } else {
                                    "开启游戏浮窗"
                                },
                            )
                            .flex_1()
                            .on_click(cx.listener(|s, _, _, cx| s.toggle_overlay(cx))),
                        )
                        .when(self.overlay.is_some(), |r| {
                            r.child(chip("show-overlay", "eye", "显隐").on_click(cx.listener(
                                |s, _, _, _| {
                                    if let Some(o) = &s.overlay {
                                        o.toggle_visibility();
                                    }
                                },
                            )))
                            .child(
                                chip("move-overlay", "move", "移动").on_click(cx.listener(
                                    |s, _, _, _| {
                                        if let Some(o) = &s.overlay {
                                            o.move_corner();
                                        }
                                    },
                                )),
                            )
                        }),
                )
                .child(text(
                    self.overlay
                        .as_ref()
                        .map(Overlay::shortcuts)
                        .unwrap_or("通话时显示发言人、静音及共享状态。"),
                    12.,
                    SOFT,
                ))
                .when_some(self.overlay.as_ref(), |r, o| {
                    r.child(text(o.voice_keys(), 12., MINT)).child(
                        chip(
                            "overlay-chat",
                            "message-circle",
                            if self.overlay_chat {
                                "空闲显示聊天和私信 · 已开启"
                            } else {
                                "空闲显示聊天和私信 · 已关闭"
                            },
                        )
                        .on_click(cx.listener(|s, _, _, cx| {
                            s.overlay_chat = !s.overlay_chat;
                            s.update_overlay();
                            cx.notify();
                        })),
                    )
                }),
            Section::Plugins => content
                .child(bold("聊天命令", 14., WHITE))
                .child(
                    col()
                        .id("plugin-list")
                        .max_h(px(174.))
                        .overflow_y_scroll()
                        .child(text(self.plugins.help(), 13., LIGHT))
                        .when(!self.plugin_error.is_empty(), |s| {
                            s.child(text(self.plugin_error.clone(), 13., RED))
                        }),
                )
                .child(
                    chip("reload", "refresh-cw", "重新加载插件").on_click(cx.listener(
                        |s, _, _, cx| {
                            match Plugins::load() {
                                Ok(p) => {
                                    s.plugins = p;
                                    s.plugin_error.clear();
                                    s.notify("插件已重新加载");
                                }
                                Err(e) => s.plugin_error = e,
                            };
                            cx.notify();
                        },
                    )),
                ),
            Section::Updates => content
                .child(bold("4dm 桌面客户端", 18., WHITE))
                .child(self.update_panel(cx)),
            Section::Keys => {
                for (label, keys) in [
                    ("全局搜索", "Ctrl K"),
                    ("未读消息", "Ctrl I"),
                    ("搜索当前对话", "Ctrl F"),
                    ("通话中切换麦克风", "Ctrl Shift M"),
                    ("通话中切换耳机", "Ctrl Shift D"),
                    ("切换设置分区", "Ctrl ↑ / ↓"),
                    ("关闭面板或返回", "Esc"),
                ] {
                    content = content.child(
                        row()
                            .gap(px(7.))
                            .child(text(label, 14., LIGHT))
                            .child(fill())
                            .children(keys.split_whitespace().map(|k| {
                                badge(k, WHITE, BUTTON)
                                    .py(px(5.))
                                    .px(px(11.))
                                    .border_b_2()
                                    .border_color(rgb(0x454967))
                            })),
                    );
                }
                content
            }
        };
        if !self.error.is_empty() {
            content = content.child(text(self.error.clone(), 14., RED));
        }
        let simple = matches!(
            self.section,
            Section::Account | Section::Audio | Section::Studio
        );
        let header = row()
            .gap(px(12.))
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(3.))
                    .child(bold(scene.title, if compact { 24. } else { 28. }, WHITE))
                    .child(text(scene.caption, 13., SOFT).truncate()),
            )
            .child(
                tool("close-settings", "x", "关闭设置")
                    .size(px(36.))
                    .rounded_full()
                    .bg(rgb(BUTTON))
                    .on_click(cx.listener(|s, _, _, cx| {
                        if !s.busy {
                            s.modal = None;
                            s.error.clear();
                            cx.notify();
                        }
                    })),
            );
        if !simple {
            let (lead, sub) = match self.section {
                Section::Screen if crate::ffmpeg::ready() => {
                    ("共享组件已就绪", "在通话中点击「共享屏幕」选择画质。")
                }
                Section::Screen => ("共享前需要安装组件", "安装完成后，由你确认何时开始共享。"),
                Section::Keys => ("键盘操作", "组合键在 4dm 窗口处于前台时生效。"),
                Section::Game => (
                    "桌面浮窗",
                    if self.overlay.is_some() {
                        "已开启，可在下方调整位置和显示内容。"
                    } else {
                        "浮窗已关闭，可在下方开启。"
                    },
                ),
                Section::Plugins => ("本地插件", "使用 /help 随时查看可用命令。"),
                _ => ("当前版本", env!("CARGO_PKG_VERSION")),
            };
            content = col()
                .gap(px(17.))
                .child(
                    row()
                        .h(px(119.))
                        .px(px(24.))
                        .rounded(px(18.))
                        .overflow_hidden()
                        .bg(linear_gradient(
                            105.,
                            linear_color_stop(rgb(0x272341), 0.),
                            linear_color_stop(
                                rgb(0x191c30).blend(rgb(scene.color).opacity(0.52)),
                                1.,
                            ),
                        ))
                        .child(
                            col()
                                .flex_1()
                                .gap(px(7.))
                                .child(bold(lead, 19., WHITE))
                                .child(text(sub, 14., LIGHT)),
                        )
                        .child(self.motion.art(scene.art)),
                )
                .child(
                    content
                        .p(px(21.))
                        .rounded(px(17.))
                        .bg(rgb(PANEL))
                        .border_1()
                        .border_color(rgb(EDGE)),
                );
        }
        let page = col()
            .flex_1()
            .h_full()
            .min_w_0()
            .px(px(if narrow { 26. } else { 42. }))
            .py(px(if compact { 18. } else { 30. }))
            .gap(px(if compact { 16. } else { 24. }))
            .child(header)
            .child(
                div()
                    .id(("settings-page", self.section as usize))
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(self.motion.enter(content, 0.)),
            );
        row()
            .flex_1()
            .min_h_0()
            .w_full()
            .occlude()
            .justify_center()
            .bg(linear_gradient(
                140.,
                linear_color_stop(rgb(0x1c1a32), 0.),
                linear_color_stop(rgb(0x0c0e18), 1.),
            ))
            .px(px(if narrow { 18. } else { 38. }))
            .py(px(if compact { 10. } else { 26. }))
            .child(
                row()
                    .w_full()
                    .max_w(px(1190.))
                    .h_full()
                    .max_h(px(875.))
                    .items_start()
                    .bg(rgb(BG))
                    .border_1()
                    .border_color(rgb(EDGE))
                    .rounded(px(23.))
                    .overflow_hidden()
                    .child(sidebar.rounded_l(px(23.)))
                    .child(page),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::Section;

    #[test]
    fn shortcuts_follow_sidebar_order_and_wrap() {
        let mut current = Section::Updates;
        for next in Section::all() {
            assert!(current.adjacent(true) == next);
            assert!(next.adjacent(false) == current);
            current = next;
        }
    }
}
