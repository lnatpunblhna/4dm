use super::*;
use std::collections::BTreeMap;

struct Results {
    thread: Option<Id>,
    collection: Option<Collection>,
    query: String,
    pages: Vec<Id>,
    anchor: Id,
}

#[derive(Default)]
pub(super) struct History {
    pub enabled: bool,
    pub query: String,
    pub collection: Option<Collection>,
    pub focus: Option<Id>,
    pub thread: Option<Id>,
    pub from_inbox: bool,
    pub unread_hit: Option<Id>,
    results: Option<Results>,
    pub resume: Option<Id>,
    pub reply: Option<V>,
    pub follow: bool,
    drafts: BTreeMap<(Id, Id, Option<Id>), String>,
}

impl History {
    pub fn clear_session(&mut self) {
        *self = Self {
            enabled: self.enabled,
            ..Default::default()
        };
    }

    pub fn filtered(&self) -> bool {
        self.collection.is_some() || !self.query.is_empty()
    }

    pub fn request(&self, data: &Data, pages: &[Id], at_bottom: bool) -> V {
        let mut req = Data::conversation(data.server, data.target, "messages");
        if let Some(cursor) = self.before(pages, &data.messages, at_bottom) {
            req["before"] = json!(cursor);
        }
        if let Some(filter) = self.collection {
            req["filter"] = json!(filter.key());
        }
        if !self.query.is_empty() {
            req["query"] = json!(self.query);
        }
        if let Some(mid) = self.thread {
            req["thread"] = json!(mid);
        }
        if let Some(mid) = self.focus {
            req["around"] = json!(mid);
        }
        req
    }

    pub fn is_live(&self, pages: &[Id]) -> bool {
        !self.filtered() && self.thread.is_none() && self.focus.is_none() && pages.is_empty()
    }

    pub fn before(&self, pages: &[Id], messages: &[V], at_bottom: bool) -> Option<Id> {
        // Keep a full page stable while the reader scrolls up. New arrivals
        // still update the badges, and edits and deletes stay visible.
        if !at_bottom && !self.follow && self.is_live(pages) && messages.len() == 100 {
            return id(messages.last()?).checked_add(1);
        }
        pages.last().copied()
    }

    pub fn reset_view(&mut self) {
        self.thread = None;
        self.from_inbox = false;
        self.unread_hit = None;
        self.query.clear();
        self.collection = None;
        self.results = None;
        self.resume = None;
        self.focus = None;
        self.reply = None;
    }

    pub fn has_draft(&self, server: Id, target: Id, thread: Option<Id>) -> bool {
        self.drafts.contains_key(&(server, target, thread))
    }

    fn store_draft(&mut self, data: &Data, raw: String) {
        if data.target == 0 {
            return;
        }
        let key = (data.server, data.target, self.thread);
        if raw.trim().is_empty() {
            self.drafts.remove(&key);
        } else {
            self.drafts.insert(key, raw);
        }
    }

    pub fn take_draft(&mut self, data: &Data) -> String {
        self.drafts
            .remove(&(data.server, data.target, self.thread))
            .unwrap_or_default()
    }

    pub fn reconcile(&mut self, data: &Data) {
        self.drafts.retain(|&(server, target, _), _| {
            if server == 0 {
                find(&data.friends, target)["status"] == "friend"
            } else {
                !find(&data.servers, server).is_null()
                    && (server != data.server || !find(&data.channels, target).is_null())
            }
        });
        if let Some(parent) = &mut self.reply {
            let fresh = find(&data.messages, id(parent));
            if !fresh.is_null() {
                *parent = fresh.clone();
            }
        }
    }
}
pub(super) fn unread(v: &V) -> Id {
    v["unread"].as_i64().unwrap_or(0).max(0)
}
pub(super) fn unread_badge(n: Id) -> Div {
    let label = if n > 99 {
        "99+".to_owned()
    } else {
        n.to_string()
    };
    row()
        .min_w(px(20.))
        .h(px(20.))
        .px(px(5.))
        .justify_center()
        .rounded_full()
        .flex_shrink_0()
        .bg(rgb(0xe55166))
        .child(bold(label, 11., WHITE))
}

fn preview(m: &V) -> String {
    let text = if st(m, "text").is_empty() {
        st(m, "filename")
    } else {
        st(m, "text")
    };
    text.lines()
        .next()
        .unwrap_or_default()
        .chars()
        .take(160)
        .collect()
}

impl Desk {
    pub(super) fn shortcut(
        &mut self,
        event: &KeyDownEvent,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = &event.keystroke;
        let m = key.modifiers;
        if event.is_held
            || event.prefer_character_input
            || m.alt
            || m.platform
            || self.page != Page::Home
        {
            return;
        }
        if m.control
            && !m.shift
            && matches!(key.key.as_str(), "up" | "down")
            && matches!(
                self.modal,
                Some(Dialog::Settings | Dialog::Sound | Dialog::Device(_))
            )
            && !self.busy
        {
            self.preferences(self.section.adjacent(key.key == "down"), win, cx);
        } else if !m.control && !m.shift && key.key == "escape" && !self.busy {
            if matches!(self.modal, Some(Dialog::Device(_))) {
                self.modal = Some(Dialog::Sound);
                self.error.clear();
            } else if self.modal.take().is_some() {
                self.error.clear();
            } else if self.history.reply.take().is_some() {
                focus(&self.draft, win, cx);
            } else if self.history.results.is_some() {
                self.back_to_results(win, cx);
            } else if self.history.from_inbox {
                self.open_inbox(None, win, cx);
            } else if !self.history.is_live(&self.pages) {
                self.browse(String::new(), None, win, cx);
            } else {
                return;
            }
        } else if m.control
            && !m.shift
            && matches!(key.key.as_str(), "i" | "k")
            && self.modal.is_none()
            && self.inbox.enabled
            && !self.busy
            && !self.call.as_ref().is_some_and(|c| c.expanded)
        {
            self.open_inbox(Some(usize::from(key.key == "i")), win, cx);
        } else if m.control
            && !m.shift
            && key.key == "f"
            && self.modal.is_none()
            && self.history.enabled
            && self.data.target > 0
            && !self.busy
        {
            if self.in_call() {
                if self.call.as_ref().is_some_and(|c| c.expanded) {
                    return;
                }
                self.show_chat = true;
            }
            self.open(Dialog::Search, win, cx);
        } else if m.control
            && m.shift
            && self.modal.is_none()
            && let Some(c) = &self.call
            && c.live.ready
        {
            match key.key.as_str() {
                "m" => c.send(Command::Mic(!c.live.mic)),
                "d" => c.send(Command::Deaf(!c.live.deaf)),
                _ => return,
            }
        } else {
            return;
        }
        win.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }

    pub(super) fn at_bottom(&self) -> bool {
        self.scroll.offset().y + self.scroll.max_offset().y <= px(12.)
    }
    pub(super) fn read_through(&self, win: &Window) -> Option<Id> {
        if !self.history.enabled
            || !win.is_window_active()
            || self.modal.is_some()
            || !self.history.is_live(&self.pages)
            || unread(self.data.channel()) == 0
            || !self.at_bottom()
            || (self.in_call()
                && (!self.show_chat || self.call.as_ref().is_some_and(|c| c.expanded)))
        {
            return None;
        }
        self.data.messages.last().map(id)
    }

    pub(super) fn save_draft(&mut self, cx: &App) {
        self.history
            .store_draft(&self.data, self.draft.read(cx).value().to_string());
    }

    pub(super) fn restore_draft(&mut self, win: &mut Window, cx: &mut Context<Self>) {
        let raw = self.history.take_draft(&self.data);
        self.draft.update(cx, |v, cx| v.set_value(raw, win, cx));
    }

    fn switch_thread(&mut self, thread: Option<Id>, win: &mut Window, cx: &mut Context<Self>) {
        if self.history.thread == thread {
            return;
        }
        self.save_draft(cx);
        self.history.thread = thread;
        self.history.reply = None;
        self.file = None;
        self.restore_draft(win, cx);
    }

    fn locate(&mut self, mid: Id, win: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if self.history.filtered() || self.history.thread.is_some() || !self.pages.is_empty() {
            self.history.results = Some(Results {
                thread: self.history.thread,
                collection: self.history.collection.take(),
                query: std::mem::take(&mut self.history.query),
                pages: std::mem::take(&mut self.pages),
                anchor: mid,
            });
        }
        self.switch_thread(None, win, cx);
        self.history.focus = Some(mid);
        self.refresh_view(cx);
    }

    fn back_to_results(&mut self, win: &mut Window, cx: &mut Context<Self>) {
        if !self.busy
            && let Some(previous) = self.history.results.take()
        {
            self.switch_thread(previous.thread, win, cx);
            self.history.collection = previous.collection;
            self.history.query = previous.query;
            self.pages = previous.pages;
            self.history.focus = None;
            self.history.resume = Some(previous.anchor);
            self.refresh_view(cx);
        }
    }

    pub(super) fn browse(
        &mut self,
        query: String,
        collection: Option<Collection>,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        self.switch_thread(None, win, cx);
        self.history.from_inbox = false;
        self.history.collection = collection;
        self.history.query = query;
        self.history.focus = None;
        self.history.results = None;
        self.history.resume = None;
        self.pages.clear();
        self.refresh_view(cx);
    }

    pub(super) fn open_thread(&mut self, mid: Id, win: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let from_inbox = self.history.from_inbox;
        self.save_draft(cx);
        self.history.reset_view();
        self.history.from_inbox = from_inbox;
        self.history.thread = Some(mid);
        self.file = None;
        self.restore_draft(win, cx);
        self.pages.clear();
        self.refresh_view(cx);
        focus(&self.draft, win, cx);
    }

    fn refresh_view(&mut self, cx: &mut Context<Self>) {
        self.modal = None;
        self.error.clear();
        self.history.follow = true;
        self.data.messages.clear();
        self.rev += 1;
        self.sync(cx);
        cx.notify();
    }

    fn reply_to(&mut self, mid: Id, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.modal = None;
        let parent = find(&self.data.messages, mid);
        if parent.is_null() {
            self.notify("消息已被删除");
        } else {
            if self.at_bottom() {
                self.scroll.scroll_to_bottom();
            }
            self.history.reply = Some(parent.clone());
            focus(&self.draft, w, cx);
        }
        cx.notify();
    }

    pub(super) fn message_actions(&self, mid: Id, cx: &mut Context<Self>) -> Div {
        let index = mid as usize;
        let mut buttons = row().gap(px(2.)).flex_shrink_0();
        if self.history.enabled && !self.in_call() {
            if self.history.filtered() {
                buttons = buttons.child(
                    tool(("locate", index), "locate", "查看上下文")
                        .on_click(cx.listener(move |s, _, win, cx| s.locate(mid, win, cx))),
                );
            } else if self.data.can(perm::SEND) {
                buttons = buttons.child(
                    tool(("reply", index), "reply", "引用回复")
                        .on_click(cx.listener(move |s, _, w, cx| s.reply_to(mid, w, cx))),
                );
            }
        }
        buttons = buttons.child(
            tool(("copy-message", index), "copy", "复制文字或文件名")
                .on_click(cx.listener(move |s, _, _, cx| s.copy_message(mid, cx))),
        );
        col()
            .opacity(0.32)
            .group_hover("message-row", |s| s.opacity(1.))
            .child(
                buttons.child(
                    tool(("options", index), "ellipsis", "消息操作").on_click(
                        cx.listener(move |s, _, w, cx| s.open(Dialog::Message(mid), w, cx)),
                    ),
                ),
            )
    }

    fn copy_message(&mut self, mid: Id, cx: &mut Context<Self>) {
        let m = find(&self.data.messages, mid);
        if m.is_null() {
            self.notify("消息已被删除");
            cx.notify();
            return;
        }
        let content = if st(m, "text").is_empty() {
            st(m, "filename")
        } else {
            st(m, "text")
        };
        cx.write_to_clipboard(ClipboardItem::new_string(content));
        self.notify("已复制到剪贴板");
        cx.notify();
    }

    pub(super) fn message_menu(&self, mid: Id, cx: &mut Context<Self>) -> Div {
        let m = find(&self.data.messages, mid);
        if m.is_null() {
            return col().child(text("这条消息已被删除", 14., SOFT));
        }
        let own = m["sender"] == id(&self.user);
        let mut menu = col().gap(px(9.)).child(
            text(format!("{}  ·  {}", st(m, "name"), preview(m)), 14., LIGHT)
                .truncate()
                .mb(px(9.)),
        );
        if self.collections {
            menu = menu.child(self.quick_actions(m, cx));
        }
        if self.threads && self.history.thread != Some(mid) {
            menu = menu.child(
                chip("thread", "messages-square", "展开讨论串")
                    .on_click(cx.listener(move |s, _, w, cx| s.open_thread(mid, w, cx))),
            );
        }
        if self.history.enabled && self.data.can(perm::SEND) {
            menu = menu.child(
                chip("reply-now", "reply", "引用回复")
                    .on_click(cx.listener(move |s, _, w, cx| s.reply_to(mid, w, cx))),
            );
            if self.history.filtered() {
                menu = menu.child(
                    chip("locate-now", "locate", "查看上下文")
                        .on_click(cx.listener(move |s, _, win, cx| s.locate(mid, win, cx))),
                );
            }
            if own {
                menu = menu
                    .child(chip("edit-now", "pencil", "编辑消息").on_click(
                        cx.listener(move |s, _, w, cx| s.open(Dialog::Edit(mid), w, cx)),
                    ));
            }
        }
        menu = menu.child(
            chip(
                "copy-text",
                "copy",
                if st(m, "text").is_empty() {
                    "复制文件名"
                } else {
                    "复制文字"
                },
            )
            .on_click(cx.listener(move |s, _, _, cx| {
                s.modal = None;
                s.copy_message(mid, cx);
            })),
        );
        if own || self.data.can(perm::MODERATE) {
            menu = menu.child(
                chip("delete-now", "trash", "删除消息")
                    .bg(rgb(0x482a33))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.open(Dialog::Confirm("delete_message", mid), w, cx)
                    })),
            );
        }
        menu
    }
    pub(super) fn reply_bar(&self, parent: &V, cx: &mut Context<Self>) -> Div {
        row()
            .mx(px(20.))
            .mt(px(8.))
            .px(px(12.))
            .h(px(39.))
            .rounded(px(9.))
            .gap(px(9.))
            .bg(rgb(0x1b332e))
            .flex_shrink_0()
            .child(icon("reply", 16., MINT))
            .child(
                bold(format!("回复 {}", st(parent, "name")), 13., MINT)
                    .max_w(px(120.))
                    .truncate(),
            )
            .child(text(preview(parent), 13., LIGHT).flex_1().truncate())
            .child(
                tool("cancel-reply", "x", "取消回复").on_click(cx.listener(|s, _, w, cx| {
                    s.history.reply = None;
                    focus(&s.draft, w, cx);
                    cx.notify();
                })),
            )
    }
    pub(super) fn quotation(&self, quote: &V, cx: &mut Context<Self>) -> Div {
        let mid = id(quote);
        let base = row()
            .min_w_0()
            .border_l_2()
            .border_color(rgb(0x4a8c7c))
            .pl(px(9.))
            .gap(px(7.));
        if mid == 0 {
            return base.child(text("原消息已删除", 13., SOFT));
        }
        base.child(
            bold(st(quote, "name"), 13., MINT)
                .max_w(px(100.))
                .truncate(),
        )
        .child(text(preview(quote), 13., SOFT).truncate().flex_1())
        .cursor_pointer()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |s, _, win, cx| s.locate(mid, win, cx)),
        )
    }
    pub(super) fn history_banner(&self, cx: &mut Context<Self>) -> Div {
        let search = !self.history.query.is_empty();
        let caption = if let Some(root) = self.history.thread {
            let first = find(&self.data.messages, root);
            if first.is_null() {
                "讨论串 · 发送将回复首条消息".into()
            } else {
                format!(
                    "讨论串 · 回复 {}  「{}」",
                    st(first, "name"),
                    preview(first)
                )
            }
        } else if let Some(filter) = self.history.collection {
            if search {
                format!("{} ·「{}」", filter.label(), self.history.query)
            } else {
                filter.label().to_owned()
            }
        } else if search {
            format!("搜索「{}」", self.history.query)
        } else if !self.syncing
            && self
                .history
                .focus
                .is_some_and(|n| find(&self.data.messages, n).is_null())
        {
            "原消息已删除".into()
        } else if self.history.from_inbox {
            "收件箱 · 消息上下文".into()
        } else {
            "正在查看历史消息".into()
        };
        row()
            .bg(rgb(0x1b332e))
            .h(px(44.))
            .px(px(16.))
            .gap(px(9.))
            .flex_shrink_0()
            .when(
                self.history.from_inbox && self.history.results.is_none(),
                |bar| {
                    bar.child(
                        tool("back-inbox", "inbox", "返回收件箱  Esc")
                            .on_click(cx.listener(|s, _, w, cx| s.open_inbox(None, w, cx))),
                    )
                },
            )
            .when(self.history.results.is_some(), |bar| {
                bar.child(
                    tool("back-results", "arrow-left", "返回结果  Esc")
                        .on_click(cx.listener(|s, _, win, cx| s.back_to_results(win, cx))),
                )
            })
            .child(icon(
                self.history
                    .collection
                    .map(Collection::icon)
                    .unwrap_or(if search {
                        "search"
                    } else if self.history.thread.is_some() {
                        "messages-square"
                    } else {
                        "locate"
                    }),
                16.,
                MINT,
            ))
            .child(bold(caption, 13., MINT).flex_1().truncate())
            .when(
                self.history.from_inbox
                    && self.history.focus.is_some_and(|mid| {
                        self.history.unread_hit == Some(mid)
                            && !find(&self.data.messages, mid).is_null()
                    })
                    && !self.in_call()
                    && unread(self.data.channel()) > 0,
                |bar| {
                    let mid = self.history.focus.unwrap();
                    bar.child(
                        button("read-through")
                            .h(px(30.))
                            .px(px(9.))
                            .bg(rgb(0x285446))
                            .child(icon("check", 15., MINT))
                            .child(text("读到这里", 13., WHITE))
                            .tooltip(|w, c| {
                                component::tooltip::Tooltip::new(
                                    "将此对话中高亮消息及之前的消息标为已读",
                                )
                                .build(w, c)
                            })
                            .on_click(cx.listener(move |s, _, _, cx| {
                                let mut req =
                                    Data::conversation(s.data.server, s.data.target, "mark_read");
                                req["id"] = json!(mid);
                                s.run(req, cx);
                            })),
                    )
                },
            )
            .child(
                button("exit-history")
                    .h(px(30.))
                    .px(px(6.))
                    .child(text("回到最新", 13., WHITE))
                    .child(icon("x", 14., LIGHT))
                    .on_click(cx.listener(|s, _, win, cx| s.browse(String::new(), None, win, cx))),
            )
    }
    pub(super) fn jump_to_latest(&self, count: Id, cx: &mut Context<Self>) -> Div {
        let label = if count > 0 {
            format!("{count} 条未读消息")
        } else {
            "回到最新".into()
        };
        row().justify_center().py(px(5.)).child(
            chip("new-messages", "arrow-down", &label)
                .bg(rgb(0x225043))
                .on_click(cx.listener(|s, _, win, cx| s.browse(String::new(), None, win, cx))),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Collection, Data, History, json, preview};

    #[test]
    fn filtered_history_keeps_search_and_cursor_but_never_marks_read() {
        let data = Data {
            server: 3,
            target: 7,
            ..Default::default()
        };
        let mut history = History {
            collection: Some(Collection::Saved),
            query: "片单".into(),
            ..Default::default()
        };
        assert_eq!(
            history.request(&data, &[88], false),
            json!({"op":"messages","channel":7,"query":"片单","filter":"saved","before":88})
        );
        history.query.clear();
        assert!(!history.is_live(&[]));
        history.reset_view();
        assert!(history.is_live(&[]));
        assert_eq!(
            history.request(&data, &[], true),
            json!({"op":"messages","channel":7})
        );
    }

    #[test]
    fn threads_page_without_advancing_reads_and_reset_on_navigation() {
        let data = Data {
            server: 1,
            target: 5,
            ..Default::default()
        };
        let mut history = History {
            thread: Some(84),
            from_inbox: true,
            ..Default::default()
        };
        assert!(!history.is_live(&[]));
        assert_eq!(
            history.request(&data, &[330], true),
            json!({"op":"messages","channel":5,"thread":84,"before":330})
        );
        history.reset_view();
        assert!(history.is_live(&[]));
        assert!(!history.from_inbox);
        assert_eq!(
            history.request(&data, &[], true),
            json!({"op":"messages","channel":5})
        );
    }

    #[test]
    fn drafts_are_scoped_and_dropped_when_access_is_lost() {
        let mut history = History::default();
        for key in [(0, 7), (0, 8), (1, 7), (1, 8), (2, 9), (3, 10)] {
            history
                .drafts
                .insert((key.0, key.1, None), format!("{key:?}"));
        }
        let data = Data {
            server: 1,
            servers: vec![json!({"id":1}), json!({"id":2})],
            channels: vec![json!({"id":7})],
            friends: vec![
                json!({"id":7,"status":"friend"}),
                json!({"id":8,"status":"incoming"}),
            ],
            ..Default::default()
        };
        history.reconcile(&data);
        assert_eq!(history.drafts.len(), 3);
        assert_eq!(history.drafts[&(0, 7, None)], "(0, 7)");
        assert_eq!(history.drafts[&(1, 7, None)], "(1, 7)");
        assert_eq!(history.drafts[&(2, 9, None)], "(2, 9)");
    }

    #[test]
    fn thread_drafts_never_replace_the_conversation_draft() {
        let mut history = History::default();
        let mut data = Data {
            server: 1,
            target: 7,
            servers: vec![json!({"id":1})],
            channels: vec![json!({"id":7})],
            ..Default::default()
        };
        history.store_draft(&data, "频道".into());
        history.thread = Some(42);
        assert_eq!(history.take_draft(&data), "");
        history.store_draft(&data, "讨论串 A".into());
        history.thread = Some(43);
        history.store_draft(&data, "讨论串 B".into());
        history.reconcile(&data);
        history.reset_view();
        assert_eq!(history.take_draft(&data), "频道");
        history.thread = Some(42);
        assert_eq!(history.take_draft(&data), "讨论串 A");
        assert_eq!(history.take_draft(&data), "");
        data.channels.clear();
        history.reconcile(&data);
        assert!(history.drafts.is_empty());
    }

    #[test]
    fn scrolling_pins_only_the_latest_full_page() {
        let mut history = History::default();
        let messages: Vec<_> = (1..=100).map(|n| json!({"id": n * 2})).collect();
        assert_eq!(history.before(&[], &messages, false), Some(201));
        assert_eq!(history.before(&[], &messages, true), None);
        assert_eq!(history.before(&[83], &messages, false), Some(83));
        history.query = "测试".into();
        assert_eq!(history.before(&[], &messages, false), None);
        history.reset_view();
        history.focus = Some(88);
        assert!(!history.is_live(&[]));
        assert_eq!(history.before(&[], &messages, false), None);
    }

    #[test]
    fn reply_preview_tracks_edits_and_limits_unicode_by_character() {
        let mut history = History {
            reply: Some(json!({"id":5,"filename":"demo.txt"})),
            ..Default::default()
        };
        assert_eq!(preview(history.reply.as_ref().unwrap()), "demo.txt");
        history.reconcile(&Data {
            messages: vec![json!({"id":5,"text":"桃".repeat(200)})],
            ..Default::default()
        });
        assert_eq!(preview(history.reply.as_ref().unwrap()), "桃".repeat(160));
        history.reset_view();
        assert!(history.reply.is_none());
    }
}
