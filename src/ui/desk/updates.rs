use super::*;
use crate::update::{self, Release};

pub(super) struct Updates {
    auto: bool,
    busy: bool,
    last: Option<Instant>,
    release: Option<Release>,
    ready: bool,
    status: String,
}
impl Updates {
    pub(super) fn new() -> Self {
        update::cleanup();
        Self {
            auto: settings::automatic_updates(update::installed()),
            busy: false,
            last: None,
            release: None,
            ready: false,
            status: format!("从 {} 获取正式版", update::source()),
        }
    }
}
impl Desk {
    pub(super) fn poll_update(&mut self, cx: &mut Context<Self>) {
        if self.updates.auto
            && !self.updates.busy
            && !self.updates.ready
            && self
                .updates
                .last
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(86400))
        {
            self.check_update(cx);
        }
    }
    fn check_update(&mut self, cx: &mut Context<Self>) {
        if self.updates.busy {
            return;
        }
        self.updates.last = Some(Instant::now());
        self.updates.busy = true;
        self.updates.ready = false;
        self.updates.release = None;
        self.updates.status = "正在检查更新…".into();
        let task = cx.background_executor().spawn(async { update::check() });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |s, cx| {
                s.updates.busy = false;
                match result {
                    Ok(Some(r)) => {
                        s.updates.status = format!("发现新版本 {}", r.version);
                        s.updates.release = Some(r);
                        if s.updates.auto {
                            s.download_update(cx);
                        }
                    }
                    Ok(None) => s.updates.status = "没有可用的新版本".into(),
                    Err(e) => s.updates.status = e,
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn download_update(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.updates.release.clone() else {
            return;
        };
        self.updates.busy = true;
        self.updates.status = format!("正在下载并校验 {}…", r.version);
        let task = cx
            .background_executor()
            .spawn(async move { update::download(&r) });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |s, cx| {
                s.updates.busy = false;
                s.updates.ready = result.is_ok();
                match result {
                    Ok(()) => {
                        s.updates.status = if cfg!(target_os = "macos") {
                            "校验通过，打开磁盘映像后将 4dm 拖到原位置替换"
                        } else {
                            "校验通过，退出后安装"
                        }
                        .into();
                        s.notify("新版已就绪，打开设置即可安装");
                    }
                    Err(e) => s.updates.status = e,
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn update_action(&mut self, cx: &mut Context<Self>) {
        if self.updates.busy {
            return;
        }
        let Some(r) = self.updates.release.clone() else {
            return self.check_update(cx);
        };
        if !self.updates.ready {
            return self.download_update(cx);
        }
        if self.call.is_some() || self.busy {
            self.updates.status = "请结束通话并等待操作完成".into();
        } else {
            // Re-check the file immediately before launch. No network access.
            match update::launch(&r) {
                Ok(()) => cx.quit(),
                Err(e) => {
                    self.updates.status = e;
                    self.updates.ready = false;
                }
            }
        }
        cx.notify();
    }
    pub(super) fn update_panel(&self, cx: &mut Context<Self>) -> Div {
        let state = &self.updates;
        let label = if state.busy {
            "请稍候".to_string()
        } else if state.ready {
            let version = &state.release.as_ref().unwrap().version;
            if cfg!(target_os = "macos") {
                format!("退出并打开 {version} 安装包")
            } else {
                format!("退出并安装 {version}")
            }
        } else if state.release.is_some() {
            "下载更新".into()
        } else {
            "检查更新".into()
        };
        col()
            .gap(px(6.))
            .child(
                row()
                    .gap(px(8.))
                    .child(
                        chip(
                            "auto-update",
                            if state.auto { "check" } else { "minus" },
                            if state.auto {
                                "自动下载 · 开"
                            } else {
                                "自动下载 · 关"
                            },
                        )
                        .on_click(cx.listener(|s, _, _, cx| {
                            let on = !s.updates.auto;
                            if settings::save_updates(on).is_ok() {
                                s.updates.auto = on;
                                if on && !s.updates.busy && !s.updates.ready {
                                    s.check_update(cx);
                                }
                            } else {
                                s.updates.status = "保存更新偏好失败".into();
                            }
                            cx.notify();
                        })),
                    )
                    .child(fill())
                    .child(
                        chip("get-update", "refresh-cw", &label)
                            .on_click(cx.listener(|s, _, _, cx| s.update_action(cx))),
                    ),
            )
            .child(text(
                format!("v{}   ·   {}", env!("CARGO_PKG_VERSION"), state.status),
                12.,
                SOFT,
            ))
    }
}
