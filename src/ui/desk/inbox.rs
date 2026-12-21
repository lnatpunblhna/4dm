use super::*;

const TABS: [(&str, &str, &str); 6] = [
    ("all", "全部", "messages-square"),
    ("unread", "未读", "inbox"),
    ("replies", "回复我的", "reply"),
    ("saved", "收藏", "bookmark"),
    ("files", "文件", "folder-open"),
    ("pinned", "置顶", "pin"),
];

#[derive(Default)]
pub(super) struct Inbox {
    pub enabled: bool,
    tab: usize,
    query: String,
    pages: Vec<Id>,
    items: Vec<V>,
    more: bool,
    scroll: ScrollHandle,
}

impl Inbox {
    pub(super) fn scene(&self) -> (usize, motion::Scene) {
        use motion::{Art, Scene};
        let (title, caption, color, art) = [
            (
                "全部消息",
                "跨社区查找频道消息与私信。",
                0x464788,
                Art::Orbit,
            ),
            ("未读消息", "从上次读到的位置继续。", 0x255393, Art::Wave),
            ("回复我的", "回到有人回应你的对话。", 0x087066, Art::Network),
            ("我的收藏", "重温你标记过的消息。", 0x983762, Art::Bloom),
            (
                "共享文件",
                "按文件名、社区或发送者查找。",
                0x905228,
                Art::Layers,
            ),
            ("置顶消息", "查看频道里置顶的内容。", 0x64419d, Art::Orbit),
        ][self.tab];
        (
            self.tab,
            Scene::new(title, caption, TABS[self.tab].2, color, art),
        )
    }

    fn request(&self) -> V {
        let mut req = json!({"op":"inbox","filter":TABS[self.tab].0,"query":self.query});
        if let Some(cursor) = self.pages.last() {
            req["before"] = json!(cursor);
        }
        req
    }

    pub fn reset(&mut self) {
        *self = Self {
            enabled: self.enabled,
            ..Default::default()
        };
    }

    pub fn install(&mut self, page: V) {
        self.more = page["more"] == true;
        self.items = list(page);
        self.scroll.scroll_to_top_of_item(0);
    }

    // Only refresh an open, unfiltered first page when badges change.
    // Keep search results and older pages stable while the reader scans them.
    pub fn needs_refresh(&self, old: &Data, new: &Data) -> bool {
        let badges = |data: &Data| {
            data.servers
                .iter()
                .chain(&data.friends)
                .map(|item| (id(item), unread(item)))
                .collect::<Vec<_>>()
        };
        self.tab <= 1
            && self.pages.is_empty()
            && self.query.is_empty()
            && badges(old) != badges(new)
    }

    pub fn reconcile(&mut self, data: &Data) {
        self.items.retain(|item| {
            let Some((server, target)) = destination(item) else {
                return false;
            };
            if server == 0 {
                find(&data.friends, target)["status"] == "friend"
            } else {
                !find(&data.servers, server).is_null()
                    && (server != data.server || !find(&data.channels, target).is_null())
            }
        });
    }
}

fn destination(item: &V) -> Option<(Id, Id)> {
    let server = item["server"].as_i64()?;
    let target = item["target"].as_i64()?;
    (server >= 0 && target > 0 && id(item) > 0).then_some((server, target))
}

impl Desk {
    pub(super) fn open_inbox(
        &mut self,
        tab: Option<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || !self.inbox.enabled {
            return;
        }
        if let Some(tab) = tab {
            self.inbox.reset();
            self.inbox.tab = tab;
        }
        self.modal = Some(Dialog::Inbox);
        let query = self.inbox.query.clone();
        self.arg
            .update(cx, |input, cx| input.set_value(query, w, cx));
        focus(&self.arg, w, cx);
        self.fetch_inbox(cx);
    }

    pub(super) fn fetch_inbox(&mut self, cx: &mut Context<Self>) {
        self.inbox.items.clear();
        self.inbox.more = false;
        self.run(self.inbox.request(), cx);
        cx.notify();
    }

    pub(super) fn search_inbox(&mut self, tab: Option<usize>, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let query = value(&self.arg, cx);
        if query.chars().count() > 128 {
            self.error = "搜索内容最长 128 个字符".into();
            cx.notify();
            return;
        }
        self.inbox.query = query;
        if let Some(tab) = tab {
            self.inbox.tab = tab;
        }
        self.inbox.pages.clear();
        self.fetch_inbox(cx);
    }

    fn open_hit(&mut self, mid: Id, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let hit = find(&self.inbox.items, mid);
        if let Some((server, target)) = destination(hit) {
            let unread = hit["unread"] == true;
            self.inbox.items.clear();
            self.select_at(server, target, Some(mid), w, cx);
            self.history.unread_hit = unread.then_some(mid);
            if self.in_call() {
                self.show_chat = true;
            }
        }
    }

    pub(super) fn inbox_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        button("open-inbox")
            .size(px(45.))
            .rounded(px(14.))
            .bg(rgb(BUTTON))
            .child(icon("inbox", 22., WHITE))
            .when(self.modal.is_none(), |b| {
                b.tooltip(|w, c| {
                    component::tooltip::Tooltip::new("收件箱  Ctrl+I    全局搜索  Ctrl+K")
                        .build(w, c)
                })
            })
            .on_click(cx.listener(|s, _, w, cx| s.open_inbox(Some(1), w, cx)))
    }

    pub(super) fn inbox_panel(&self, cx: &mut Context<Self>) -> Div {
        let inbox = &self.inbox;
        let pending: Id = self
            .data
            .servers
            .iter()
            .chain(&self.data.friends)
            .map(unread)
            .sum();
        const TAB_WIDTH: f32 = 100.;
        const GAP: f32 = 6.;
        let mut tabs = row().relative().gap(px(GAP)).child(
            div()
                .absolute()
                .left(px(self.motion.row * (TAB_WIDTH + GAP)))
                .w(px(TAB_WIDTH))
                .h(px(34.))
                .rounded(px(9.))
                .bg(rgb(SELECTED)),
        );
        for (i, &(_, label, glyph)) in TABS.iter().enumerate() {
            let active = i == inbox.tab;
            let color = if active { ACCENT } else { LIGHT };
            tabs = tabs.child(
                quiet_button(("tab", i))
                    .w(px(TAB_WIDTH))
                    .h(px(34.))
                    .child(icon(glyph, 16., color))
                    .child(bold(label, 13., color))
                    .when(i == 1 && pending > 0, |b| b.child(unread_badge(pending)))
                    .on_click(cx.listener(move |s, _, _, cx| s.search_inbox(Some(i), cx))),
            );
        }
        tabs = tabs.child(fill()).child(
            tool("refresh-hits", "refresh-cw", "刷新收件箱")
                .on_click(cx.listener(|s, _, _, cx| s.search_inbox(None, cx))),
        );
        let mut hits = col()
            .id("hits")
            .h(px(258.))
            .overflow_y_scroll()
            .track_scroll(&inbox.scroll)
            .rounded(px(12.))
            .bg(rgb(BG))
            .p(px(6.))
            .gap(px(3.));
        if inbox.items.is_empty() {
            let caption = if self.busy {
                "正在加载…"
            } else if !self.error.is_empty() {
                "暂时无法显示结果"
            } else if !inbox.query.is_empty() {
                "没有匹配的消息，试试其他关键词或分类"
            } else {
                [
                    "还没有消息",
                    "已读完所有消息",
                    "还没有人回复你",
                    "在消息菜单中收藏，稍后在这里查看",
                    "还没有共享文件",
                    "还没有置顶消息",
                ][inbox.tab]
            };
            hits = hits
                .justify_center()
                .items_center()
                .gap(px(12.))
                .child(icon(TABS[inbox.tab].2, 32., MINT))
                .child(text(caption, 14., LIGHT));
        }
        for item in &inbox.items {
            let mid = id(item);
            let sender = item["sender"].as_i64().unwrap_or_default();
            let source = if item["server"] == 0 {
                format!("私信 · {}", st(item, "source"))
            } else {
                format!("{}   /   # {}", st(item, "community"), st(item, "source"))
            };
            let time = jiff::Timestamp::from_second(item["time"].as_i64().unwrap_or_default())
                .map(|x| {
                    x.to_zoned(jiff::tz::TimeZone::system())
                        .strftime("%m-%d %H:%M")
                        .to_string()
                })
                .unwrap_or_default();
            let mut summary = st(item, "text").replace(['\r', '\n'], " ");
            if item["filename"].is_string() {
                summary = format!("{}   {}", st(item, "filename"), summary);
            }
            let unread = item["unread"] == true;
            let details = col()
                .flex_1()
                .min_w_0()
                .gap(px(5.))
                .child(
                    row()
                        .gap(px(10.))
                        .child(
                            bold(
                                st(item, "name"),
                                14.,
                                COLORS[(sender.saturating_sub(1) as usize) % 4],
                            )
                            .max_w(px(154.))
                            .truncate(),
                        )
                        .child(text(source, 12., SOFT).truncate().flex_1())
                        .child(text(time, 11., SOFT).flex_shrink_0()),
                )
                .child(
                    row()
                        .gap(px(7.))
                        .when(item["filename"].is_string(), |r| {
                            r.child(icon("paperclip", 15., MINT))
                        })
                        .child(
                            text(summary, 14., if unread { WHITE } else { LIGHT })
                                .truncate()
                                .flex_1(),
                        ),
                );
            hits = hits.child(
                row()
                    .id(("hit", mid as usize))
                    .h(px(75.))
                    .flex_shrink_0()
                    .rounded(px(9.))
                    .gap(px(12.))
                    .pr(px(12.))
                    .pl(px(6.))
                    .cursor_pointer()
                    .hover(|b| b.bg(rgb(BUTTON)))
                    .child(
                        div()
                            .size(px(7.))
                            .rounded_full()
                            .when(unread, |b| b.bg(rgb(MINT))),
                    )
                    .child(self.avatar(sender, 37.))
                    .child(details)
                    .child(icon("arrow-right", 16., SOFT))
                    .on_click(cx.listener(move |s, _, w, cx| s.open_hit(mid, w, cx))),
            );
        }
        let mut footer = row()
            .gap(px(8.))
            .child(text(
                format!(
                    "第 {} 页   ·   {} 条结果   ·   点击查看上下文，Esc 返回",
                    inbox.pages.len() + 1,
                    inbox.items.len()
                ),
                12.,
                SOFT,
            ))
            .child(fill());
        if !inbox.pages.is_empty() {
            footer = footer.child(
                chip("prev-hits", "arrow-left", "上一页").on_click(cx.listener(|s, _, _, cx| {
                    if !s.busy {
                        s.inbox.pages.pop();
                        s.fetch_inbox(cx);
                    }
                })),
            );
        }
        if inbox.more
            && let Some(last) = inbox.items.last().map(id)
        {
            footer = footer.child(chip("next-hits", "arrow-right", "下一页").on_click(
                cx.listener(move |s, _, _, cx| {
                    if !s.busy {
                        s.inbox.pages.push(last);
                        s.fetch_inbox(cx);
                    }
                }),
            ));
        }
        col()
            .gap(px(12.))
            .child(self.motion.hero(inbox.scene().1, "跨社区搜索", true))
            .child(
                row()
                    .gap(px(10.))
                    .child(fill().child(field(&self.arg, "search", false)))
                    .child(
                        solid("find-hits", "搜索", "search")
                            .h(px(48.))
                            .on_click(cx.listener(|s, _, _, cx| s.search_inbox(None, cx))),
                    ),
            )
            .child(tabs)
            .child(hits)
            .child(footer.h(px(36.)))
    }
}

#[cfg(test)]
mod tests {
    use super::{Data, Inbox, id, json};

    #[test]
    fn refreshing_respects_search_and_pagination_and_prunes_revoked_access() {
        let mut inbox = Inbox {
            enabled: true,
            tab: 1,
            ..Default::default()
        };
        let data = Data {
            server: 1,
            servers: vec![json!({"id":1,"unread":1})],
            channels: vec![json!({"id":3})],
            friends: vec![json!({"id":3,"status":"incoming"})],
            ..Default::default()
        };
        assert!(inbox.needs_refresh(&Data::default(), &data));
        inbox.pages.push(40);
        assert!(!inbox.needs_refresh(&Data::default(), &data));
        inbox.query = "关键字".into();
        assert_eq!(
            inbox.request(),
            json!({"op":"inbox","filter":"unread","query":"关键字","before":40})
        );
        inbox.pages.clear();
        assert!(!inbox.needs_refresh(&Data::default(), &data));
        inbox.install(json!({"items":[
            {"id":3,"server":1,"target":3},
            {"id":2,"server":0,"target":3},
            {"id":1,"server":2,"target":3}
        ],"more":false}));
        inbox.reconcile(&data);
        assert_eq!(inbox.items.len(), 1);
        assert_eq!(id(&inbox.items[0]), 3);
        inbox.reset();
        assert!(inbox.enabled && inbox.query.is_empty() && inbox.items.is_empty());
    }
}
