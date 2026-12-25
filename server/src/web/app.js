import { community } from "./community.js";
import { browserCall } from "./calls.js";

const $ = (id) => document.getElementById(id);
const paths = {
  moon: "M21 13a9 9 0 0 1-10-10A9.2 9.2 0 1 0 21 13Z",
  sun: "M17 12a5 5 0 1 1-10 0 5 5 0 0 1 10 0M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.5 1.5m11 11L19 19M5 19l1.5-1.5m11-11L19 5",
  user: "M16 7a4 4 0 1 1-8 0 4 4 0 0 1 8 0M4 21v-2q0-5 8-5t8 5v2",
  lock: "M5 10h14v11H5ZM8 10V7a4 4 0 0 1 8 0v3m-4 5v2",
  eye: "M2 12Q12 -4 22 12Q12 28 2 12ZM15 12a3 3 0 1 1-6 0 3 3 0 0 1 6 0",
  hide: "M3 3l18 18M4 9l-2 3q6 9 13 6M9 6q7-3 13 6l-2 3",
  arrow: "M4 12h16m-6-6 6 6-6 6",
  down: "M12 4v16m-6-6 6 6 6-6",
  server: "M3 4h18v6H3ZM3 14h18v6H3ZM7 7h.1M7 17h.1",
  pause: "M9 6v12M15 6v12",
  play: "M6 4l13 8-13 8Z",
  shield: "M12 3 4 6v6q0 6 8 10 8-4 8-10V6ZM9 12l2 2 4-4",
  add: "M12 5v14M5 12h14",
  close: "M6 6l12 12M6 18 18 6",
  menu: "M3 6h18M3 12h18M3 18h18",
  hash: "M5 9h16M3 15h16M10 3 6 21M18 3l-4 18",
  exit: "M9 3H4v18h5m0-9h12m-5-5 5 5-5 5",
  search: "M17 10a7 7 0 1 1-14 0 7 7 0 0 1 14 0m-2 5 6 6",
  invite: "M14 20v-2q0-5-6-5t-6 5v2M12 7a4 4 0 1 1-8 0 4 4 0 0 1 8 0m3 4h7m-3.5-3.5v7",
  people: "M15 21v-2q0-5-6.5-5T2 19v2M12.5 7a4 4 0 1 1-8 0 4 4 0 0 1 8 0M16 3q6 3 0 8m2 4q4 1 4 6",
  send: "M3 3l18 9-18 9 3-9-3-9Zm3 9h15",
  smile: "M22 12a10 10 0 1 1-20 0 10 10 0 0 1 20 0M8.5 9v1m7-1v1M8 14q4 5 8 0",
  file: "M20 11 11 20C4 26-2 17 4 12l9-9c5-4 10 2 6 6l-9 9c-2 2-5-1-3-3l8-8",
  inbox: "M2 13 6 4h12l4 9v7H2v-7h6l2 3h4l2-3h6",
  chat: "M4 4h16v13H9l-5 4V4Z",
  voice: "M3 9h4l5-5v16l-5-5H3ZM16 8q4 4 0 8m3-11q6 7 0 14",
  more: "M5 12h.6m6.1 0h.6m6.1 0h.6",
  reply: "M10 5 3 12l7 7v-4c6 0 9 1 11 4 0-6-3-10-11-10V5Z",
  saved: "M5 3h14v18l-7-5-7 5Z",
  pinned: "M7 3h10m-9 0v8l-4 4h16l-4-4V3m-4 12v7",
  edit: "m4 16 13-13 4 4L8 20l-5 1Z",
  trash: "M3 6h18m-12 0V3h6v3M6 6l1 15h10l1-15",
  mic: "M9 6a3 3 0 0 1 6 0v6a3 3 0 0 1-6 0ZM5 11a7 7 0 0 0 14 0m-7 7v4",
  camera: "M3 6h12v12H3Zm12 4 6-3v10l-6-3",
  screen: "M3 4h18v13H3Zm9 13v4m-4 0h8",
  expand: "M4 10V4h6m4 0h6v6m0 4v6h-6m-4 0H4v-6",
  check: "M4 12l5 5L20 6",
};
function icon(name, size = 19) {
  const ns = "http://www.w3.org/2000/svg",
    svg = document.createElementNS(ns, "svg"),
    path = document.createElementNS(ns, "path");
  for (const [k, v] of Object.entries({
    viewBox: "0 0 24 24",
    width: size,
    height: size,
    fill: "none",
    stroke: "currentColor",
    "stroke-width": name === "more" ? 3 : 1.8,
    "stroke-linecap": "round",
    "stroke-linejoin": "round",
    "aria-hidden": true,
  }))
    svg.setAttribute(k, v);
  path.setAttribute("d", paths[name]);
  svg.append(path);
  return svg;
}
function el(tag, cls = "", ...children) {
  const node = document.createElement(tag);
  node.className = cls;
  node.append(...children);
  return node;
}
function action(fn) {
  return async (event) => {
    try {
      await fn(event);
    } catch (e) {
      notice(e.message);
    }
  };
}
function btn(title, image, fn, cls = "", label = "") {
  const b = el("button", cls);
  b.type = "button";
  b.title = title;
  b.setAttribute("aria-label", title);
  if (image) b.append(icon(image));
  if (label) b.append(label);
  b.onclick = action(fn);
  return b;
}
const row = (title, image, fn, active = false) =>
  btn(title, image, fn, "row" + (active ? " selected" : ""), el("span", "", title));
const textBtn = (title, fn, cls = "link") => btn(title, null, fn, cls, title);
function wire(id, image, fn, label = "") {
  const b = $(id);
  b.replaceChildren(icon(image), label);
  b.onclick = action(fn);
}
function modal(title, ...nodes) {
  $("modal").querySelector("strong").textContent = title;
  $("panel").replaceChildren(...nodes);
  if ($("modal").open)
    animate($("panel"), [
      { opacity: 0.3, transform: "translateX(8px)" },
      { opacity: 1, transform: "none" },
    ]);
  if (!$("modal").open) $("modal").showModal();
}
const close = () => $("modal").close();
$("modal").addEventListener("close", () => {
  if (!$("modal").open) $("panel").replaceChildren();
});
$("modal").querySelector("button").append(icon("close"));
$("modal").querySelector("button").onclick = close;
let toastTimer;
function notice(text) {
  if ($("modal").open) {
    $("panel").querySelector(".error")?.remove();
    $("panel").append(el("div", "danger error", text));
    return;
  }
  $("toast").textContent = text;
  $("toast").hidden = false;
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => ($("toast").hidden = true), 3900);
}
function promptForm(title, hint, fn, value = "", multiline = false, extra = null) {
  const input = el(multiline ? "textarea" : "input"),
    submit = el("button", "primary", title);
  input.value = value;
  input.placeholder = hint;
  input.required = true;
  if (multiline) input.rows = 6;
  const form = el("form", "", input, ...(extra ? [extra] : []), submit);
  form.onsubmit = action(async (e) => {
    e.preventDefault();
    submit.disabled = true;
    try {
      await fn(input.value.trim());
      if (form.isConnected) close();
    } finally {
      submit.disabled = false;
    }
  });
  modal(title, form);
  input.focus();
}
let me = JSON.parse(sessionStorage.getItem("4dm") || "null"),
  register = false;
let servers = [],
  friends = [],
  channels = [],
  members = [],
  serverId = 0,
  room = null,
  view = {},
  info = {};
let pageVersion = 0,
  navVersion = 0,
  selectionVersion = 0,
  lastPage = "",
  readId = 0,
  groups = [];
const pending = new Set(),
  drafts = new Map(),
  avatars = new Map();
const server = () => servers.find((s) => s.id === serverId);
const scope = () => (room?.kind ? { channel: room.id } : { user: room.id });
const key = () => JSON.stringify([serverId, room.id, view.thread || 0]);
const can = (mask) => !room?.kind || !!(server()?.permissions & mask);
const draftKey = "4dm-drafts";
function persist() {
  try {
    // Files and quoted message bodies stay in memory. Keep the intended
    // recipient and parent ID so restored replies never become top-level posts.
    const entries = [];
    for (const [id, d] of drafts) {
      if (d.text || d.reply || d.file || d.missing)
        entries.push([
          id,
          {
            text: d.text,
            parent: d.reply?.id,
            missing: d.file?.name || d.missing,
            nonce: d.file ? undefined : d.nonce,
          },
        ]);
    }
    if (entries.length) sessionStorage.setItem(draftKey, JSON.stringify({ user: me.id, entries }));
    else sessionStorage.removeItem(draftKey);
  } catch {
    sessionStorage.removeItem(draftKey);
    notice("当前标签页无法保存草稿，刷新前请先复制正文");
  }
}
function restore() {
  try {
    const saved = JSON.parse(sessionStorage.getItem(draftKey));
    if (saved?.user !== me.id) return;
    for (const [id, d] of saved.entries) {
      if (!Array.isArray(JSON.parse(id))) continue;
      if (d.parent) d.reply = { id: d.parent, name: "原消息", text: "#" + d.parent };
      drafts.set(id, d);
    }
  } catch {
    sessionStorage.removeItem(draftKey);
  }
}
function pruneDrafts() {
  const count = drafts.size;
  for (const id of drafts.keys()) {
    const [sid, target] = JSON.parse(id);
    const valid = sid
      ? servers.some((s) => s.id === sid) && (serverId !== sid || channels.some((c) => c.id === target))
      : friends.some((f) => f.id === target && f.status === "friend");
    if (!valid) drafts.delete(id);
  }
  if (drafts.size !== count) persist();
}
function newNonce() {
  return Array.from(crypto.getRandomValues(new Uint8Array(16)), (n) => n.toString(16).padStart(2, "0")).join(
    "",
  );
}
const filters = {
  unread: "未读",
  all: "全部",
  replies: "回复我的",
  saved: "收藏",
  pinned: "置顶",
  files: "文件",
};
const badge = (b, n) => {
  if (n) b.append(el("b", "", String(n > 99 ? "99+" : n)));
};
const feed = $("feed"),
  draft = $("draft");
const call = browserCall({ $, el, btn, api, notice, refresh: () => refreshNav().catch(() => {}) });
const settings = community({
  el,
  row,
  action,
  textBtn,
  api,
  modal,
  close,
  notice,
  refreshNav,
  openServer,
  personAction,
  reset,
});
async function api(op, args = {}, keepalive = false, signal = null) {
  const headers = { "Content-Type": "application/json" };
  if (me) headers.Authorization = "Bearer " + me.token;
  let res;
  try {
    const timer = AbortSignal.timeout(op.startsWith("web_") ? 7000 : 35000);
    res = await fetch(op === "watch" ? "/watch" : "/api", {
      method: "POST",
      headers,
      body: JSON.stringify({ op, ...args }),
      keepalive,
      signal: signal ? AbortSignal.any([timer, signal]) : timer,
    });
  } catch {
    throw Object.assign(Error("连接中断，请检查网络后重试"), { transient: true });
  }
  if (!res.ok)
    throw Object.assign(
      Error(
        { 429: "服务器繁忙，请稍后重试", 413: "请求或响应过大", 403: "网页来源未经允许" }[res.status] ||
          "服务暂不可用",
      ),
      { transient: res.status === 429 || res.status >= 500 },
    );
  const result = await res.json().catch(() => {
    throw Object.assign(Error("响应中断，请重试"), { transient: true });
  });
  if (result.error) {
    if (result.error.includes("登录已过期")) reset();
    throw Error(result.error);
  }
  return result;
}
function reset() {
  sessionStorage.removeItem(draftKey);
  drafts.clear();
  sessionStorage.removeItem("4dm");
  location.reload();
}
const root = document.documentElement;
const reduced = matchMedia("(prefers-reduced-motion: reduce)");
const dark = matchMedia("(prefers-color-scheme: dark)");
function animate(node, frames, duration = 280) {
  if (!reduced.matches && !root.classList.contains("still"))
    node.animate(frames, { duration, easing: "cubic-bezier(.2,.8,.2,1)" });
}
function toggleIcon(id, name, title) {
  const button = $(id);
  button.title = title;
  button.setAttribute("aria-label", title);
  button.replaceChildren(icon(name));
}
function applyTheme() {
  const choice = localStorage.getItem("4dm-theme");
  const night = choice ? choice === "dark" : dark.matches;
  root.classList.toggle("dark", night);
  document.querySelector('meta[name="theme-color"]').content = night ? "#0e1124" : "#edeffa";
  for (const id of ["gateTheme", "theme"])
    toggleIcon(id, night ? "sun" : "moon", night ? "切换浅色模式" : "切换深色模式");
}
dark.onchange = applyTheme;
applyTheme();
$("gateTheme").onclick = $("theme").onclick = (event) => {
  localStorage.setItem("4dm-theme", root.classList.contains("dark") ? "light" : "dark");
  if (document.startViewTransition && !reduced.matches && !root.classList.contains("still")) {
    const { left, top, width, height } = event.currentTarget.getBoundingClientRect();
    root.style.setProperty("--origin", `${left + width / 2}px ${top + height / 2}px`);
    document.startViewTransition(applyTheme);
  } else applyTheme();
};
function applyMotion() {
  const still = reduced.matches || localStorage.getItem("4dm-still") === "1";
  root.classList.toggle("still", still);
  $("motion").hidden = reduced.matches;
  toggleIcon("motion", still ? "play" : "pause", still ? "开启动效" : "暂停动效");
}
reduced.onchange = applyMotion;
applyMotion();
$("motion").onclick = () => {
  localStorage.setItem("4dm-still", root.classList.contains("still") ? "0" : "1");
  applyMotion();
};
function updateClock() {
  const now = new Date();
  $("clock").textContent = now.toLocaleTimeString("zh-CN", {
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
  });
  if (!$("gate").hidden) setTimeout(updateClock, 60000 - now.getSeconds() * 1000 - now.getMilliseconds());
}
updateClock();
$("username").before(icon("user"));
$("password").before(icon("lock"));
$("submitAuth").append(icon("arrow"));
$("host").before(icon("server", 15));
$("host").textContent = location.host;
function showPassword(show) {
  $("password").type = show ? "text" : "password";
  toggleIcon("reveal", show ? "hide" : "eye", show ? "隐藏密码" : "显示密码");
}
showPassword(false);
$("reveal").onclick = () => showPassword($("password").type === "password");
$("switchAuth").onclick = () => {
  register = !register;
  showPassword(false);
  animate($("authTitle"), [
    { opacity: 0, transform: "translateY(9px)" },
    { opacity: 1, transform: "none" },
  ]);
  $("authTitle").textContent = register ? "创建账号" : "登录社区";
  $("password").autocomplete = register ? "new-password" : "current-password";
  $("submitAuth").firstElementChild.textContent = register ? "注册并进入" : "登录";
  $("switchAuth").textContent = register ? "已有账号？返回登录" : "没有账号？创建账号";
  $("authError").textContent = "";
};
$("auth").onsubmit = async (event) => {
  event.preventDefault();
  $("switchAuth").disabled = $("submitAuth").disabled = true;
  try {
    me = await api(register ? "register" : "login", {
      name: $("username").value,
      password: $("password").value,
    });
    $("password").value = "";
    sessionStorage.removeItem(draftKey);
    sessionStorage.setItem("4dm", JSON.stringify(me));
    await enter();
  } catch (e) {
    $("authError").textContent = e.message;
    if (!$("shell").hidden) notice(e.message);
  } finally {
    $("switchAuth").disabled = $("submitAuth").disabled = false;
  }
};
function avatar(person, presence = false) {
  const node = el(
    "div",
    "avatar a" + (person.id % 5) + (presence ? " dot" + (person.online ? " online" : "") : ""),
    Array.from(person.name)[0].toUpperCase(),
  );
  if (person.avatar && avatars.has(person.avatar)) {
    const img = el("img");
    img.alt = "";
    img.src = avatars.get(person.avatar);
    node.replaceChildren(img);
  }
  return node;
}
async function loadAvatars(users) {
  const current = new Set(users.map((u) => u.avatar));
  let changed = false;
  for (const [rev, url] of avatars)
    if (!current.has(rev)) {
      URL.revokeObjectURL(url);
      avatars.delete(rev);
      changed = true;
    }
  if (changed) {
    lastPage = "";
    await refreshFeed();
  }
  const ids = [...new Set(users.filter((u) => u.avatar && !avatars.has(u.avatar)).map((u) => u.id))].slice(
    0,
    100,
  );
  if (!ids.length) return;
  const { items } = await api("avatars", { ids });
  for (const u of items) {
    const canvas = el("canvas");
    canvas.width = canvas.height = 96;
    const bytes = Uint8ClampedArray.from(atob(u.pixels), (x) => x.charCodeAt(0));
    canvas.getContext("2d").putImageData(new ImageData(bytes, 96, 96), 0, 0);
    const blob = await new Promise((resolve) => canvas.toBlob(resolve));
    if (!avatars.has(u.avatar) && [me, ...members, ...friends].some((person) => person.avatar === u.avatar))
      avatars.set(u.avatar, URL.createObjectURL(blob));
  }
  if (items.length) {
    drawNav();
    lastPage = "";
    await refreshFeed();
  }
}
function invite() {
  const s = server(),
    code = s.invite,
    link = location.origin + "/#join=" + code;
  const copy = (label, value) =>
    textBtn(
      label,
      async () => {
        try {
          await navigator.clipboard.writeText(value);
          close();
          notice("已复制");
        } catch {
          modal(label, el("p", "", value));
        }
      },
      "primary",
    );
  modal(
    "邀请好友加入 " + s.name,
    el("p", "", "邀请码"),
    el("code", "", code),
    copy("复制邀请码", code),
    copy("复制网页邀请链接", link),
    el("p", "", "链接使用当前网站地址。本机地址只适用于这台设备。"),
    ...(s.permissions & 256 ? [textBtn("更换邀请码", () => settings.editForm("rotate_invite", s))] : []),
  );
}
function join(code = "") {
  promptForm(
    "加入社区",
    "邀请码或网页邀请链接",
    async (value) => {
      const result = await api("join_server", { invite: value.split("#join=").at(-1) });
      history.replaceState(null, "", "/");
      await openServer(result.id);
    },
    code,
  );
}
function addServer() {
  modal(
    "添加社区",
    row("创建社区", "add", () => settings.editForm("create_server")),
    row("加入社区", "people", () => join()),
  );
}
function addChannel(kind) {
  const id = serverId;
  const rules = kind === "voice" ? settings.voicePermissions() : null;
  promptForm(kind === "voice" ? "创建语音频道" : "创建文字频道", "频道名称", async (name) => {
    const result = await api("create_channel", { server: id, name, kind, voice_restrictions: rules?.value() });
    await refreshNav();
    if (serverId === id) openRoom(channels.find((c) => c.id === result.id));
  }, "", false, rules?.node);
}
function addFriend(name = "") {
  promptForm(
    "添加好友",
    "对方的用户名",
    async (name) => {
      await api("add_friend", { name });
      await refreshNav();
    },
    name,
  );
}
function personAction(person) {
  if (person.id === me.id) return;
  const peer = friends.find((f) => f.id === person.id);
  if (!peer) return addFriend(person.name);
  if (peer.status === "friend") {
    close();
    return openRoom(peer);
  }
  const decide = async (op) => {
    await api(op, { user: person.id });
    close();
    await refreshNav();
  };
  modal(
    person.name,
    ...(peer.status === "incoming" ? [row("接受好友请求", "check", () => decide("accept_friend"))] : []),
    row(peer.status === "incoming" ? "拒绝请求" : "撤回好友申请", "close", () => decide("remove_friend")),
  );
}
function roster() {
  const nodes = [];
  for (const online of [true, false]) {
    const group = members.filter((m) => !!m.online === online);
    if (group.length) nodes.push(el("div", "heading", (online ? "在线" : "离线") + " · " + group.length));
    for (const m of group) {
      const type = m.group_name || { owner: "创建者", admin: "管理员" }[m.role];
      const b = btn(
        m.name,
        null,
        () =>
          m.id === me.id
            ? settings.avatar(me, info.account_controls)
            : settings.member(server(), m, groups, friends),
        "person",
        avatar(m, true),
      );
      b.append(el("span", "truncate", m.name));
      if (type) b.append(el("small", "truncate", type));
      nodes.push(b);
    }
  }
  return nodes;
}
function heading(title, fn) {
  const h = el("div", "heading", title);
  if (fn) h.append(btn("添加" + title, "add", fn));
  return h;
}
// Keep the moving highlight behind the labels and leave hit targets in place.
function switchRows(container, nodes, selector) {
  const old = container.querySelector(selector)?.getBoundingClientRect();
  container.replaceChildren(...nodes);
  const selected = container.querySelector(selector);
  if (
    !selected ||
    !old ||
    !old.width ||
    root.classList.contains("still") ||
    !window.KeyframeEffect ||
    !("pseudoElement" in KeyframeEffect.prototype)
  )
    return;
  const next = selected.getBoundingClientRect();
  if (!next.width || (old.x === next.x && old.y === next.y)) return;
  selected.animate(
    [
      { transform: `translate(${old.x - next.x}px,${old.y - next.y}px) scaleX(${old.width / next.width})` },
      { transform: "none" },
    ],
    { pseudoElement: "::before", duration: 320, easing: "cubic-bezier(.2,.8,.2,1)" },
  );
}
function drawNav() {
  $("servers").replaceChildren(
    ...servers.map((s) => {
      const b = btn(
        s.name,
        null,
        () => openServer(s.id),
        serverId === s.id ? "selected" : "",
        Array.from(s.name)[0],
      );
      badge(b, s.unread);
      return b;
    }),
  );
  $("home").classList.toggle("selected", !serverId);
  $("sideTitle").textContent = server()?.name || "4dm 社区";
  $("manage").hidden = !server();
  $("editChannel").hidden = !room?.kind || !(server()?.permissions & 128);
  $("invite").hidden = !server()?.invite;
  $("myName").textContent = me.name;
  $("myAvatar").replaceChildren(avatar(me, true));
  const inbox = row("收件箱", "inbox", () => openInbox(), !!view.filter && view.filter !== "saved");
  badge(
    inbox,
    [...servers, ...friends].reduce((n, s) => n + s.unread, 0),
  );
  const nodes = [inbox, row("我的收藏", "saved", () => openInbox("saved"), view.filter === "saved")];
  if (server()) {
    for (const kind of ["text", "voice"]) {
      nodes.push(
        heading(
          kind === "text" ? "文字频道" : "语音频道",
          server().permissions & 128 ? () => addChannel(kind) : null,
        ),
      );
      for (const c of channels.filter((c) => c.kind === kind)) {
        const b = row(
          c.name,
          kind === "text" ? "hash" : "voice",
          () => openRoom(c),
          room?.kind && room.id === c.id,
        );
        badge(b, c.unread);
        if (c.web_participants?.length) b.append(el("small", "", c.web_participants.length + " 人"));
        nodes.push(b);
      }
    }
  }
  nodes.push(heading("好友私信", () => addFriend()));
  if (!friends.length) nodes.push(row("添加好友", "invite", () => addFriend()));
  for (const f of friends) {
    const b = row(f.name, null, () => personAction(f), room && !room.kind && room.id === f.id);
    b.prepend(avatar(f, true));
    badge(b, f.unread);
    if (f.status !== "friend") b.append(el("small", "", f.status === "incoming" ? "待接受" : "已申请"));
    nodes.push(b);
  }
  call.incoming(friends);
  switchRows($("channels"), nodes, ".selected");
  $("members").hidden = $("people").hidden = !server();
  $("members").replaceChildren(...roster());
  if (room) updateComposer();
}
async function loadNav(requested) {
  const [s, f] = await Promise.all([api("servers"), api("friends")]);
  const id = requested === undefined ? s.items[0]?.id || 0 : s.items.find((x) => x.id === requested)?.id || 0;
  const [c, m] = id
    ? await Promise.all([api("channels", { server: id }), api("members", { server: id })])
    : [{}, {}];
  return { id, s, f, c, m };
}
function installNav({ id, s, f, c, m }) {
  servers = s.items;
  friends = f.items;
  channels = c.items || [];
  call.syncChannelName(channels);
  members = m.items || [];
  groups = m.groups || [];
  serverId = id;
  Object.assign(me, f.me, { online: true });
  pruneDrafts();
}
async function refreshNav() {
  const seq = ++navVersion;
  const next = await loadNav(serverId);
  if (seq !== navVersion) return;
  const previousRights = server()?.permissions;
  installNav(next);
  const active = room?.kind && channels.find((c) => c.id === room.id);
  if (active) room.voice_restrictions = active.voice_restrictions;
  if (active && active.name !== room.name) {
    room.name = active.name;
    $("title").querySelector("span").textContent = active.name;
    const intro = feed.querySelector(".intro h2 span");
    if (intro) intro.textContent = active.name;
  }
  if (
    room &&
    !(room.kind ? channels : friends.filter((x) => x.status === "friend")).some((x) => x.id === room.id)
  ) {
    close();
    openInbox();
    notice("当前对话已不可访问");
  }
  drawNav();
  if (room?.kind && previousRights !== server()?.permissions) {
    close();
    await refreshFeed();
  }
  loadAvatars([me, ...members, ...friends]).catch(() => {});
}
function drawer(show) {
  $("shell").classList.toggle("drawer", show);
}
function updateSend() {
  $("send").disabled = draft.readOnly || (!draft.value.trim() && !drafts.get(key())?.file);
}
function remember() {
  if (!room || view.around || pending.has(key())) return;
  const id = key(),
    old = drafts.get(id) || {};
  updateSend();
  if (draft.value === old.text) return;
  if (!draft.value && !old.reply && !old.file && !old.missing) drafts.delete(id);
  else drafts.set(id, { ...old, text: draft.value, nonce: undefined });
  persist();
}
function updateComposer() {
  const sending = pending.has(key());
  const writable = can(1) && !view.around;
  draft.readOnly = !writable || sending;
  $("smile").disabled = draft.readOnly;
  updateSend();
  $("attach").disabled = draft.readOnly || !can(2);
  $("attach").title = can(2) ? "上传附件" : "当前身份组不能上传附件";
  draft.placeholder = !writable
    ? "当前频道仅可阅读"
    : view.thread
      ? "回复讨论串"
      : (room.kind ? "发消息到 " : "发消息给 ") + room.name;
  const join = room.kind && $("voice").firstElementChild;
  if (join) {
    join.disabled = !can(8);
    join.title = can(8) ? "加入网页通话" : "当前身份组不能加入通话";
  }
}
draft.oninput = remember;
let watcher;
async function watchRoom(signal) {
  let version;
  while (!signal.aborted) {
    try {
      const update = await api("watch", { ...scope(), version }, false, signal);
      if (signal.aborted) return;
      if (version !== update.version) {
        await refreshFeed(!version);
        version = update.version;
      }
    } catch (e) {
      if (signal.aborted) return;
      $("status").textContent = e.message;
      await new Promise((resolve) => setTimeout(resolve, 2500));
    }
  }
}
const covers = {
  all: ["全部消息", "跨社区查找频道消息与私信。", "#464788", "chat"],
  unread: ["未读消息", "从上次读到的位置继续。", "#255393", "inbox"],
  replies: ["回复我的", "回到有人回应你的对话。", "#087066", "reply"],
  saved: ["我的收藏", "重温你标记过的消息。", "#983762", "saved"],
  files: ["共享文件", "按文件名、社区或发送者查找。", "#905228", "file"],
  pinned: ["置顶消息", "查看频道里置顶的内容。", "#64419d", "pinned"],
};
function inboxArt(filter) {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 240 128");
  svg.setAttribute("aria-hidden", "true");
  const tones = ["#ffce91", "#ff9eb6", "#93f3de", "#bec4ff", "#fff"];
  function shape(tag, attrs, delay) {
    const part = document.createElementNS(svg.namespaceURI, tag);
    for (const [name, value] of Object.entries(attrs)) part.setAttribute(name, value);
    part.style.animationDelay = delay + "ms";
    svg.append(part);
  }
  if (filter === "unread") {
    for (let x = -16; x <= 16; x++) {
      const h = 4 + (48 - 2.7 * Math.abs(x)) * Math.abs(Math.sin(x * 0.6 + 1));
      shape(
        "rect",
        { x: 117 + x * 7, y: 64 - h, width: 5, height: h * 2, rx: 3, fill: tones[Math.floor((x + 16) / 7)] },
        Math.abs(x) * 17,
      );
    }
  } else if (filter === "saved" || filter === "files") {
    for (let i = 0; i < 4; i++) {
      const x = 20 + 35 * i,
        y = 43 - 10 * i;
      shape(
        "rect",
        { x, y, width: 92, height: 72, rx: 12, fill: tones[i], "fill-opacity": 0.76, stroke: "#ffffff99" },
        i * 70,
      );
      if (filter === "files")
        for (let j = 0; j < 3; j++)
          shape(
            "rect",
            { x: x + 12, y: y + 16 + j * 12, width: j === 2 ? 20 : 48, height: 4, rx: 2, fill: "#fff" },
            i * 70 + 120,
          );
      else shape("path", { d: `M${x + 13} ${y}h18v30l-9-7-9 7Z`, fill: "#fff" }, i * 70 + 110);
    }
  } else {
    for (let i = 1; i <= 3; i++)
      shape("circle", { cx: 120, cy: 64, r: 19 * i, fill: "none", stroke: "#ffffff45" }, i * 40);
    for (let i = 0; i < 10; i++) {
      const angle = 2.4 * i,
        r = ((i % 3) + 1) * 19;
      const cx = 120 + r * Math.cos(angle),
        cy = 64 + r * Math.sin(angle);
      if (filter === "replies")
        shape(
          "line",
          { x1: 120, y1: 64, x2: cx, y2: cy, stroke: "#ffffff80", "stroke-dasharray": "2 3" },
          i * 24,
        );
      shape("circle", { cx, cy, r: 3 + (i % 5), fill: tones[i % 5] }, i * 24);
    }
    shape("circle", { cx: 120, cy: 64, r: 12, fill: "#fff" }, 0);
    shape("circle", { cx: 120, cy: 64, r: 5, fill: covers[filter][2] }, 100);
  }
  return svg;
}
function drawCover(filter) {
  const cover = $("inboxCover");
  if (cover.dataset.filter === filter) return;
  cover.dataset.filter = filter;
  const [title, caption, color, glyph] = covers[filter];
  cover.style.backgroundColor = color;
  cover.replaceChildren(
    el(
      "div",
      "coverCopy",
      el("div", "coverTag", icon(glyph, 16), "跨社区搜索"),
      el("h2", "", title),
      el("p", "", caption),
    ),
    inboxArt(filter),
  );
}
function select(next, mode) {
  selectionVersion++;
  watcher?.abort();
  room = next;
  view = mode;
  readId = latest = 0;
  lastPage = "";
  pageVersion++;
  drawer(false);
  feed.replaceChildren();
  $("jump").hidden = true;
  $("voice").replaceChildren();
  if (room?.kind === "voice")
    $("voice").append(btn("加入网页通话", "voice", () => call.join(room), "link", "加入网页通话"));
  if (room && !room.kind)
    $("voice").append(
      btn("呼叫好友", "voice", () => call.join(room), "link", "呼叫好友"),
      textBtn("移除好友", () => settings.unfriend(room), "danger"),
    );
  $("context").hidden = true;
  $("filters").hidden = !view.filter;
  $("composer").hidden = !room || !!view.around;
  $("title").replaceChildren(
    icon(room ? (room.kind ? (room.kind === "voice" ? "voice" : "hash") : "chat") : "inbox", 22),
    el("span", "truncate", room?.name || "收件箱"),
  );
  draft.value = room ? drafts.get(key())?.text || "" : "";
  $("extras").replaceChildren();
  if (room) {
    renderExtras();
    if (view.thread || view.around || view.before) {
      $("context").hidden = false;
      const actions = [
        el("span", "stretch", view.thread ? "讨论串" : view.around ? "消息上下文" : "历史消息"),
      ];
      if (view.unread && view.around)
        actions.push(
          textBtn("读到这里", async () => {
            const current = view;
            await api("mark_read", { ...scope(), id: view.around });
            if (view === current) openInbox(view.back.filter, view.back);
            await refreshNav();
          }),
        );
      if (view.back) actions.push(textBtn("返回结果", () => openInbox(view.back.filter, view.back)));
      actions.push(textBtn("回到最新", () => openRoom(room)));
      $("context").replaceChildren(...actions);
    }
  } else {
    $("query").value = view.query || "";
    drawCover(view.filter);
    switchRows(
      $("tabs"),
      Object.entries(filters).map(([id, name]) =>
        textBtn(name, () => openInbox(id, { query: $("query").value }), view.filter === id ? "active" : ""),
      ),
      ".active",
    );
  }
  drawNav();
  if (room && !view.around && !view.before) {
    watcher = new AbortController();
    watchRoom(watcher.signal);
  } else refreshFeed(true).catch((e) => notice(e.message));
}
function openRoom(next, mode = {}) {
  if (!next) return;
  if (!next.kind) {
    serverId = 0;
    channels = [];
    members = [];
    navVersion++;
  }
  select(next, mode);
}
function openInbox(filter = "unread", opts = {}) {
  select(null, { ...opts, filter });
}
async function openServer(id, target, mode = {}) {
  // Keep the current room, draft and watcher usable until the switch succeeds.
  // A later user selection wins, even if a background refresh finishes first.
  const opening = ++selectionVersion;
  const snapshot = await loadNav(id);
  if (selectionVersion !== opening) return;
  navVersion++;
  installNav(snapshot);
  const next = target
    ? channels.find((c) => c.id === target)
    : channels.find((c) => c.kind === "text") || channels[0];
  if (next) openRoom(next, mode);
  else openInbox();
  loadAvatars([me, ...members, ...friends]).catch(() => {});
}
function nearEnd() {
  return feed.scrollHeight - feed.scrollTop - feed.clientHeight < 36;
}
let latest = 0;
async function markRead() {
  if (
    !room ||
    !latest ||
    view.thread ||
    view.before ||
    view.around ||
    document.hidden ||
    !document.hasFocus() ||
    !nearEnd() ||
    $("modal").open ||
    $("shell").classList.contains("drawer") ||
    latest <= readId
  )
    return;
  const current = view;
  readId = latest;
  try {
    await api("mark_read", { ...scope(), id: latest });
    await refreshNav();
  } catch {
    if (current === view) readId = 0;
  }
}
$("jump").prepend(icon("down", 16));
$("jump").onclick = () =>
  feed.scrollTo({
    top: feed.scrollHeight,
    behavior: root.classList.contains("still") ? "auto" : "smooth",
  });
function updateJump() {
  $("jump").hidden = !room || nearEnd();
}
feed.onscroll = () => {
  updateJump();
  markRead();
};
new ResizeObserver(updateJump).observe(feed);
window.addEventListener("focus", () => markRead());
function empty(image, title, description, ...actions) {
  return el(
    "div",
    "empty",
    el("div", "symbol", icon(image, 28)),
    el("h2", "", title),
    el("p", "", description),
    el("div", "", ...actions),
  );
}
const dayOptions = { month: "long", day: "numeric", weekday: "short" };
const shortDay = new Intl.DateTimeFormat("zh-CN", dayOptions);
const fullDay = new Intl.DateTimeFormat("zh-CN", { ...dayOptions, year: "numeric" });
const timeOfDay = new Intl.DateTimeFormat("zh-CN", { hour: "2-digit", minute: "2-digit", hour12: false });
function date(time) {
  const d = new Date(time * 1000);
  return (d.getFullYear() === new Date().getFullYear() ? shortDay : fullDay).format(d);
}
const clock = (t) => timeOfDay.format(t * 1000);
function result(m) {
  const line = btn(
    "定位消息 " + m.id,
    null,
    async () => {
      const mode = { around: m.id, unread: m.unread, back: view };
      if (m.server) await openServer(m.server, m.target, mode);
      else
        openRoom(
          friends.find((f) => f.id === m.target),
          mode,
        );
    },
    "result",
  );
  const source = m.server ? m.community + " / # " + m.source : "私信 / " + m.source;
  line.append(
    avatar(m),
    el(
      "div",
      "stretch",
      el("div", "source truncate", source),
      el("div", "author", el("strong", "", m.name), el("time", "", date(m.time) + " " + clock(m.time))),
      el("div", "body truncate", m.text || m.filename || ""),
    ),
  );
  if (m.unread) line.append(el("small", "source", "未读"));
  return line;
}
function inboxItems({ items, more }) {
  if (!servers.length && !friends.length && !view.query) {
    return [
      empty(
        "people",
        "欢迎来到 4dm",
        "创建一个社区，或通过朋友分享的邀请码加入。",
        textBtn("创建或加入社区", addServer, "primary"),
        textBtn("添加好友", () => addFriend()),
      ),
    ];
  }
  const list = items.map(result);
  if (!items.length)
    list.push(
      empty(
        "inbox",
        view.filter === "unread" && !view.query ? "未读消息已清空" : "没有找到消息",
        "可以换个关键词，或查看其他分类。",
        textBtn("查看全部消息", () => openInbox("all")),
      ),
    );
  if (view.before) list.unshift(textBtn("回到第一页", () => openInbox(view.filter, { query: view.query })));
  if (more)
    list.push(
      textBtn("更早的结果", () => openInbox(view.filter, { query: view.query, before: items.at(-1).id })),
    );
  return list;
}
async function download(file) {
  const { data, filename } = await api("download", { file });
  const a = el("a");
  a.download = filename;
  a.href = URL.createObjectURL(
    new Blob([Uint8Array.from(atob(data), (c) => c.charCodeAt(0))], { type: "application/octet-stream" }),
  );
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 30000);
}
function updateExtras(change) {
  if (!room || pending.has(key())) return;
  drafts.set(key(), { text: draft.value, ...drafts.get(key()), ...change, nonce: undefined });
  persist();
  renderExtras();
}
function renderExtras() {
  const { reply, file, missing } = drafts.get(key()) || {};
  const list = [];
  for (const [k, text] of [
    ["reply", reply && "回复 " + reply.name + "　" + (reply.text || reply.filename)],
    ["file", file?.name],
    ["missing", missing && "请重新选择附件或取消　" + missing],
  ]) {
    if (text)
      list.push(
        el(
          "div",
          "line",
          el("span", "stretch truncate", text),
          btn("取消", "close", () => updateExtras({ [k]: null })),
        ),
      );
  }
  if (pending.has(key())) list.push(el("small", "source", "发送中…"));
  $("extras").replaceChildren(...list);
  updateSend();
}
async function change(op, m, params = {}) {
  const mode = view;
  await api(op, { ...scope(), id: m.id, ...params });
  close();
  if (view === mode) await refreshFeed();
}
const react = (m, emoji) =>
  change("set_reaction", m, { emoji, active: !m.reactions.find((r) => r.emoji === emoji)?.mine });
function emojis(fn) {
  return el("div", "emojis", ...info.reactions.map((e) => textBtn(e, () => fn(e), "")));
}
function replyTo(m) {
  if (view.around) openRoom(room);
  updateExtras({ reply: m });
  draft.focus();
}
function tools(m) {
  const nodes = [
    ...(can(4) ? [emojis((emoji) => react(m, emoji))] : []),
    ...(can(1)
      ? [
          row("回复", "reply", () => {
            close();
            replyTo(m);
          }),
        ]
      : []),
    row("展开讨论串", "chat", () => {
      close();
      openRoom(room, { thread: m.id, back: view.back });
    }),
    row(m.saved ? "取消收藏" : "收藏", "saved", () => change("set_bookmark", m, { active: !m.saved })),
  ];
  if (room.kind && server()?.permissions & 32)
    nodes.push(
      row(m.pinned ? "取消置顶" : "置顶", "pinned", () => change("set_pin", m, { active: !m.pinned })),
    );
  if (m.sender === me.id && can(1))
    nodes.push(
      row("编辑消息", "edit", () =>
        promptForm("保存修改", "消息正文", (text) => change("edit_message", m, { text }), m.text, true),
      ),
    );
  if (m.sender === me.id || (room.kind && server()?.permissions & 64))
    nodes.push(
      row("删除消息", "trash", () =>
        modal(
          "确认删除消息？",
          el("p", "", m.text.slice(0, 100) || m.filename),
          textBtn("永久删除", () => change("delete_message", m), "danger"),
        ),
      ),
    );
  modal("消息操作", ...nodes);
}
function message(m, people) {
  const person = people.get(m.sender) || {
    id: m.sender,
    name: m.name,
  };
  const head = el(
    "div",
    "author",
    el("strong", "", m.name),
    el("time", "", clock(m.time) + (m.edited_at ? " · 已编辑" : "")),
  );
  if (m.saved) head.append(icon("saved", 14));
  if (m.pinned) head.append(icon("pinned", 14));
  const content = el("div", "stretch", head);
  if (m.reply) {
    const r = m.reply;
    const q = btn(
      "查看引用",
      "reply",
      () => openRoom(room, { around: r.id, back: view.back }),
      "quote",
      el("span", "truncate", r.deleted ? "原消息已删除" : r.name + "　" + r.text),
    );
    q.disabled = !!r.deleted;
    content.append(q);
  }
  if (m.text) content.append(el("div", "body", m.text));
  if (m.file)
    content.append(
      btn("下载 " + m.filename, "file", () => download(m.file), "file", el("span", "truncate", m.filename)),
    );
  if (m.reactions.length)
    content.append(
      el(
        "div",
        "reactions",
        ...m.reactions.map((r) =>
          Object.assign(
            textBtn(r.emoji + " " + r.count, () => react(m, r.emoji), r.mine ? "active" : ""),
            { disabled: !r.mine && !can(4) },
          ),
        ),
      ),
    );
  if (m.reply_count && !view.thread)
    content.append(
      btn(
        "展开讨论串",
        "chat",
        () => openRoom(room, { thread: m.id, back: view.back }),
        "thread",
        m.reply_count + " 条回复",
      ),
    );
  return el(
    "article",
    view.around === m.id ? "focus" : "",
    avatar(person),
    content,
    el(
      "div",
      "message-actions",
      btn("消息操作", "more", () => tools(m), "more"),
      ...(can(1) ? [btn("快捷回复", "reply", () => replyTo(m), "quick-reply")] : []),
    ),
  );
}
const articleKeys = new WeakMap();
function historyItems(items) {
  const nodes = [];
  if (items.length === 100)
    nodes.push(textBtn("更早的消息", () => openRoom(room, { ...view, before: items[0].id })));
  else if (!view.around && !view.thread) {
    const voice = room.kind === "voice";
    const intro = el(
      "div",
      "intro",
      el(
        "h2",
        "",
        icon(voice ? "voice" : room.kind ? "hash" : "chat", 25),
        el("span", "truncate", room.name),
      ),
      el(
        "p",
        "",
        voice
          ? "网页版独立通话 · 加入后默认关闭麦克风和摄像头"
          : room.kind
            ? "这里是频道的起点。"
            : "你们的私信从这里开始。",
      ),
    );
    if (!items.length && server()?.invite)
      intro.append(btn("邀请好友", "invite", invite, "link", "邀请好友"));
    nodes.push(intro);
  } else if (!items.length) nodes.push(empty("chat", "消息已移除", "返回原对话查看其他消息。"));

  const people = new Map([...friends, ...members, me].map((u) => [u.id, u]));
  const existing = new Map([...feed.querySelectorAll("article")].map((a) => [Number(a.dataset.mid), a]));
  let last = "";
  for (const m of items) {
    const today = date(m.time);
    if (last !== today) nodes.push(el("div", "date", today));
    last = today;
    const key = JSON.stringify([m, avatars.get(people.get(m.sender)?.avatar), can(1), can(4)]);
    let article = existing.get(m.id);
    if (!article || articleKeys.get(article) !== key) {
      article = message(m, people);
      article.dataset.mid = m.id;
      articleKeys.set(article, key);
    }
    nodes.push(article);
  }
  return nodes;
}
function renderHistory(items) {
  // Leave unchanged articles attached so keyboard focus and text selections
  // survive incoming posts, edits and reactions elsewhere in the conversation.
  const nodes = historyItems(items);
  const keep = new Set(nodes);
  for (const child of [...feed.children]) if (!keep.has(child)) child.remove();
  for (const [i, node] of nodes.entries()) {
    if (node !== feed.children[i]) feed.insertBefore(node, feed.children[i] || null);
  }
}
async function refreshFeed(first = false) {
  if (!room && !view.filter) return;
  const seq = ++pageVersion;
  const { around, before, thread, query, filter } = view;
  const data = room
    ? await api("messages", { ...scope(), around, before, thread })
    : await api("inbox", { query, filter, before });
  if (seq !== pageVersion) return;
  const signature = JSON.stringify([data, server()?.permissions]);
  if (signature === lastPage && !first) {
    await markRead();
    return;
  }
  const bottom = nearEnd(),
    scroll = feed.scrollTop;
  const top = feed.getBoundingClientRect().top;
  const anchor =
    room &&
    !first &&
    !bottom &&
    [...feed.querySelectorAll("article")].find((a) => a.getBoundingClientRect().bottom > top);
  const at = anchor && anchor.getBoundingClientRect().top;
  const entering = !lastPage;
  if (room) renderHistory(data.items);
  else feed.replaceChildren(...inboxItems(data));
  if (entering) {
    animate(feed, [
      { transform: "translateY(10px)", opacity: 0.25 },
      { transform: "none", opacity: 1 },
    ]);
  } else if (room && (first || bottom) && data.items.at(-1)?.id > latest) {
    const newest = feed.querySelector("article:last-child");
    if (newest)
      animate(newest, [
        { opacity: 0.3, transform: "translateY(12px)" },
        { opacity: 1, transform: "none" },
      ]);
  }
  lastPage = signature;
  latest = room ? data.items.at(-1)?.id || 0 : 0;
  if (first && around) feed.querySelector(".focus")?.scrollIntoView({ block: "center" });
  else if (room && (first || bottom)) feed.scrollTop = feed.scrollHeight;
  else {
    feed.scrollTop = first ? 0 : scroll;
    if (anchor) {
      const same = feed.querySelector('[data-mid="' + anchor.dataset.mid + '"]');
      if (same) feed.scrollTop += same.getBoundingClientRect().top - at;
    }
  }
  updateJump();
  await markRead();
}
function encode(file) {
  return new Promise((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result.split(",")[1]);
    reader.onerror = () => reject(Error("无法读取附件"));
    reader.readAsDataURL(file);
  });
}
$("file").onchange = () => {
  const file = $("file").files[0];
  $("file").value = "";
  if (!file) return;
  attach(file);
};
function attach(file) {
  if (!room || draft.readOnly || !can(2)) return notice("当前无法上传附件");
  if (file.size > 8 * 1024 * 1024) return notice("附件不能超过 8 MiB");
  updateExtras({ file, missing: null });
}
document.addEventListener("dragover", (e) => {
  if (e.dataTransfer.types.includes("Files")) e.preventDefault();
});
document.addEventListener("drop", (e) => {
  if (!e.dataTransfer.types.includes("Files")) return;
  e.preventDefault();
  if ($("modal").open || $("shell").hidden) return;
  if (e.dataTransfer.files.length !== 1) return notice("一次只能发送一个附件");
  attach(e.dataTransfer.files[0]);
});
draft.addEventListener("paste", (e) => {
  if (!e.clipboardData.files.length) return;
  e.preventDefault();
  if (e.clipboardData.files.length !== 1) return notice("一次只能发送一个附件");
  attach(e.clipboardData.files[0]);
});
$("composer").onsubmit = action(async (e) => {
  e.preventDefault();
  if (!room || pending.has(key()) || view.around || !can(1)) return;
  remember();
  const id = key(),
    state = drafts.get(id);
  if (!state) return;
  const { text = "", reply, file, missing } = state;
  if (missing) return notice("请重新选择附件，或点取消后仅发送文字");
  if (!text.trim() && !file) return;
  if (file && !can(2)) return notice("请先移除附件");
  if (new TextEncoder().encode(text.trim()).length > 8192) return notice("正文超过 8192 字节，请分段发送");
  const params = { ...scope(), text, reply_to: reply?.id || view.thread };
  if (info.send_receipts) {
    params.nonce = state.nonce ??= newNonce();
    persist();
  }
  pending.add(id);
  updateComposer();
  renderExtras();
  try {
    if (file) Object.assign(params, { filename: file.name, data: await encode(file) });
    try {
      await api("send", params);
    } catch (error) {
      if (!error.transient || !params.nonce) throw error;
      await new Promise((resolve) => setTimeout(resolve, 550));
      await api("send", params);
    }
    drafts.delete(id);
    persist();
    if (room && key() === id) {
      animate(
        $("send").firstElementChild,
        [
          { transform: "none" },
          { transform: "translate(22px,-6px)", opacity: 0, offset: 0.45 },
          { transform: "translate(-18px,5px)", opacity: 0, offset: 0.46 },
          { transform: "none", opacity: 1 },
        ],
        380,
      );
      draft.value = "";
      if (!view.around) draft.focus();
      if (view.before) openRoom(room, { thread: view.thread, back: view.back });
      else await refreshFeed(!view.around).catch(() => notice("消息已发送，正在等待同步"));
    }
  } finally {
    pending.delete(id);
    if (room && key() === id) {
      updateComposer();
      renderExtras();
    }
  }
});
draft.onkeydown = (e) => {
  if (e.key === "Enter" && !e.shiftKey && !e.isComposing && !matchMedia("(pointer:coarse)").matches) {
    e.preventDefault();
    $("composer").requestSubmit();
  }
};
$("find").onsubmit = (e) => {
  e.preventDefault();
  openInbox(view.filter, { query: $("query").value });
};
function search() {
  openInbox("all");
  $("query").focus();
}
document.addEventListener("keydown", (e) => {
  if ($("modal").open) return;
  if (e.key === "Escape" && !e.isComposing) {
    if ($("shell").classList.contains("drawer")) drawer(false);
    else if (room && !view.around && drafts.get(key())?.reply) {
      updateExtras({ reply: null });
      draft.focus();
    } else if (view.back) openInbox(view.back.filter, view.back);
    else if (room) openRoom(room);
  }
  if (me && (e.ctrlKey || e.metaKey) && ["i", "k"].includes(e.key.toLowerCase())) {
    e.preventDefault();
    if (e.key.toLowerCase() === "k") search();
    else openInbox();
  }
});
wire("add", "add", addServer);
wire("menu", "menu", () => drawer(true));
wire("search", "search", search, "搜索　Ctrl K");
wire("invite", "invite", invite);
wire("manage", "shield", () => settings.manage(server(), groups, channels));
wire("editChannel", "edit", () => settings.editForm("edit_channel", server(), room));
$("myAvatar").onclick = () => settings.avatar(me, info.account_controls);
wire("people", "people", () =>
  matchMedia("(max-width:1050px)").matches
    ? modal("社区成员", ...roster())
    : $("shell").classList.toggle("collapsed"),
);
wire("logout", "exit", async () => {
  await call.leave();
  await api("logout");
  reset();
});
wire("attach", "file", () => $("file").click());
wire("smile", "smile", () =>
  modal(
    "插入表情",
    emojis((e) => {
      draft.setRangeText(e, draft.selectionStart, draft.selectionEnd, "end");
      remember();
      close();
      draft.focus();
    }),
  ),
);
$("send").append(icon("send", 18));
$("home").onclick = () => {
  serverId = 0;
  members = [];
  channels = [];
  navVersion++;
  openInbox();
};
$("shade").onclick = () => drawer(false);
function pendingInvite() {
  const match = location.hash.match(/^#join=([a-f0-9]{32}|[a-z0-9_-]{4,24})$/i);
  if (match && me) join(match[1]);
}
window.addEventListener("hashchange", pendingInvite);
document.addEventListener("visibilitychange", () => {
  if (!document.hidden && me) sync.tick = 0;
});
async function sync() {
  try {
    if (!document.hidden) {
      if (!sync.tick || sync.tick % 4 === 0) {
        await refreshNav();
        $("status").textContent = "在线";
      }
      if (!view.before && !view.around && sync.tick % (view.filter ? 4 : 30) === 0) await refreshFeed();
      sync.tick = (sync.tick || 0) + 1;
    }
  } catch {
    $("status").textContent = "连接中断，重试中";
    sync.tick = 0;
  }
  setTimeout(sync, 2100);
}
async function enter() {
  await openServer();
  $("gate").hidden = true;
  $("shell").hidden = false;
  sync.tick = 1;
  setTimeout(sync, 2100);
  pendingInvite();
}
async function start() {
  try {
    info = await api("hello");
    $("switchAuth").hidden = !info.registration;
    if (me) {
      restore();
      await enter();
    }
  } catch (e) {
    $("authError").textContent = e.message;
  }
}
start();
