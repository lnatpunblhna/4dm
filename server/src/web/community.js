// All operations run against the community captured when the dialog opened.
// Server-side role checks remain authoritative if membership changes mid-edit.
export function community({
  el, row, action, textBtn, api, modal, close, notice, refreshNav, openServer, personAction, reset,
}) {
  const permissions = [
    "发言和编辑",
    "上传附件",
    "表情回应",
    "加入通话",
    "查看邀请码",
    "置顶消息",
    "删除他人消息",
    "管理频道",
    "更换邀请码",
    "移出普通成员",
    "编辑社区名称",
  ];
  async function apply(op, params) {
    await api(op, params);
    close();
    await refreshNav();
    notice("已更新");
  }
  function confirm(title, desc, op, params) {
    modal(
      title,
      el("p", "", desc),
      textBtn(
        "确认" + title,
        async (e) => {
          e.currentTarget.disabled = true;
          try {
            await apply(op, params);
          } catch (error) {
            confirm(title, desc, op, params);
            throw error;
          }
        },
        "danger",
      ),
    );
  }
  function voicePermissions(disabled = 0) {
    const checks = ["变音工坊", "屏幕共享", "共享系统声音"].map((title, i) => {
      const input = el("input");
      input.type = "checkbox";
      input.checked = !(disabled & (1 << i));
      return el("label", "", input, title);
    });
    const [, screen, system] = checks.map((label) => label.firstChild);
    screen.onchange = () => {
      system.disabled = !screen.checked;
      system.indeterminate = !screen.checked;
    };
    screen.onchange();
    return {
      node: el("div", "", el("p", "", "通话权限 · 勾选允许全频道使用的功能，保存后对当前通话生效。"),
        el("div", "permissions", ...checks)),
      value: () => checks.reduce((mask, label, i) => label.firstChild.checked ? mask : mask | (1 << i), 0),
    };
  }
  function editForm(op, s, channel) {
    const title = {
      create_server: "创建社区",
      edit_server: "编辑社区",
      rotate_invite: "更换邀请码",
      edit_channel: "编辑频道",
    }[op];
    const creating = op === "create_server",
      rotating = op === "rotate_invite",
      name = el("input"),
      code = el("input"),
      submit = el("button", "primary", creating ? title : rotating ? "确认更换邀请码" : "保存修改"),
      form = el("form");
    if (rotating) {
      form.append(el("p", "", "更换后，旧邀请码和网页邀请链接将立即失效。"));
    } else {
      name.placeholder = channel ? "频道名称" : "社区名称";
      name.setAttribute("aria-label", name.placeholder);
      name.value = channel?.name ?? s?.name ?? "";
      name.required = true;
      if (!creating) form.append(el("p", "", name.placeholder + " · 最长 48 字"));
      form.append(name);
    }
    if (creating || rotating || (op === "edit_server" && (s.permissions & 256))) {
      const keep = op === "edit_server";
      if (keep) form.append(el("p", "", "当前邀请码：" + s.invite));
      code.placeholder = keep ? "新邀请码（留空保留原码）" : "自定义邀请码（留空自动生成）";
      code.setAttribute("aria-label", "自定义邀请码");
      code.autocomplete = "off";
      code.spellcheck = false;
      form.append(
        code,
        el(
          "p",
          "",
          "4–24 位，可用英文字母、数字、- 和 _，不区分大小写。" +
            (keep ? "填写新码后，旧码和旧链接立即失效。" : "私密社区建议留空。"),
        ),
      );
    }
    const original = channel?.voice_restrictions;
    const rules = channel?.kind === "voice" && voicePermissions(original);
    if (rules) form.append(rules.node);
    form.append(submit);
    form.onsubmit = action(async (e) => {
      e.preventDefault();
      submit.disabled = true;
      try {
        const params = {};
        if (s) params.server = s.id;
        if (channel) params.channel = channel.id;
        if (rules && rules.value() !== original) params.voice_restrictions = rules.value();
        if (!rotating) params.name = name.value.trim();
        if (code.value.trim()) params.invite = code.value.trim();
        if (creating) {
          const { id } = await api(op, params);
          await openServer(id);
          if (form.isConnected) close();
        } else await apply(op, params);
      } finally {
        submit.disabled = false;
      }
    });
    modal(title, form);
    if (channel)
      form.after(
        textBtn(
          "删除频道",
          () =>
            confirm("删除频道", "将永久删除「" + channel.name + "」中的消息及附件。", "delete_channel", {
              server: s.id,
              channel: channel.id,
            }),
          "danger",
        ),
      );
    (rotating ? code : name).focus();
  }
  function edit(server, g = { id: 0, name: "", permissions: 31 }) {
    const name = el("input");
    name.maxLength = 24;
    name.required = true;
    name.placeholder = "身份组名称";
    name.value = g.name;
    name.setAttribute("aria-label", "身份组名称");
    const checks = permissions.map((title, i) => {
      const input = el("input");
      input.type = "checkbox";
      input.checked = !!(g.permissions & (1 << i));
      return el("label", "", input, title);
    });
    const box = (i) => checks[i].firstChild;
    for (const [parent, dependent] of [
      [0, 1],
      [4, 8],
    ]) {
      box(parent).onchange = () => {
        if (!box(parent).checked) box(dependent).checked = false;
      };
      box(dependent).onchange = () => {
        if (box(dependent).checked) box(parent).checked = true;
      };
    }
    const save = el("button", "primary", "保存身份组");
    const form = el("form", "", name, el("div", "permissions", ...checks), save);
    form.onsubmit = action(async (e) => {
      e.preventDefault();
      save.disabled = true;
      try {
        await apply("save_group", {
          server,
          id: g.id,
          name: name.value,
          permissions: checks.reduce((n, _, i) => (box(i).checked ? n | (1 << i) : n), 0),
        });
      } finally {
        save.disabled = false;
      }
    });
    modal(g.id ? "编辑身份组" : "创建身份组", form);
    if (g.id)
      form.after(
        textBtn(
          "删除身份组",
          () =>
            confirm("删除身份组", g.name + " 的成员将恢复普通权限。", "delete_group", { server, id: g.id }),
          "danger",
        ),
      );
    name.focus();
  }
  function manage(s, groups, channels) {
    const server = s.id,
      nodes = [];
    if (s.permissions & 1024)
      nodes.push(row("编辑社区", "edit", () => editForm("edit_server", s)));
    if (s.role === "owner") {
      nodes.push(
        el("div", "heading", "身份组"),
        row("创建身份组", "add", () => edit(server)),
        ...groups.map((g) => row(g.name, "shield", () => edit(server, g))),
        el("p", "", "点成员列表中的名字，可以分配身份组。"),
      );
    }
    if (s.permissions & 256)
      nodes.push(row("更换邀请码", "invite", () => editForm("rotate_invite", s)));
    if (s.permissions & 128 && channels.length)
      nodes.push(
        row("管理频道", "hash", () =>
          modal(
            "管理频道",
            ...channels.map((c) =>
              row(c.name, c.kind === "voice" ? "voice" : "hash", () => editForm("edit_channel", s, c)),
            ),
          ),
        ),
      );
    if (s.role !== "owner")
      nodes.push(
        row("退出社区", "exit", () =>
          confirm("退出社区", "退出「" + s.name + "」后需要邀请码才能重新加入。", "leave_server", { server }),
        ),
      );
    modal(s.name, ...nodes);
  }
  function member(s, m, groups, friends) {
    const params = { server: s.id, user: m.id },
      peer = friends.find((f) => f.id === m.id);
    const nodes = [
      row(peer ? (peer.status === "friend" ? "发送私信" : "好友申请") : "添加好友", "chat", () =>
        personAction(m),
      ),
    ];
    if (s.role === "owner" && m.role !== "owner") {
      if (m.role === "member")
        nodes.push(
          row("分配身份组", "shield", () =>
            modal(
              "分配身份组给 " + m.name,
              ...[{ id: 0, name: "普通成员" }, ...groups].map((g) =>
                row(
                  g.name,
                  "shield",
                  () => apply("assign_group", { ...params, id: g.id }),
                  g.id === (m.group || 0),
                ),
              ),
            ),
          ),
        );
      const admin = m.role === "admin";
      const title = admin ? "撤销管理员" : "设为管理员";
      nodes.push(
        row(title, "people", () =>
          confirm(
            title,
            admin ? m.name + " 将恢复普通成员权限。" : m.name + " 将拥有管理权限，原自定义身份组会清除。",
            "set_role",
            { ...params, role: admin ? "member" : "admin" },
          ),
        ),
      );
    }
    if (
      s.role === "owner" ||
      (m.role === "member" && (s.role === "admin" || (s.permissions & 512 && !m.group)))
    )
      nodes.push(
        row("移出社区", "exit", () =>
          confirm("移出社区", "将 " + m.name + " 移出「" + s.name + "」。", "kick", params),
        ),
      );
    modal(m.name, ...nodes);
  }
  function unfriend(person) {
    confirm("移除好友", "与 " + person.name + " 的通话会结束，私信暂不可访问。", "remove_friend", {
      user: person.id,
    });
  }
  function changePassword() {
    function field(label, autocomplete) {
      const input = el("input");
      input.type = "password";
      input.required = true;
      input.placeholder = label;
      input.setAttribute("aria-label", label);
      input.autocomplete = autocomplete;
      return input;
    }
    const current = field("当前密码", "current-password");
    const next = field("新密码（8 到 128 个字符）", "new-password");
    const repeat = field("再次输入新密码", "new-password");
    const submit = el("button", "primary", "修改并重新登录");
    const form = el("form", "", current, next, repeat, submit);
    form.onsubmit = action(async (event) => {
      event.preventDefault();
      if (next.value !== repeat.value) throw Error("两次输入的新密码不一致");
      submit.disabled = true;
      try {
        await api("change_password", { password: current.value, new_password: next.value });
        reset();
      } finally {
        submit.disabled = false;
      }
    });
    modal("修改密码", el("p", "", "修改后所有登录将失效，当前通话和草稿也会清除。"), form);
    current.focus();
  }
  function avatar(me, controls) {
    const choose = el("input"),
      canvas = el("canvas");
    choose.type = "file";
    choose.accept = "image/png,image/jpeg";
    choose.setAttribute("aria-label", "选择头像");
    canvas.width = canvas.height = 96;
    canvas.hidden = true;
    const ctx = canvas.getContext("2d");
    async function upload(pixels) {
      await apply("set_avatar", { pixels });
    }
    const save = textBtn(
      "保存头像",
      () => upload(btoa(String.fromCharCode(...ctx.getImageData(0, 0, 96, 96).data))),
      "primary",
    );
    save.disabled = true;
    choose.onchange = action(async () => {
      save.disabled = true;
      canvas.hidden = true;
      const file = choose.files[0];
      if (!file) return;
      if (file.size > 8 * 1024 * 1024 || !["image/png", "image/jpeg"].includes(file.type))
        throw Error("请选择不超过 8 MiB 的 PNG 或 JPEG");
      const bitmap = await createImageBitmap(file);
      try {
        if (choose.files[0] !== file) return;
        const w = bitmap.width,
          h = bitmap.height,
          size = Math.min(w, h);
        ctx.clearRect(0, 0, 96, 96);
        ctx.drawImage(bitmap, (w - size) / 2, (h - size) / 2, size, size, 0, 0, 96, 96);
        save.disabled = false;
        canvas.hidden = false;
      } finally {
        bitmap.close();
      }
    });
    modal(
      "我的账号",
      el("p", "", "PNG 或 JPEG，最大 8 MiB。将居中裁剪为正方形。"),
      choose,
      canvas,
      save,
      ...(me.avatar ? [textBtn("恢复默认头像", () => upload(null))] : []),
      ...(controls
        ? [
            row("修改密码", "lock", changePassword),
            row("退出其他登录", "exit", () =>
              confirm("退出其他登录", "仅保留当前登录，其他登录的通话也会结束。", "logout_others", {}),
            ),
          ]
        : []),
    );
  }
  return { manage, editForm, member, unfriend, avatar, voicePermissions };
}
