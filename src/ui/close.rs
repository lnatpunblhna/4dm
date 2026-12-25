use super::*;
use component::{
    WindowExt,
    button::{Button, ButtonCustomVariant, ButtonVariants},
    checkbox::Checkbox,
};
use settings::CloseAction::{self, Ask, Exit, Tray};

#[cfg(target_os = "macos")]
const MINIMIZE: &str = "最小化到程序坞";
#[cfg(windows)]
const MINIMIZE: &str = "最小化到系统托盘";

fn minimize(win: &Window) -> bool {
    #[cfg(windows)]
    return tray::hide(win);
    #[cfg(target_os = "macos")]
    {
        win.minimize_window();
        true
    }
}
const TRAY_ERROR: &str = "无法创建系统托盘图标，窗口已保留。请重试或直接退出。";
const SAVE_ERROR: &str = "无法保存关闭设置，请检查配置目录的写入权限。";

pub(crate) struct CloseSettings {
    action: CloseAction,
    failed: bool,
}

impl CloseSettings {
    fn save(&mut self, action: CloseAction, cx: &mut Context<Self>) -> bool {
        self.failed = action.save().is_err();
        if !self.failed {
            self.action = action;
        }
        cx.notify();
        !self.failed
    }
}

pub(crate) fn install(win: &Window, cx: &mut App) -> Entity<CloseSettings> {
    let settings = cx.new(|_| CloseSettings {
        action: CloseAction::load(),
        failed: false,
    });
    let prefs = settings.clone();
    win.on_window_should_close(cx, move |win, cx| {
        if win.has_active_dialog(cx) {
            return false;
        }
        let error = match prefs.read(cx).action {
            Exit => return true,
            Tray if minimize(win) => return false,
            Tray => Some(TRAY_ERROR),
            Ask => None,
        };
        let prompt = cx.new(|_| ClosePrompt {
            settings: prefs.clone(),
            remember: false,
            error,
        });
        win.open_dialog(cx, move |dialog, _, _| {
            dialog
                .centered()
                .bg(rgb(PANEL))
                .border_0()
                .font_family(crate::UI_FONT)
                .overlay_closable(false)
                .w(px(482.))
                .title("关闭 4dm")
                .child(prompt.clone())
        });
        false
    });
    settings
}

// Classic rooms and the sign-in screen have no community settings sidebar.
pub(super) fn settings_button(settings: &Entity<CloseSettings>) -> Stateful<Div> {
    let settings = settings.clone();
    quiet_button("settings")
        .size(px(36.))
        .child(icon("settings", 19., SOFT))
        .tooltip(|w, cx| component::tooltip::Tooltip::new("设置").build(w, cx))
        .on_click(move |_, win, cx| {
            let panel = settings.clone();
            win.open_dialog(cx, move |dialog, _, _| {
                dialog
                    .centered()
                    .bg(rgb(BG))
                    .border_0()
                    .font_family(crate::UI_FONT)
                    .w(px(486.))
                    .title("设置")
                    .child(bold("窗口行为", 15., LIGHT).mb(px(10.)))
                    .child(panel.clone())
            });
        })
}

impl Render for CloseSettings {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut options = col().gap(px(10.));
        for (action, label, description) in [
            (Ask, "每次询问", "关闭时选择最小化或直接退出。"),
            (Tray, MINIMIZE, "通话和屏幕共享继续运行。点击应用图标恢复。"),
            (Exit, "直接退出", "结束通话和屏幕共享，退出 4dm。"),
        ] {
            let active = self.action == action;
            options = options.child(
                quiet_button(("close-action", action as usize))
                    .w_full()
                    .justify_start()
                    .px(px(16.))
                    .py(px(13.))
                    .bg(rgb(if active { SELECTED } else { PANEL }))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(4.))
                            .child(bold(label, 15., WHITE))
                            .child(text(description, 13., LIGHT)),
                    )
                    .when(active, |r| r.child(icon("check", 18., ACCENT)))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.save(action, cx);
                    })),
            );
        }
        options.when(self.failed, |r| r.child(text(SAVE_ERROR, 13., RED)))
    }
}

struct ClosePrompt {
    settings: Entity<CloseSettings>,
    remember: bool,
    error: Option<&'static str>,
}

impl ClosePrompt {
    fn choose(&mut self, action: CloseAction, win: &mut Window, cx: &mut Context<Self>) {
        if self.remember && !self.settings.update(cx, |s, cx| s.save(action, cx)) {
            self.error = Some("无法保存选择。请取消勾选「记住我的选择」后重试。");
            cx.notify();
            return;
        }
        match action {
            Tray if minimize(win) => win.close_dialog(cx),
            Tray => {
                self.error = Some(TRAY_ERROR);
                cx.notify();
            }
            Exit => cx.quit(),
            Ask => unreachable!(),
        }
    }
}

fn prompt_button(id: &'static str, label: &'static str, color: u32, cx: &App) -> Button {
    let bg = rgb(color);
    Button::new(id)
        .custom(
            ButtonCustomVariant::new(cx)
                .foreground(rgb(WHITE).into())
                .hover(bg.blend(rgba(0xffffff14)).into())
                .active(bg.blend(rgba(0x00000026)).into()),
        )
        .flex_1()
        .min_w_0()
        .h(px(40.))
        .px(px(8.))
        .rounded(px(10.))
        .bg(bg)
        .font_weight(FontWeight::SEMIBOLD)
        .cursor_pointer()
        .label(label)
}

impl Render for ClosePrompt {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        col()
            .gap(px(16.))
            .child(text(
                if cfg!(target_os = "macos") {"最小化后，通话、麦克风和屏幕共享会继续运行。点击程序坞图标恢复窗口。"} else {"最小化到托盘后，通话、麦克风和屏幕共享会继续运行。点击右下角的 4dm 图标可恢复窗口，右键可退出。"},
                14.,
                LIGHT,
            ))
            .child(text("直接退出会结束通话和屏幕共享。", 14., LIGHT))
            .child(
                Checkbox::new("remember-close")
                    .label("记住我的选择")
                    .checked(self.remember)
                    .on_change(cx.listener(|s, checked, _, cx| {
                        s.remember = *checked;
                        s.error = None;
                        cx.notify();
                    })),
            )
            .when_some(self.error, |r, error| r.child(text(error, 13., RED)))
            .child(
                row()
                    .w_full()
                    .gap(px(10.))
                    .child(
                        prompt_button("cancel-close", "取消", BUTTON, cx)
                            .on_click(|_, win, cx| win.close_dialog(cx)),
                    )
                    .child(
                        prompt_button("exit-now", "直接退出", BUTTON, cx)
                            .on_click(cx.listener(|s, _, win, cx| s.choose(Exit, win, cx))),
                    )
                    .child(
                        prompt_button("hide-to-tray", MINIMIZE, PRIMARY, cx)
                            .on_click(cx.listener(|s, _, win, cx| s.choose(Tray, win, cx))),
                    ),
            )
    }
}
