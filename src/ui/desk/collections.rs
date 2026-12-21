use super::*;
use fourdm_server::social::REACTIONS;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Collection {
    Pinned,
    Saved,
    Files,
}

impl Collection {
    pub fn key(self) -> &'static str {
        match self {
            Self::Pinned => "pinned",
            Self::Saved => "saved",
            Self::Files => "files",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Pinned => "频道置顶",
            Self::Saved => "我的收藏",
            Self::Files => "聊天文件",
        }
    }
    pub fn icon(self) -> &'static str {
        match self {
            Self::Pinned => "pin",
            Self::Saved => "bookmark",
            Self::Files => "folder-open",
        }
    }
    pub fn empty(self) -> &'static str {
        match self {
            Self::Pinned => "还没有置顶消息。社区所有者和管理员可以在消息菜单中置顶。",
            Self::Saved => "还没有收藏。点击消息旁的「…」，选择「收藏」。只有你能看到自己的收藏。",
            Self::Files => "这个对话还没有共享文件。",
        }
    }
}

fn reaction<'a>(m: &'a V, emoji: &str) -> Option<&'a V> {
    m["reactions"]
        .as_array()?
        .iter()
        .find(|r| r["emoji"] == emoji)
}

impl Desk {
    pub(super) fn collection_buttons(&self, cx: &mut Context<Self>) -> Div {
        let mut tools = row().gap(px(2.));
        for filter in [Collection::Pinned, Collection::Saved, Collection::Files] {
            if filter == Collection::Pinned && self.data.server == 0 {
                continue;
            }
            let active = self.history.collection == Some(filter);
            tools = tools.child(
                tool(filter.key(), filter.icon(), filter.label())
                    .when(active, |b| b.bg(rgb(0x336253)))
                    .on_click(cx.listener(move |s, _, win, cx| {
                        s.browse(String::new(), (!active).then_some(filter), win, cx);
                    })),
            );
        }
        tools
    }

    fn change_message(&mut self, mid: Id, op: &str, emoji: Option<&str>, cx: &mut Context<Self>) {
        let m = find(&self.data.messages, mid);
        if m.is_null() || self.busy {
            return;
        }
        let mut req = Data::conversation(self.data.server, self.data.target, op);
        req["id"] = json!(mid);
        let active = match (op, emoji) {
            ("set_reaction", Some(symbol)) => {
                req["emoji"] = json!(symbol);
                !reaction(m, symbol).is_some_and(|r| r["mine"] == true)
            }
            ("set_pin", _) => m["pinned"] != true,
            ("set_bookmark", _) => m["saved"] != true,
            _ => return,
        };
        if active && op == "set_reaction" && !self.data.can(perm::REACT) {
            self.notify("身份组无权添加回应");
            cx.notify();
            return;
        }
        req["active"] = json!(active);
        self.run(req, cx);
    }

    pub(super) fn quick_actions(&self, m: &V, cx: &mut Context<Self>) -> Div {
        let mid = id(m);
        let mut choices = row().justify_between();
        for (i, symbol) in REACTIONS.into_iter().enumerate() {
            let mine = reaction(m, symbol).is_some_and(|r| r["mine"] == true);
            if !mine && !self.data.can(perm::REACT) {
                continue;
            }
            choices = choices.child(
                button(("respond", i))
                    .size(px(41.))
                    .bg(rgb(if mine { 0x235344 } else { BUTTON }))
                    .child(text(symbol, 21., WHITE))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.change_message(mid, "set_reaction", Some(symbol), cx);
                    })),
            );
        }
        let saved = m["saved"] == true;
        let mut actions = row().gap(px(8.)).child(
            chip(
                "change-save",
                if saved { "bookmark-minus" } else { "bookmark" },
                if saved { "取消收藏" } else { "收藏" },
            )
            .flex_1()
            .on_click(cx.listener(move |s, _, _, cx| {
                s.change_message(mid, "set_bookmark", None, cx);
            })),
        );
        if self.data.can(perm::PIN) {
            let pinned = m["pinned"] == true;
            actions = actions.child(
                chip(
                    "change-pin",
                    if pinned { "pin-off" } else { "pin" },
                    if pinned {
                        "取消置顶"
                    } else {
                        "置顶到频道"
                    },
                )
                .flex_1()
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.change_message(mid, "set_pin", None, cx);
                })),
            );
        }
        col().gap(px(12.)).child(choices).child(actions)
    }

    pub(super) fn reaction_bar(&self, m: &V, cx: &mut Context<Self>) -> Stateful<Div> {
        let mid = id(m);
        let mut bar = row()
            .id(("responses", mid as usize))
            .flex_wrap()
            .gap(px(5.));
        for (i, symbol) in REACTIONS.into_iter().enumerate() {
            let Some(r) = reaction(m, symbol) else {
                continue;
            };
            let mine = r["mine"] == true;
            let count = r["count"].as_u64().unwrap_or_default();
            bar = bar.child(
                button(("toggle", i))
                    .px(px(8.))
                    .h(px(27.))
                    .gap(px(5.))
                    .border_1()
                    .border_color(rgb(if mine { 0x459b83 } else { EDGE }))
                    .bg(rgb(if mine { 0x1b3b33 } else { BUTTON }))
                    .child(text(symbol, 15., WHITE))
                    .child(bold(
                        count.to_string(),
                        12.,
                        if mine { MINT } else { LIGHT },
                    ))
                    .tooltip(move |w, c| {
                        component::tooltip::Tooltip::new(if mine {
                            "撤回我的回应"
                        } else {
                            "添加回应"
                        })
                        .build(w, c)
                    })
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.change_message(mid, "set_reaction", Some(symbol), cx);
                    })),
            );
        }
        bar
    }
}
