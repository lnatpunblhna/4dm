use super::*;

pub(super) fn member_label(member: &V) -> String {
    member["group_name"]
        .as_str()
        .unwrap_or_else(|| label_role(&st(member, "role")))
        .chars()
        .take(14)
        .collect()
}

const OPTIONS: [(i64, &str); 11] = [
    (perm::SEND, "发送和编辑消息"),
    (perm::UPLOAD, "上传附件"),
    (perm::REACT, "添加表情回应"),
    (perm::VOICE, "加入语音"),
    (perm::INVITE, "查看邀请码"),
    (perm::ROTATE, "更换邀请码"),
    (perm::PIN, "置顶消息"),
    (perm::MODERATE, "删除他人消息"),
    (perm::CHANNELS, "管理频道"),
    (perm::KICK, "移出普通成员"),
    (perm::EDIT_SERVER, "编辑社区名称"),
];
impl Desk {
    pub(super) fn group_list(&self, target: Option<Id>, cx: &mut Context<Self>) -> Div {
        let mut rows = col().gap(px(8.));
        let current = target
            .and_then(|n| find(&self.data.members, n)["group"].as_i64())
            .unwrap_or_default();
        if let Some(n) = target {
            rows = rows.child(text(
                format!(
                    "{}  ·  选择后立即生效",
                    st(find(&self.data.members, n), "name")
                ),
                13.,
                LIGHT,
            ));
        } else {
            rows = rows
                .child(text(
                    "点击名称编辑权限。在成员资料中分配身份组。",
                    13.,
                    LIGHT,
                ))
                .child(
                    chip("new-group", "plus", "创建身份组")
                        .on_click(cx.listener(|s, _, w, cx| s.open(Dialog::Group(0), w, cx))),
                );
        }
        for g in target
            .map(|_| json!({"id":0,"name":"普通成员"}))
            .iter()
            .chain(&self.data.groups)
        {
            let gid = id(g);
            let count = self
                .data
                .members
                .iter()
                .filter(|m| m["group"] == gid)
                .count();
            rows=rows.child(button(("group",gid as usize)).h(px(40.)).px(px(12.)).bg(rgb(BUTTON))
                .child(bold(st(g,"name"),14.,if current==gid{MINT}else{WHITE}).truncate().flex_1())
                .when(target.is_none(),|r|r.child(text(format!("{count} 人"),12.,SOFT)))
                .child(icon(if current==gid{"check"}else{"chevron-right"},16.,MINT))
                .on_click(cx.listener(move|s,_,w,cx|if let Some(user)=target{
                    s.run(json!({"op":"assign_group","server":s.data.server,"user":user,"id":gid}),cx);
                }else{s.open(Dialog::Group(gid),w,cx)})));
        }
        rows
    }
    pub(super) fn group_editor(&self, gid: Id, cx: &mut Context<Self>) -> Div {
        let mut grid = row().flex_wrap().gap(px(8.));
        for (bit, label) in OPTIONS {
            if bit == perm::EDIT_SERVER && !self.community_edits {
                continue;
            }
            let on = self.group_mask & bit != 0;
            grid = grid.child(
                button(("permission", bit as usize))
                    .w(px(189.))
                    .h(px(38.))
                    .bg(rgb(if on { 0x203832 } else { BUTTON }))
                    .child(icon(
                        if on { "check" } else { "minus" },
                        14.,
                        if on { MINT } else { SOFT },
                    ))
                    .child(text(label, 13., if on { MINT } else { LIGHT }))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if s.busy {
                            return;
                        }
                        s.group_mask ^= bit;
                        if bit == perm::ROTATE && !on {
                            s.group_mask |= perm::INVITE;
                        }
                        if bit == perm::INVITE && on {
                            s.group_mask &= !perm::ROTATE;
                        }
                        if bit == perm::UPLOAD && !on {
                            s.group_mask |= perm::SEND;
                        }
                        if bit == perm::SEND && on {
                            s.group_mask &= !perm::UPLOAD;
                        }
                        cx.notify();
                    })),
            );
        }
        col()
            .gap(px(12.))
            .child(text("身份组名称  ·  最长 24 字", 13., LIGHT))
            .child(field(&self.arg, "shield", self.busy))
            .child(grid)
            .when(gid > 0, |r| {
                r.child(
                    chip("delete-group", "trash", "删除身份组")
                        .bg(rgb(0x482a33))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            s.open(Dialog::Confirm("delete_group", gid), w, cx)
                        })),
                )
            })
    }
}
