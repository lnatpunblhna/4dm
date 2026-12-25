mod audio;
mod chat;
mod collections;
mod groups;
mod inbox;
mod motion;
mod preferences;
mod shortcuts;
use preferences::Section;
mod profiles;
mod station;
mod studio;
use station::{Station, entrance};
mod updates;
use chat::{History, unread, unread_badge};
use collections::Collection;
use fourdm_server::social::{permissions as perm, voice_rules};
mod voice;
use super::*;
use crate::call::Command;
use crate::{call::Call, client::Client};
use base64::{Engine, engine::general_purpose::STANDARD};
#[cfg(windows)]
use fourdm_extensions::Overlay;
use fourdm_extensions::Plugins;
use serde_json::{Value as V, json};
use std::path::PathBuf;

type Id = i64;
fn id(x: &V) -> Id {
    x["id"].as_i64().unwrap_or(0)
}
fn st(x: &V, k: &str) -> String {
    x[k].as_str().unwrap_or_default().into()
}
fn find(items: &[V], n: Id) -> &V {
    items.iter().find(|x| id(x) == n).unwrap_or(&V::Null)
}
fn take_list(reply: &mut V, field: &str) -> Vec<V> {
    reply
        .get_mut(field)
        .and_then(V::as_array_mut)
        .map(std::mem::take)
        .unwrap_or_default()
}
fn list(mut reply: V) -> Vec<V> {
    take_list(&mut reply, "items")
}
fn value(v: &Entity<InputState>, cx: &App) -> String {
    v.read(cx).value().trim().to_string()
}
fn clear(v: &Entity<InputState>, win: &mut Window, cx: &mut Context<Desk>) {
    v.update(cx, |s, cx| s.set_value("", win, cx));
}
fn focus(v: &Entity<InputState>, win: &mut Window, cx: &mut Context<Desk>) {
    v.update(cx, |s, cx| s.focus(win, cx));
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Address,
    Login,
    Register,
    Home,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Dialog {
    Community,
    EditCommunity(Id),
    EditChannel(Id),
    Join,
    Channel,
    Voice,
    Friend,
    Settings,
    Password,
    Emoji,
    Search,
    Inbox,
    Message(Id),
    Edit(Id),
    Sharing,
    Sound,
    Device(bool),
    Volume(Id),
    Invite,
    Groups(Option<Id>),
    Group(Id),
    Member(Id),
    Confirm(&'static str, Id),
}
#[derive(Default)]
struct Data {
    portraits: profiles::Portraits,
    servers: Vec<V>,
    channels: Vec<V>,
    members: Vec<V>,
    groups: Vec<V>,
    friends: Vec<V>,
    messages: Vec<V>,
    server: Id,
    target: Id,
}
impl Data {
    fn load(
        c: &Client,
        mut server: Id,
        mut target: Id,
        page: V,
        read: Option<Id>,
        portraits: profiles::Portraits,
    ) -> Result<Self, String> {
        let requested = target;
        let mut groups = vec![];
        if let Some(mid) = read {
            let mut req = Self::conversation(server, target, "mark_read");
            req["id"] = json!(mid);
            // A concurrently deleted message must not prevent a roster refresh.
            let _ = c.rpc(req);
        }
        let servers = list(c.rpc(json!({"op":"servers"}))?);
        let mut contacts = c.rpc(json!({"op":"friends"}))?;
        let friends = take_list(&mut contacts, "items");
        let (mut channels, mut members) = (vec![], vec![]);
        if server > 0 && find(&servers, server).is_null() {
            server = 0;
            target = 0;
        }
        if server > 0 {
            channels = list(c.rpc(json!({"op":"channels","server":server}))?);
            let mut roster = c.rpc(json!({"op":"members","server":server}))?;
            groups = take_list(&mut roster, "groups");
            members = list(roster);
            if target == 0 || find(&channels, target).is_null() {
                target = channels.first().map(id).unwrap_or_default();
            }
        } else if find(&friends, target)["status"] != "friend" {
            target = 0;
        }
        let messages = if target > 0 {
            let req = if target == requested {
                page
            } else {
                Self::conversation(server, target, "messages")
            };
            list(c.rpc(req)?)
        } else {
            vec![]
        };
        let portraits = profiles::load(
            c,
            portraits,
            friends
                .iter()
                .chain(&members)
                .chain(std::iter::once(&contacts["me"])),
        )?;
        Ok(Self {
            portraits,
            servers,
            channels,
            members,
            groups,
            friends,
            messages,
            server,
            target,
        })
    }
    fn conversation(server: Id, target: Id, op: &str) -> V {
        if server > 0 {
            json!({"op":op,"channel":target})
        } else {
            json!({"op":op,"user":target})
        }
    }
    fn community(&self) -> &V {
        find(&self.servers, self.server)
    }
    fn channel(&self) -> &V {
        find(
            if self.server > 0 {
                &self.channels
            } else {
                &self.friends
            },
            self.target,
        )
    }
    fn can(&self, bit: i64) -> bool {
        let community = self.community();
        let fallback = if matches!(community["role"].as_str(), Some("owner" | "admin")) {
            perm::ALL
        } else {
            perm::MEMBER
        };
        community["permissions"].as_i64().unwrap_or(fallback) & bit != 0
    }
    fn groups_enabled(&self) -> bool {
        self.community()["role"] == "owner" && self.community()["permissions"].is_number()
    }
}

pub struct Desk {
    close_settings: Entity<close::CloseSettings>,
    page: Page,
    client: Client,
    user: V,
    data: Data,
    address: Entity<InputState>,
    username: Entity<InputState>,
    password: Entity<InputState>,
    remember: bool,
    arg: Entity<InputState>,
    invite_code: Entity<InputState>,
    draft: Entity<InputState>,
    shortcuts: FocusHandle,
    keys: crate::keys::Keys,
    talk_delays: [Entity<component::slider::SliderState>; 2],
    file: Option<PathBuf>,
    avatars: [Picture; 4],
    station: Station,
    motion: motion::Motion,
    section: Section,
    incoming_message: Option<Id>,
    scroll: ScrollHandle,
    pages: Vec<Id>,
    history: History,
    inbox: inbox::Inbox,
    threads: bool,
    send_receipts: bool,
    collections: bool,
    profiles: bool,
    account_controls: bool,
    custom_invites: bool,
    community_edits: bool,
    voice_rules_supported: bool,
    voice_rules_draft: Option<i64>,
    password_fields: Option<[Entity<InputState>; 3]>,
    group_mask: i64,
    updates: updates::Updates,
    #[cfg(windows)]
    component: crate::ffmpeg::Download,
    #[cfg(windows)]
    share_after_install: Option<Instant>,
    // None until a compatible server has answered hello.
    registration: Option<bool>,
    direct_calls: bool,
    retired: Vec<Picture>,
    modal: Option<Dialog>,
    error: String,
    info: String,
    info_at: Instant,
    clear_inputs: bool,
    busy: bool,
    syncing: bool,
    rev: u64,
    refresh: Instant,
    online: bool,
    plugins: Plugins,
    plugin_error: String,
    #[cfg(windows)]
    overlay: Option<Overlay>,
    #[cfg(windows)]
    overlay_chat: bool,
    call: Option<Call>,
    frame: Option<Picture>,
    audio: audio::Panel,
    system_audio: bool,
    show_chat: bool,
}

impl Desk {
    pub fn new(win: &mut Window, cx: &mut Context<Self>) -> Self {
        let (saved, remembered) = settings::load();
        let address = cx.new(|cx| {
            InputState::new(win, cx)
                .placeholder("例如 192.168.1.8:47830")
                .default_value(saved)
        });
        let username = cx.new(|cx| InputState::new(win, cx).placeholder("用户名"));
        let password = cx.new(|cx| {
            InputState::new(win, cx)
                .masked(true)
                .placeholder("密码，至少 8 个字符")
        });
        let arg = cx.new(|cx| InputState::new(win, cx).placeholder("在此输入…"));
        let invite_code = cx.new(|cx| InputState::new(win, cx).placeholder("自定义邀请码（选填）"));
        let draft =
            cx.new(|cx| InputState::new(win, cx).placeholder("发送消息，或输入 /help 查看命令"));
        for (i, entity) in [&address, &username, &password, &arg, &draft, &invite_code]
            .into_iter()
            .enumerate()
        {
            let mut has_text = false;
            cx.subscribe_in(entity, win, move |s, input, event, win, cx| {
                if i == 4 && matches!(event, InputEvent::Change) {
                    // Only redraw the message list when send availability changes.
                    let ready = !input.read(cx).value().trim().is_empty();
                    if ready != has_text {
                        has_text = ready;
                        cx.notify();
                    }
                }
                if matches!(event, InputEvent::PressEnter { .. }) && !s.busy {
                    match i {
                        0 if s.page == Page::Address => s.authenticate(cx),
                        1 if s.page != Page::Home => focus(&s.password, win, cx),
                        2 if matches!(s.page, Page::Login | Page::Register) => s.authenticate(cx),
                        3 | 5 if s.modal.is_some() => s.submit(win, cx),
                        4 if s.modal.is_none() && s.page == Page::Home => s.send(win, cx),
                        _ => (),
                    }
                    cx.notify();
                }
            })
            .detach();
        }
        cx.observe_window_activation(win, |s, w, cx| {
            if !w.is_window_active() {
                s.keys.recording = None;
                s.release_key(None);
                cx.notify();
            }
        })
        .detach();
        let executor = cx.background_executor().clone();
        cx.spawn_in(win, async move |weak, cx| {
            let mut interval = 100;
            loop {
                executor.timer(Duration::from_millis(interval)).await;
                interval = match cx.update(|win, app| {
                    weak.update(app, |s, cx| {
                        s.tick(win, cx);
                        match &s.call {
                            Some(c) if c.live.source.is_some() => 15,
                            Some(_) => 20,
                            None => 100,
                        }
                    })
                }) {
                    Ok(Ok(ms)) => ms,
                    _ => break,
                };
            }
        })
        .detach();
        let sheet = image::load_from_memory(include_bytes!("../../assets/avatars.png")).unwrap();
        let side = sheet.width() / 2;
        let avatars = std::array::from_fn(|i| {
            picture(
                sheet
                    .crop_imm(
                        i as u32 % 2 * side + 6,
                        i as u32 / 2 * side + 6,
                        side - 12,
                        side - 12,
                    )
                    .thumbnail(128, 128),
            )
        });
        let mut plugin_error = String::new();
        let plugins = Plugins::load().unwrap_or_else(|e| {
            plugin_error = e;
            Plugins::default()
        });
        let keys = crate::keys::Keys::load();
        let mut s = Self {
            close_settings: close::install(win, cx),
            page: if settings::FIXED {
                Page::Login
            } else {
                Page::Address
            },
            station: Station::new(),
            motion: motion::Motion::default(),
            section: Section::Account,
            incoming_message: None,
            client: Client::default(),
            user: V::Null,
            data: Data::default(),
            address,
            username,
            password,
            remember: true,
            arg,
            invite_code,
            draft,
            shortcuts: cx.focus_handle(),
            talk_delays: shortcuts::delay_sliders(&keys.bindings, cx),
            keys,
            file: None,
            avatars,
            scroll: ScrollHandle::new(),
            pages: vec![],
            history: History::default(),
            inbox: inbox::Inbox::default(),
            threads: false,
            send_receipts: false,
            collections: false,
            profiles: false,
            account_controls: false,
            custom_invites: false,
            community_edits: false,
            voice_rules_supported: false,
            voice_rules_draft: None,
            password_fields: None,
            group_mask: perm::MEMBER,
            updates: updates::Updates::new(),
            #[cfg(windows)]
            component: Default::default(),
            #[cfg(windows)]
            share_after_install: None,
            registration: None,
            direct_calls: false,
            retired: vec![],
            modal: None,
            error: String::new(),
            info: String::new(),
            info_at: Instant::now(),
            clear_inputs: false,
            busy: false,
            syncing: false,
            rev: 0,
            refresh: Instant::now(),
            online: true,
            plugins,
            plugin_error,
            #[cfg(windows)]
            overlay: None,
            #[cfg(windows)]
            overlay_chat: false,
            call: None,
            frame: None,
            audio: audio::Panel::new(cx),
            system_audio: false,
            show_chat: true,
        };
        if settings::FIXED {
            focus(&s.username, win, cx);
            s.authenticate(cx);
        } else if remembered {
            s.authenticate(cx)
        } else {
            focus(&s.address, win, cx)
        }
        s
    }
    fn notify(&mut self, s: impl Into<String>) {
        self.info = s.into();
        self.info_at = Instant::now();
    }
    fn tick(&mut self, win: &mut Window, cx: &mut Context<Self>) {
        #[cfg(windows)]
        if self.section != Section::Screen || self.modal != Some(Dialog::Settings) {
            self.share_after_install = None;
        } else if self.component.progress.is_some() {
            cx.notify();
        }
        self.refresh_audio_panel(cx);
        if self.audio.studio.preview.is_some() {
            cx.notify();
        }
        self.poll_update(cx);
        for img in self.retired.drain(..) {
            let _ = win.drop_image(img);
        }
        // Keep window shortcuts reachable after a modal or chat pane closes.
        if self.page == Page::Home && !self.shortcuts.contains_focused(win, cx) {
            self.shortcuts.focus(win, cx);
        }
        if component::WindowExt::has_active_dialog(win, cx) {
            self.release_key(None);
        }
        self.poll_keys(cx);
        #[cfg(windows)]
        while let Some(mute) = self.overlay.as_ref().and_then(Overlay::poll_voice_key) {
            if mute {
                self.set_mic(false);
            } else {
                self.call_key(crate::keys::Action::Deaf, true);
            }
        }
        if let Some(call) = &mut self.call {
            let (dirty, note, mic_failed) = call.tick(&mut self.frame, win);
            if !call.live.allows(voice_rules::SCREEN | voice_rules::SYSTEM) {
                self.system_audio = false;
            }
            if !call.live.allows(voice_rules::SCREEN) && self.modal == Some(Dialog::Sharing) {
                self.modal = None;
            }

            if let Some(Dialog::Volume(id)) = self.modal
                && !call.live.people.contains_key(&id)
            {
                self.modal = None;
            }
            if !call.active() {
                self.call = None;
                if matches!(self.modal, Some(Dialog::Volume(_) | Dialog::Sharing)) {
                    self.modal = None;
                }
            }
            if mic_failed && self.audio.voice.mic {
                // The next join must not unexpectedly open a recovered input.
                self.audio.voice.mic = false;
                self.persist_voice();
            }
            if let Some(n) = note {
                self.notify(n);
            }
            if dirty || self.call.is_none() {
                self.update_overlay();
                cx.notify();
            }
        }
        if self.call.is_none()
            && let Some(old) = self.frame.take()
        {
            let _ = win.drop_image(old);
            cx.notify();
        }
        if !self.info.is_empty() && self.info_at.elapsed().as_secs() > 3 {
            self.info.clear();
            cx.notify();
        }
        if self.page == Page::Home
            && !self.syncing
            && !self.busy
            && self.refresh.elapsed().as_millis() > 1450
        {
            let read = self.read_through(win);
            self.load_data(read, cx);
        }
    }
    fn sync(&mut self, cx: &mut Context<Self>) {
        self.load_data(None, cx)
    }
    fn load_data(&mut self, read: Option<Id>, cx: &mut Context<Self>) {
        if self.page != Page::Home {
            return;
        }
        self.syncing = true;
        let (server, target, rev, client) = (
            self.data.server,
            self.data.target,
            self.rev,
            self.client.clone(),
        );
        let portraits = self.data.portraits.clone();
        let page = self
            .history
            .request(&self.data, &self.pages, self.at_bottom());
        let task = cx
            .background_executor()
            .spawn(async move { Data::load(&client, server, target, page, read, portraits) });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |s, cx| {
                if rev != s.rev {
                    return;
                }
                s.syncing = false;
                s.refresh = Instant::now();
                match result {
                    Ok(snapshot) => {
                        s.online = true;
                        if let Some(call) = &mut s.call
                            && call.server > 0
                            && call.server == snapshot.server
                            && let Some(name) =
                                find(&snapshot.channels, call.channel)["name"].as_str()
                            && call.name != name
                        {
                            call.name = name.to_owned();
                        }
                        let changed =
                            s.data.target != snapshot.target || s.data.server != snapshot.server;
                        let scroll = changed
                            || s.history.follow
                            || (s.at_bottom() && s.data.messages != snapshot.messages);
                        let previous = s.data.messages.last().map(id);
                        let newest = snapshot.messages.last().map(id);
                        if changed || previous != newest {
                            // Only animate an append at the live edge, never a history page.
                            s.incoming_message = newest.filter(|&mid| {
                                scroll
                                    && !changed
                                    && s.pages.is_empty()
                                    && !s.history.filtered()
                                    && s.history.focus.is_none()
                                    && previous.map_or(!s.history.follow, |last| mid > last)
                            });
                        }
                        s.history.follow = false;
                        if changed {
                            s.history.reset_view();
                            s.clear_inputs = true;
                            s.pages.clear();
                            s.file = None;
                            s.modal = None;
                        }
                        s.history.reconcile(&snapshot);
                        if s.modal == Some(Dialog::Inbox)
                            && !s.busy
                            && s.inbox.needs_refresh(&s.data, &snapshot)
                        {
                            s.fetch_inbox(cx);
                        }
                        s.inbox.reconcile(&snapshot);
                        s.install_data(snapshot);
                        if scroll
                            && let Some(mid) = s.history.resume.take().or(s.history.focus)
                            && let Some(index) = s.data.messages.iter().position(|m| id(m) == mid)
                        {
                            s.scroll.scroll_to_top_of_item(index.saturating_sub(2));
                        } else if scroll {
                            s.scroll.scroll_to_bottom();
                        }
                        s.update_overlay();
                    }
                    Err(e) => {
                        if e.contains("登录已过期") {
                            s.logout();
                        }
                        if s.online {
                            s.notify(e);
                        }
                        s.online = false;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn run(&mut self, req: V, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error.clear();
        let op = st(&req, "op");
        let resume = op == "hello" && self.remember && self.page != Page::Register;
        let client = self.client.clone();
        let file = if op == "send" {
            self.file.clone()
        } else {
            None
        };
        let task = cx.background_executor().spawn(async move {
            let mut req = req;
            if let Some(file) = file {
                if file.metadata().map_err(|_| "找不到文件")?.len() > 8 * 1024 * 1024 {
                    return Err("文件上限为 8 MiB".into());
                }
                let data = std::fs::read(&file).map_err(|_| "文件读取失败")?;
                req["filename"] = json!(file.file_name().unwrap_or_default().to_string_lossy());
                req["data"] = json!(STANDARD.encode(data));
            }
            let reply = client.rpc(req)?;
            let saved = if resume {
                crate::session::resume(&client)
            } else {
                None
            };
            Ok((reply, saved))
        });
        cx.spawn(async move |weak, cx| {
            let reply = task.await;
            let _ = weak.update(cx, |s, cx| {
                s.busy = false;
                match reply {
                    Err(e) => s.error = e,
                    Ok((v, saved)) => {
                        s.success(&op, v, cx);
                        if let Some(user) = saved
                            && s.page == Page::Login
                            && s.registration.is_some()
                            && s.remember
                        {
                            s.success("resume", user, cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn success(&mut self, op: &str, v: V, cx: &mut Context<Self>) {
        if op == "inbox" {
            if self.modal == Some(Dialog::Inbox) {
                self.inbox.install(v);
            }
            return;
        }
        self.modal = None;
        self.error.clear();
        self.clear_inputs = (op == "hello" && self.page == Page::Address)
            || matches!(
                op,
                "login"
                    | "resume"
                    | "register"
                    | "send"
                    | "create_server"
                    | "join_server"
                    | "create_channel"
                    | "leave_server"
                    | "delete_channel"
                    | "remove_friend"
            );
        if self.clear_inputs {
            if matches!(op, "create_server" | "join_server" | "create_channel") {
                self.save_draft(cx);
            }
            let thread = self.history.thread.filter(|_| op == "send");
            let from_inbox = self.history.from_inbox && thread.is_some();
            self.history.reset_view();
            self.history.thread = thread;
            self.history.from_inbox = from_inbox;
            self.file = None;
            self.pages.clear();
        }
        match op {
            "hello" => {
                self.history.enabled = v["message_tools"] == true;
                self.inbox.enabled = v["inbox"] == true;
                self.threads = v["threads"] == true;
                self.send_receipts = v["send_receipts"] == true;
                self.collections = v["message_collections"] == true;
                self.profiles = v["profiles"] == true;
                self.direct_calls = v["direct_calls"] == true;
                self.account_controls = v["account_controls"] == true;
                self.custom_invites = v["custom_invites"] == true;
                self.community_edits = v["community_edits"] == true;
                self.voice_rules_supported = v["voice_rules"] == true;
                if !["0.7.", "0.8.", "1.0."]
                    .iter()
                    .any(|prefix| st(&v, "version").starts_with(prefix))
                {
                    self.error = "请使用 0.7、0.8 或 1.0 版本服务端".into();
                    return;
                }
                if settings::save(&self.client.addr).is_err() {
                    self.notify("本次连接成功，但地址未能保存");
                }
                self.registration = Some(v["registration"] != false);
                if self.page != Page::Register || self.registration == Some(false) {
                    self.page = Page::Login;
                }
            }
            "login" | "register" | "resume" => {
                self.client.token = st(&v, "token");
                if op != "resume" {
                    if self.remember {
                        if crate::session::save(&self.client, &v).is_err() {
                            let _ = crate::session::forget(&self.client.addr);
                            self.notify("登录成功，系统未能保存登录状态");
                        }
                    } else if crate::session::forget(&self.client.addr).is_err() {
                        self.notify("无法清除本机保存的登录状态");
                    }
                }
                self.user = json!({"id":id(&v),"name":st(&v,"name")});
                self.audio.voice = settings::Voice::load(&self.client.addr, id(&v));
                self.page = Page::Home;
                self.online = true;
            }
            "create_server" | "join_server" => {
                self.data.channels.clear();
                self.data.members.clear();
                self.data.groups.clear();
                self.data.messages.clear();
                self.data.server = id(&v);
                self.data.target = 0;
            }
            "create_channel" => {
                self.data.messages.clear();
                self.data.target = id(&v);
            }
            "leave_server" => {
                if self
                    .call
                    .as_ref()
                    .is_some_and(|c| c.server == self.data.server)
                {
                    self.call = None;
                }
                self.install_data(Data::default());
                self.update_overlay();
            }
            "delete_channel" | "remove_friend" => {
                self.data.target = 0;
            }
            "edit_channel" => self.notify("频道设置已更新"),
            "edit_server" if v["invite"].is_null() => self.notify("社区名称已更新"),
            "rotate_invite" | "edit_server" => {
                cx.write_to_clipboard(ClipboardItem::new_string(st(&v, "invite")));
                self.notify("新邀请码已复制");
            }
            "save_group" => {
                self.modal = Some(Dialog::Groups(None));
                self.notify("身份组已保存");
            }
            "assign_group" => self.notify("成员身份组已更新"),
            "delete_group" => self.notify("身份组已删除"),
            "logout_others" => self.notify(format!("已退出 {} 个其他登录", v["revoked"])),
            "change_password" => {
                self.logout();
                self.notify("密码已修改，请重新登录");
                return;
            }
            "set_avatar" => self.notify("头像已更新"),
            "rtc_decline" => self.notify("已拒绝来电"),
            "edit_message" => self.notify("消息已更新"),
            "mark_read" => {
                self.history.unread_hit = None;
                self.notify("已将此对话读到这里");
            }
            "send" => {
                self.history.follow = true;
                self.history.take_draft(&self.data);
                self.file = None;
                self.scroll.scroll_to_bottom();
            }
            "add_friend" => self.notify("好友申请已发送"),
            _ => (),
        }
        self.rev += 1;
        self.sync(cx);
    }
    fn authenticate(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if self.registration.is_none() {
            self.client.addr = settings::connection_address(&self.address.read(cx).value());
            if self.client.addr.is_empty() {
                self.error = "请填写服务器地址和端口".into();
                return;
            }
            self.run(json!({"op":"hello"}), cx)
        } else {
            let name = value(&self.username, cx);
            let pass = self.password.read(cx).value().to_string();
            if name.is_empty() || pass.chars().count() < 8 {
                self.error = "请填写用户名和至少 8 位的密码".into();
                return;
            }
            self.run(json!({"op":if self.page==Page::Login{"login"}else{"register"},"name":name,"password":pass}),cx);
        }
    }
    fn logout(&mut self) {
        if crate::session::forget(&self.client.addr).is_err() {
            self.notify("无法清除凭据，请在系统凭据管理器或钥匙串中移除 4dm 登录");
        }
        let client = self.client.clone();
        std::thread::spawn(move || {
            let _ = client.rpc(json!({"op":"logout"}));
        });
        self.clear_inputs = true;
        self.pages.clear();
        self.history.clear_session();
        self.inbox.reset();
        self.client.token.clear();
        self.user = V::Null;
        self.page = Page::Login;
        self.rev += 1;
        self.syncing = false;
        self.install_data(Data::default());
        self.modal = None;
        self.call = None;
        #[cfg(windows)]
        {
            self.overlay = None;
            self.overlay_chat = false;
        }
        self.file = None;
        self.error.clear();
    }
    fn invite_input(&self) -> Option<&Entity<InputState>> {
        let show = match self.modal {
            Some(Dialog::Community | Dialog::Confirm("rotate_invite", _)) => true,
            Some(Dialog::EditCommunity(server)) => {
                server == self.data.server && self.data.can(perm::ROTATE)
            }
            _ => false,
        };
        (self.custom_invites && show).then_some(&self.invite_code)
    }
    fn open(&mut self, d: Dialog, win: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        #[cfg(windows)]
        if d == Dialog::Sharing && !crate::ffmpeg::ready() {
            self.system_audio = false;
            self.preferences(Section::Screen, win, cx);
            self.share_after_install = self.call.as_ref().map(|c| c.started);
            return;
        }
        if d == Dialog::Password {
            let fields = ["当前密码", "新密码（8 到 128 个字符）", "再次输入新密码"]
                .map(|label| cx.new(|cx| InputState::new(win, cx).masked(true).placeholder(label)));
            for (i, field) in fields.iter().enumerate() {
                cx.subscribe_in(field, win, move |s, _, event, win, cx| {
                    if matches!(event, InputEvent::PressEnter { .. })
                        && !s.busy
                        && let Some(inputs) = &s.password_fields
                    {
                        if let Some(next) = inputs.get(i + 1) {
                            focus(next, win, cx);
                        } else {
                            s.submit(win, cx);
                            cx.notify();
                        }
                    }
                })
                .detach();
            }
            focus(&fields[0], win, cx);
            self.password_fields = Some(fields);
        }
        if d == Dialog::Settings {
            self.section = Section::Account;
        }
        if matches!(d, Dialog::Sound | Dialog::Device(_)) {
            self.section = Section::Audio;
            self.scan_audio(cx);
        }
        if let Dialog::Volume(peer) = d {
            let level = self.audio.voice.peers.get(&peer).copied().unwrap_or(100);
            self.audio.sliders[3].update(cx, |v, cx| v.set_value(level as f32, win, cx));
        }
        self.modal = Some(d);
        self.error.clear();
        self.voice_rules_draft = None;
        let initial = match d {
            Dialog::EditCommunity(server) => st(find(&self.data.servers, server), "name"),
            Dialog::EditChannel(channel) => st(find(&self.data.channels, channel), "name"),
            Dialog::Group(g) => {
                let data = find(&self.data.groups, g);
                self.group_mask = data["permissions"].as_i64().unwrap_or(perm::MEMBER);
                st(data, "name")
            }
            Dialog::Edit(mid) => st(find(&self.data.messages, mid), "text"),
            Dialog::Search => self.history.query.clone(),
            _ => String::new(),
        };
        self.arg.update(cx, |v, cx| v.set_value(initial, win, cx));
        if let Some(input) = self.invite_input() {
            clear(input, win, cx);
            if matches!(d, Dialog::Confirm("rotate_invite", _)) {
                focus(input, win, cx);
            }
        }
        if matches!(
            d,
            Dialog::Search
                | Dialog::Group(_)
                | Dialog::Edit(_)
                | Dialog::Community
                | Dialog::EditCommunity(_)
                | Dialog::EditChannel(_)
                | Dialog::Join
                | Dialog::Channel
                | Dialog::Voice
                | Dialog::Friend
        ) {
            focus(&self.arg, win, cx);
        }
        cx.notify();
    }
    fn select(&mut self, server: Id, target: Id, win: &mut Window, cx: &mut Context<Self>) {
        if target != 0
            && target == self.data.target
            && server == self.data.server
            && self.modal.is_none()
            && self.history.is_live(&self.pages)
        {
            focus(&self.draft, win, cx);
            return;
        }
        self.select_at(server, target, None, win, cx);
    }
    fn select_at(
        &mut self,
        server: Id,
        target: Id,
        hit: Option<Id>,
        win: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy {
            return;
        }
        self.save_draft(cx);
        self.history.reset_view();
        self.history.focus = hit;
        self.history.from_inbox = hit.is_some();
        self.history.follow = true;
        self.rev += 1;
        self.pages.clear();
        self.error.clear();
        self.modal = None;
        self.file = None;
        if server != self.data.server {
            self.data.channels.clear();
            self.data.members.clear();
            self.data.groups.clear();
        }
        self.data.messages.clear();
        self.incoming_message = None;
        self.data.server = server;
        self.data.target = target;
        self.restore_draft(win, cx);
        if target > 0 {
            focus(&self.draft, win, cx);
        }
        self.sync(cx);
        cx.notify();
    }
    fn submit(&mut self, win: &mut Window, cx: &mut Context<Self>) {
        let a = value(&self.arg, cx);
        let mut cmd = match self.modal {
            Some(Dialog::Inbox) => return self.search_inbox(None, cx),
            Some(Dialog::Group(g)) => {
                json!({"op":"save_group","id":g,"name":a,"permissions":self.group_mask,"server":self.data.server})
            }
            Some(Dialog::Community) => json!({"op":"create_server","name":a}),
            Some(Dialog::EditCommunity(server)) => {
                json!({"op":"edit_server","server":server,"name":a})
            }
            Some(Dialog::EditChannel(channel)) => {
                json!({"op":"edit_channel","server":self.data.server,"channel":channel,"name":a})
            }
            Some(Dialog::Join) => json!({"op":"join_server","invite":a}),
            Some(Dialog::Channel | Dialog::Voice) => {
                json!({"op":"create_channel","kind":if self.modal==Some(Dialog::Voice){"voice"}else{"text"},"server":self.data.server,"name":a})
            }
            Some(Dialog::Friend) => json!({"op":"add_friend","name":a}),
            Some(Dialog::Edit(mid)) => {
                let mut req =
                    Data::conversation(self.data.server, self.data.target, "edit_message");
                req["id"] = json!(mid);
                req["text"] = json!(a);
                req
            }
            Some(Dialog::Search) => {
                if a.chars().count() > 128 {
                    self.error = "搜索内容最长 128 个字符".into();
                    return;
                }
                self.browse(a, self.history.collection, win, cx);
                return;
            }
            Some(Dialog::Password) => {
                let Some([old, new, repeat]) = &self.password_fields else {
                    return;
                };
                let new = new.read(cx).value().to_string();
                if new != repeat.read(cx).value().as_ref() {
                    self.error = "两次输入的新密码不一致".into();
                    return;
                }
                json!({"op":"change_password","password":old.read(cx).value().to_string(),"new_password":new})
            }
            Some(Dialog::Confirm(op, n)) => {
                json!({"op":op,"server":self.data.server,"user":n,"channel":n,"id":n})
            }
            _ => return,
        };
        if matches!(self.modal, Some(Dialog::Voice | Dialog::EditChannel(_)))
            && let Some(disabled) = self.voice_rules_draft
        {
            cmd["voice_restrictions"] = json!(disabled);
        }
        if let Some(input) = self.invite_input() {
            cmd["invite"] = json!(value(input, cx));
        }
        self.run(cmd, cx);
    }
    fn send(&mut self, win: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.data.target == 0 || !self.data.can(perm::SEND) {
            return;
        }
        if self.file.is_some() && !self.data.can(perm::UPLOAD) {
            self.error = "身份组无权上传文件，请先移除附件".into();
            return;
        }
        let raw = value(&self.draft, cx);
        if raw == "/help" {
            self.preferences(Section::Plugins, win, cx);
            return;
        }
        if raw.is_empty() && self.file.is_none() {
            return;
        }
        let mut req = Data::conversation(self.data.server, self.data.target, "send");
        if self.send_receipts {
            req["nonce"] = json!(uuid::Uuid::new_v4().simple().to_string());
        }
        if let Some(parent) = self.history.reply.as_ref().map(id).or(self.history.thread) {
            req["reply_to"] = json!(parent);
        }
        match self.plugins.expand(&raw) {
            Ok(msg) => req["text"] = json!(msg),
            Err(e) => {
                self.error = e;
                return;
            }
        }
        self.run(req, cx);
    }
}
fn chip(tag: impl Into<ElementId>, glyph: &str, label: &str) -> Stateful<Div> {
    button(tag)
        .px(px(12.))
        .h(px(36.))
        .bg(rgb(BUTTON))
        .child(icon(glyph, 16., LIGHT))
        .child(bold(label.to_owned(), 13., WHITE))
}
fn tool(tag: impl Into<ElementId>, glyph: &str, hint: &'static str) -> Stateful<Div> {
    quiet_button(tag)
        .size(px(30.))
        .child(icon(glyph, 17., LIGHT))
        .tooltip(move |w, c| component::tooltip::Tooltip::new(hint).build(w, c))
}
fn label_role(role: &str) -> &'static str {
    match role {
        "admin" => "管理员",
        "owner" => "所有者",
        _ => "成员",
    }
}
fn section() -> Div {
    row().h(px(63.)).flex_shrink_0().gap(px(10.)).px(px(17.))
}
fn initials(name: &str) -> String {
    name.chars()
        .take(if name.is_ascii() { 2 } else { 1 })
        .collect::<String>()
        .to_uppercase()
}

impl Desk {
    fn avatar(&self, n: Id, size: f32) -> impl IntoElement + use<> {
        img(self
            .data
            .portraits
            .get(&n)
            .map(|(_, img)| img)
            .unwrap_or(&self.avatars[(n.saturating_sub(1) as usize) % 4])
            .clone())
        .size(px(size))
        .rounded_full()
        .flex_shrink_0()
    }
    fn signin(&self, size: Size<Pixels>, cx: &mut Context<Self>) -> Div {
        let is_addr = self.page == Page::Address;
        let register = self.page == Page::Register;
        let (title, label, ico) = match self.page {
            Page::Address => ("连接服务器", "连接服务器", "server"),
            Page::Register => ("创建账号", "注册并进入", "user-plus"),
            _ => ("欢迎回来", "登录 4dm", "audio-lines"),
        };
        let mut form = col()
            .w(px(372.))
            .gap(px(16.))
            .child(
                row()
                    .size(px(50.))
                    .rounded(px(15.))
                    .bg(rgb(SELECTED))
                    .justify_center()
                    .child(icon(ico, 25., ACCENT)),
            )
            .child(
                row()
                    .child(bold(title, 29., WHITE))
                    .child(fill())
                    .child(close::settings_button(&self.close_settings)),
            );
        if is_addr {
            form = form
                .child(text("输入 4dm 服务端地址，进入你的社区。", 15., LIGHT).mb(px(14.)))
                .child(server_field(
                    &self.address,
                    self.busy,
                    "加密连接用 tls://域名:端口。可信局域网可填 IP:端口。",
                ));
        } else {
            if !settings::FIXED {
                form = form.child(
                    row()
                        .gap(px(9.))
                        .mb(px(7.))
                        .child(icon("server", 17., ACCENT))
                        .child(
                            text(self.client.addr.clone(), 14., LIGHT)
                                .flex_1()
                                .truncate(),
                        )
                        .child(
                            button("change")
                                .child(text("更换服务器", 13., ACCENT))
                                .on_click(cx.listener(|s, _, w, cx| {
                                    if !s.busy {
                                        s.error.clear();
                                        s.registration = None;
                                        s.page = Page::Address;
                                        clear(&s.password, w, cx);
                                        focus(&s.address, w, cx);
                                        cx.notify();
                                    }
                                })),
                        ),
                );
            }
            let submitting = self.busy && self.registration.is_some();
            form = form
                .child(field(&self.username, "user", submitting))
                .child(field(&self.password, "lock", submitting))
                .child(
                    quiet_button("remember-login")
                        .justify_start()
                        .h(px(24.))
                        .child(icon(
                            if self.remember {
                                "square-check"
                            } else {
                                "square"
                            },
                            17.,
                            if self.remember { ACCENT } else { SOFT },
                        ))
                        .child(text("在此电脑上保持登录", 13., LIGHT))
                        .on_click(cx.listener(|s, _, _, cx| {
                            if !s.busy {
                                s.remember = !s.remember;
                                cx.notify();
                            }
                        })),
                )
                .child(text(
                    if self.client.secure() && self.registration.is_some() {
                        "TLS 1.3 已连接 · 证书已验证"
                    } else if self.client.secure() {
                        "等待验证服务器证书"
                    } else {
                        "明文连接 · 仅限可信网络，请勿复用密码。"
                    },
                    13.,
                    if self.client.secure() { MINT } else { 0xf2bd69 },
                ));
        }
        form = form.child(
            solid(
                "authenticate",
                if self.busy {
                    "正在连接…"
                } else if !is_addr && self.registration.is_none() {
                    "重新连接"
                } else {
                    label
                },
                "arrow-right",
            )
            .mt(px(6.))
            .h(px(48.))
            .when(self.busy, |r| r.opacity(0.65))
            .on_click(cx.listener(|s, _, _, cx| {
                s.authenticate(cx);
                cx.notify();
            })),
        );
        if is_addr {
            form = form.child(server_note());
        } else if self.registration == Some(false) {
            form = form.child(text("此服务端已关闭注册，请使用已有账号。", 13., SOFT));
        } else {
            form = form.child(
                button("mode")
                    .h(px(32.))
                    .child(text(
                        if register {
                            "已有账号？去登录"
                        } else {
                            "还没有账号？注册账号"
                        },
                        14.,
                        ACCENT,
                    ))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if !s.busy || s.registration.is_none() {
                            s.page = if register {
                                Page::Login
                            } else {
                                Page::Register
                            };
                            if s.registration.is_some() {
                                s.error.clear();
                            }
                            clear(&s.password, w, cx);
                            focus(&s.username, w, cx);
                            cx.notify();
                        }
                    })),
            );
        }
        if !self.error.is_empty() {
            form = form.child(text(self.error.clone(), 13., RED));
        }
        self.station
            .cover(form.child(self.update_panel(cx)), size, self.page)
    }
    fn rail(&self, cx: &mut Context<Self>) -> Div {
        let mut servers = col()
            .id("servers")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap(px(13.))
            .items_center()
            .w_full();
        for v in &self.data.servers {
            let n = id(v);
            let name = st(v, "name");
            let chosen = self.data.server == n;
            let index = n as usize % 4;
            servers = servers.child(
                button(("server", n as usize))
                    .size(px(45.))
                    .rounded(px(if chosen { 13. } else { 23. }))
                    .bg(rgb(if chosen { SELECTED } else { TINT[index] }))
                    .child(bold(
                        initials(&name),
                        17.,
                        if chosen { WHITE } else { COLORS[index] },
                    ))
                    .relative()
                    .when(unread(v) > 0, |b| {
                        b.child(
                            unread_badge(unread(v))
                                .absolute()
                                .right(px(-6.))
                                .bottom(px(-4.)),
                        )
                    })
                    .tooltip(move |w, c| component::tooltip::Tooltip::new(name.clone()).build(w, c))
                    .on_click(cx.listener(move |s, _, w, cx| s.select(n, 0, w, cx))),
            );
        }
        let direct = self
            .data
            .friends
            .iter()
            .map(|v| unread(v) + (v["status"] == "incoming") as i64)
            .sum::<i64>();
        col()
            .w(px(76.))
            .h_full()
            .bg(rgb(0x0e1124))
            .flex_shrink_0()
            .items_center()
            .py(px(17.))
            .gap(px(14.))
            .child(
                button("home")
                    .size(px(45.))
                    .bg(rgb(PRIMARY))
                    .rounded(px(14.))
                    .child(bars(WHITE))
                    .relative()
                    .when(direct > 0, |b| {
                        b.child(
                            unread_badge(direct)
                                .absolute()
                                .right(px(-6.))
                                .bottom(px(-4.)),
                        )
                    })
                    .tooltip(|w, c| component::tooltip::Tooltip::new("好友与私信").build(w, c))
                    .on_click(cx.listener(|s, _, w, cx| s.select(0, 0, w, cx))),
            )
            .when(self.inbox.enabled, |rail| rail.child(self.inbox_button(cx)))
            .child(self.studio_button("open-studio", cx))
            .child(
                servers.child(
                    button("add-server")
                        .size(px(45.))
                        .rounded_full()
                        .bg(rgb(SELECTED))
                        .child(icon("plus", 22., ACCENT))
                        .tooltip(|w, c| {
                            component::tooltip::Tooltip::new("创建或加入社区").build(w, c)
                        })
                        .on_click(cx.listener(|s, _, w, cx| s.open(Dialog::Community, w, cx))),
                ),
            )
            .child(
                tool("settings", "settings", "设置与扩展")
                    .on_click(cx.listener(|s, _, w, cx| s.open(Dialog::Settings, w, cx))),
            )
    }
    fn sidebar(&self, cx: &mut Context<Self>) -> Div {
        let d = &self.data;
        let server = d.server;
        let mut area = col()
            .id("nav")
            .overflow_y_scroll()
            .flex_1()
            .min_h_0()
            .p(px(12.))
            .gap(px(6.));
        let mut header = section();
        if server > 0 {
            header =
                header
                    .child(
                        bold(st(d.community(), "name"), 17., WHITE)
                            .truncate()
                            .flex_1(),
                    )
                    .when(self.community_edits && d.can(perm::EDIT_SERVER), |r| {
                        r.child(
                            tool("edit-community", "pencil", "编辑社区").on_click(cx.listener(
                                move |s, _, w, cx| s.open(Dialog::EditCommunity(server), w, cx),
                            )),
                        )
                    })
                    .when(d.groups_enabled(), |r| {
                        r.child(tool("groups", "shield", "管理身份组").on_click(
                            cx.listener(|s, _, w, cx| s.open(Dialog::Groups(None), w, cx)),
                        ))
                    })
                    .child(
                        tool(
                            "invite",
                            if d.can(perm::INVITE) {
                                "user-plus"
                            } else {
                                "log-out"
                            },
                            "邀请与社区选项",
                        )
                        .on_click(cx.listener(|s, _, w, cx| s.open(Dialog::Invite, w, cx))),
                    );
            for (kind, title, glyph, dialog) in [
                ("text", "文字频道", "hash", Dialog::Channel),
                ("voice", "语音频道", "volume-2", Dialog::Voice),
            ] {
                area =
                    area.child(
                        row()
                            .h(px(32.))
                            .mt(px(9.))
                            .pl(px(9.))
                            .child(bold(title, 12., SOFT))
                            .child(fill())
                            .when(d.can(perm::CHANNELS), |r| {
                                r.child(tool(kind, "plus", "创建频道").on_click(
                                    cx.listener(move |s, _, w, cx| s.open(dialog, w, cx)),
                                ))
                            }),
                    );
                for ch in d.channels.iter().filter(|c| c["kind"] == kind) {
                    let n = id(ch);
                    let selected = n == d.target;
                    let fg = if selected { ACCENT } else { LIGHT };
                    area = area.child(
                        quiet_button(("ch", n as usize))
                            .h(px(40.))
                            .justify_start()
                            .px(px(11.))
                            .gap(px(10.))
                            .when(selected, |s| s.bg(rgb(SELECTED)))
                            .child(icon(glyph, 17., fg))
                            .child(bold(st(ch, "name"), 14., fg).truncate().flex_1())
                            .when(unread(ch) > 0, |b| b.child(unread_badge(unread(ch))))
                            .when(!selected && self.history.has_draft(server, n, None), |b| {
                                b.child(icon("pencil", 13., MINT))
                            })
                            .on_click(cx.listener(move |s, event: &ClickEvent, w, cx| {
                                if s.busy {
                                    return;
                                }
                                s.select(server, n, w, cx);
                                if event.click_count() == 2
                                    && kind == "voice"
                                    && s.data.channel()["kind"] == "voice"
                                    && !s.in_call()
                                {
                                    if !s.data.can(perm::VOICE) {
                                        s.notify("当前身份组无法加入语音");
                                    } else if s.call.is_some() {
                                        s.notify("请先结束当前通话，再加入其他频道");
                                    } else {
                                        s.join_or_return(n, w, cx);
                                    }
                                    cx.notify();
                                }
                            })),
                    );
                    if let Some(peers) = ch["participants"].as_array() {
                        for peer in peers.iter().filter_map(V::as_i64) {
                            area = area.child(
                                row()
                                    .ml(px(29.))
                                    .flex_shrink_0()
                                    .h(px(27.))
                                    .gap(px(8.))
                                    .child(self.avatar(peer, 22.))
                                    .child(
                                        text(st(find(&d.members, peer), "name"), 13., LIGHT)
                                            .flex_1()
                                            .truncate(),
                                    )
                                    .child(icon("headphones", 14., MINT))
                                    .pr(px(10.)),
                            );
                        }
                    }
                }
            }
        } else {
            header = header
                .child(bold("4dm", 21., WHITE))
                .child(fill())
                .child(badge("个人空间", ACCENT, SELECTED));
            area = area
                .child(
                    button("contacts")
                        .h(px(42.))
                        .justify_start()
                        .px(px(11.))
                        .gap(px(10.))
                        .when(d.target == 0, |r| r.bg(rgb(SELECTED)))
                        .child(icon("users", 18., MINT))
                        .child(bold("好友", 14., WHITE))
                        .on_click(cx.listener(|s, _, w, cx| s.select(0, 0, w, cx))),
                )
                .child(
                    row()
                        .pl(px(10.))
                        .mt(px(16.))
                        .child(bold("私信", 12., SOFT))
                        .child(fill())
                        .child(
                            tool("new-contact", "user-plus", "添加好友")
                                .on_click(cx.listener(|s, _, w, cx| s.open(Dialog::Friend, w, cx))),
                        ),
                );
            for f in d.friends.iter().filter(|v| v["status"] == "friend") {
                let n = id(f);
                area = area.child(
                    button(("dm", n as usize))
                        .h(px(42.))
                        .justify_start()
                        .px(px(9.))
                        .when(d.target == n, |s| s.bg(rgb(BUTTON)))
                        .child(self.portrait(f, 27.))
                        .child(text(st(f, "name"), 14., WHITE).truncate().flex_1())
                        .when(unread(f) > 0, |b| b.child(unread_badge(unread(f))))
                        .when(d.target != n && self.history.has_draft(0, n, None), |b| {
                            b.child(icon("pencil", 13., MINT))
                        })
                        .on_click(cx.listener(move |s, _, w, cx| s.select(0, n, w, cx))),
                );
            }
        }
        let mut side = col()
            .w(px(226.))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(PANEL))
            .child(header)
            .child(area);
        if let Some(call) = &self.call {
            side = side.child(self.call_strip(call, cx));
        }
        side.child(
            row()
                .h(px(74.))
                .px(px(15.))
                .gap(px(11.))
                .child(self.avatar(id(&self.user), 37.))
                .child(
                    col()
                        .flex_1()
                        .min_w_0()
                        .child(bold(st(&self.user, "name"), 14., WHITE).truncate())
                        .child(text(
                            if self.online {
                                if self.client.secure() {
                                    "TLS 已连接"
                                } else {
                                    "明文连接"
                                }
                            } else {
                                "正在重试…"
                            },
                            12.,
                            if self.online { MINT } else { RED },
                        )),
                )
                .child(
                    tool("quick-sound", "headphones", "语音与音频")
                        .on_click(cx.listener(|s, _, w, cx| s.open(Dialog::Sound, w, cx))),
                )
                .map(|row| {
                    #[cfg(windows)]
                    let row = row.child(
                        tool("overlay", "gamepad-2", "游戏浮窗")
                            .when(self.overlay.is_some(), |s| s.bg(rgb(0x336253)))
                            .on_click(cx.listener(|s, _, _, cx| s.toggle_overlay(cx))),
                    );
                    row
                }),
        )
    }
    #[cfg(windows)]
    fn update_overlay(&self) {
        let Some(o) = &self.overlay else { return };
        if let Some(c) = &self.call {
            let live = &c.live;
            let title = format!(
                "{} · {} 人 · {}{}{}",
                c.name,
                live.people.len(),
                if live.mic { "开麦" } else { "静音" },
                if live.deaf { " · 拒听" } else { "" },
                if live.sharing { " · 共享中" } else { "" }
            );
            let mut people = live.people.iter().collect::<Vec<_>>();
            people.sort_by_key(|(uid, p)| (!p.talking, !p.sharing, **uid != c.me));
            let active = people.iter().take_while(|(_, p)| p.talking).count();
            let mut lines = people
                .into_iter()
                .take(4)
                .map(|(uid, p)| {
                    format!(
                        "{}{}   {}{}",
                        p.name,
                        if *uid == c.me { " (我)" } else { "" },
                        if p.talking {
                            "正在说话"
                        } else if !p.mic {
                            "静音"
                        } else {
                            "已开麦"
                        },
                        if p.sharing { " · 共享屏幕" } else { "" }
                    )
                })
                .collect::<Vec<_>>();
            if lines.is_empty() {
                lines.push("正在连接语音…".into());
            }
            o.voice(&title, &lines, active);
        } else if self.overlay_chat {
            let mut lines = self
                .data
                .messages
                .iter()
                .rev()
                .take(if self.history.is_live(&self.pages) {
                    4
                } else {
                    0
                })
                .map(|m| {
                    format!(
                        "{}  {}",
                        st(m, "name"),
                        if m["file"].is_number() {
                            st(m, "filename")
                        } else {
                            st(m, "text")
                        }
                    )
                })
                .collect::<Vec<_>>();
            lines.reverse();
            o.update(&st(self.data.channel(), "name"), &lines);
        } else {
            o.update("语音浮窗", &["等待加入通话".into(), o.voice_keys()]);
        }
    }
    #[cfg(windows)]
    fn toggle_overlay(&mut self, cx: &mut Context<Self>) {
        if self.overlay.take().is_none() {
            match Overlay::start() {
                Ok(o) => {
                    o.update("4dm", &[]);
                    self.notify(format!("浮窗已开启 · {}", o.shortcuts()));
                    self.overlay = Some(o);
                    self.update_overlay();
                }
                Err(e) => self.notify(e),
            }
        } else {
            self.notify("游戏浮窗已关闭");
        }
        cx.notify();
    }
    #[cfg(target_os = "macos")]
    fn update_overlay(&self) {}
    fn members(&self, cx: &mut Context<Self>) -> Div {
        let mut members = col()
            .id("members")
            .overflow_y_scroll()
            .flex_1()
            .min_h_0()
            .gap(px(6.))
            .p(px(12.));
        for m in &self.data.members {
            let n = id(m);
            members = members.child(
                button(("member", n as usize))
                    .h(px(52.))
                    .justify_start()
                    .px(px(7.))
                    .gap(px(11.))
                    .child(self.portrait(m, 34.))
                    .child(
                        col()
                            .flex_1()
                            .min_w_0()
                            .child(bold(st(m, "name"), 14., LIGHT).truncate())
                            .child(text(
                                groups::member_label(m),
                                11.,
                                if m["role"] == "member" { SOFT } else { MINT },
                            )),
                    )
                    .on_click(cx.listener(move |s, _, w, cx| s.open(Dialog::Member(n), w, cx))),
            );
        }
        col()
            .w(px(215.))
            .h_full()
            .flex_shrink_0()
            .bg(rgb(PANEL))
            .child(section().child(icon("users", 17., SOFT)).child(bold(
                format!("成员  {}", self.data.members.len()),
                15.,
                WHITE,
            )))
            .child(members)
    }
    fn contacts(&self, cx: &mut Context<Self>) -> Div {
        let mut people = col()
            .id("people")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .gap(px(8.))
            .px(px(28.))
            .py(px(22.));
        for v in &self.data.friends {
            let n = id(v);
            let mut line = row()
                .flex_shrink_0()
                .h(px(64.))
                .gap(px(12.))
                .child(self.portrait(v, 38.))
                .child(bold(st(v, "name"), 15., WHITE).flex_1().truncate())
                .when(unread(v) > 0, |b| b.child(unread_badge(unread(v))));
            line = match v["status"].as_str() {
                Some("incoming") => {
                    line.child(chip(("accept", n as usize), "check", "接受申请").on_click(
                        cx.listener(move |s, _, _, cx| {
                            s.run(json!({"op":"accept_friend","user":n}), cx);
                            cx.notify();
                        }),
                    ))
                }
                Some("friend") => line
                    .when(self.profiles, |r| {
                        r.child(if v["online"] == true {
                            text("在线", 13., MINT)
                        } else {
                            text("离线", 13., SOFT)
                        })
                    })
                    .when(self.direct_calls && self.call.is_none(), |r| {
                        r.child(
                            tool(("phone", n as usize), "phone", "发起好友通话")
                                .on_click(cx.listener(move |s, _, w, cx| s.direct_call(n, w, cx))),
                        )
                    })
                    .child(
                        chip(("chat", n as usize), "messages-square", "发消息")
                            .on_click(cx.listener(move |s, _, w, cx| s.select(0, n, w, cx))),
                    ),
                _ => line.child(text("等待对方接受", 13., SOFT)),
            };
            people = people.child(line.child(
                tool(("remove", n as usize), "x", "移除好友或取消申请").on_click(cx.listener(
                    move |s, _, w, cx| s.open(Dialog::Confirm("remove_friend", n), w, cx),
                )),
            ));
        }
        if self.data.friends.is_empty() {
            people = people.child(
                col()
                    .gap(px(9.))
                    .mt(px(17.))
                    .child(bold("还没有好友", 17., WHITE))
                    .child(text(
                        "通过用户名添加好友，互相接受后即可私聊或发送文件。",
                        14.,
                        SOFT,
                    )),
            );
        }
        let actions = row()
            .gap(px(12.))
            .child(
                solid("create-server", "创建社区", "plus")
                    .on_click(cx.listener(|s, _, w, cx| s.open(Dialog::Community, w, cx))),
            )
            .child(
                chip("join-server", "log-in", "加入社区")
                    .h(px(42.))
                    .on_click(cx.listener(|s, _, w, cx| s.open(Dialog::Join, w, cx))),
            );
        col()
            .flex_1()
            .h_full()
            .min_w_0()
            .child(
                section()
                    .px(px(28.))
                    .child(icon("users", 20., ACCENT))
                    .child(bold("好友与申请", 17., WHITE))
                    .child(fill())
                    .child(
                        chip("add-friend", "user-plus", "添加好友")
                            .on_click(cx.listener(|s, _, w, cx| s.open(Dialog::Friend, w, cx))),
                    ),
            )
            .child(self.overview(actions, cx))
            .child(people)
    }
}
impl Desk {
    fn attach(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let pick = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: None,
        });
        let revision = self.rev;
        cx.spawn(async move |weak, cx| {
            if let Ok(Ok(Some(paths))) = pick.await {
                let _ = weak.update(cx, |s, cx| {
                    if revision == s.rev {
                        s.file = paths.into_iter().next();
                        s.error.clear();
                        cx.notify();
                    }
                });
            }
        })
        .detach();
    }
    fn download(&mut self, file: Id, name: String, cx: &mut Context<Self>) {
        let mut dir = PathBuf::from(
            std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
                .unwrap_or_default(),
        );
        if dir.join("Downloads").is_dir() {
            dir.push("Downloads");
        }
        let safe = if name.contains(['/', '\\', ':']) || name.starts_with('.') {
            "attachment"
        } else {
            &name
        };
        let pick = cx.prompt_for_new_path(&dir, Some(safe));
        let client = self.client.clone();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |weak, cx| {
            if let Ok(Ok(Some(dest))) = pick.await {
                let result = executor
                    .spawn(async move {
                        let resp = client.rpc(json!({"op":"download","file":file}))?;
                        let data = STANDARD
                            .decode(st(&resp, "data"))
                            .map_err(|_| "附件格式错误".to_owned())?;
                        std::fs::write(dest, data).map_err(|e| e.to_string())
                    })
                    .await;
                let _ = weak.update(cx, |s, cx| {
                    s.notify(result.err().unwrap_or("附件已保存".into()));
                    cx.notify();
                });
            }
        })
        .detach();
    }
    fn chat(&self, cx: &mut Context<Self>) -> Div {
        let d = &self.data;
        let channel = d.channel();
        let n = d.target;
        let voice = channel["kind"] == "voice";
        let mut head = section()
            .px(px(22.))
            .child(icon(
                if voice {
                    "volume-2"
                } else if d.server == 0 {
                    "messages-square"
                } else {
                    "hash"
                },
                19.,
                MINT,
            ))
            .child(bold(st(channel, "name"), 17., WHITE).truncate().flex_1());
        if voice && !self.in_call() && (self.call.is_some() || d.can(perm::VOICE)) {
            head = head.child(
                solid(
                    "call",
                    if self.call.is_none() {
                        "加入语音"
                    } else {
                        "返回通话"
                    },
                    "headphones",
                )
                .h(px(36.))
                .on_click(cx.listener(move |s, _, w, cx| s.join_or_return(n, w, cx))),
            );
        }
        if self.direct_calls && n > 0 && d.server == 0 && self.call.is_none() {
            head = head.child(
                tool("call-friend", "phone", "发起好友通话")
                    .on_click(cx.listener(move |s, _, w, cx| s.direct_call(n, w, cx))),
            );
        }
        if self.collections && n > 0 {
            head = head
                .gap(px(6.))
                .px(px(if self.in_call() { 10. } else { 18. }))
                .child(self.collection_buttons(cx));
        }
        if self.history.enabled && n > 0 {
            head = head.child(
                tool("search-history", "search", "搜索聊天记录  Ctrl+F")
                    .on_click(cx.listener(|s, _, w, cx| s.open(Dialog::Search, w, cx))),
            );
        }
        if d.server > 0 && d.can(perm::CHANNELS) && n != 0 {
            if self.community_edits {
                head = head.child(
                    tool(
                        "edit-channel",
                        "pencil",
                        if voice && self.voice_rules_supported {
                            "编辑频道与通话权限"
                        } else {
                            "编辑频道"
                        },
                    )
                    .on_click(
                        cx.listener(move |s, _, w, cx| s.open(Dialog::EditChannel(n), w, cx)),
                    ),
                );
            }
            head = head.child(tool("delete-channel", "trash", "删除频道").on_click(
                cx.listener(move |s, _, w, cx| s.open(Dialog::Confirm("delete_channel", n), w, cx)),
            ));
        }
        let mut log = col()
            .id("history")
            .flex_1()
            .min_h_0()
            .track_scroll(&self.scroll)
            .overflow_y_scroll()
            .gap(px(20.))
            .p(px(23.));
        if n > 0
            && !self.in_call()
            && self.pages.is_empty()
            && d.messages.len() < 100
            && !self.history.filtered()
            && self.history.focus.is_none()
            && self.history.thread.is_none()
        {
            let subtitle = if voice {
                "语音频道  ·  通话与屏幕共享"
            } else if d.server == 0 {
                "你们的私信从这里开始。"
            } else {
                "这里是频道的起点。"
            };
            log = log.child(self.station.banner(st(channel, "name"), subtitle.into()));
        }
        if d.messages.len() == 100 || !self.pages.is_empty() {
            let mut paging = row().gap(px(10.)).justify_center();
            if d.messages.len() == 100 {
                let cursor = id(&d.messages[0]);
                paging = paging.child(chip("older", "arrow-left", "更早消息").on_click(
                    cx.listener(move |s, _, _, cx| {
                        if !s.syncing && !s.busy {
                            s.pages.push(cursor);
                            s.history.follow = true;
                            s.rev += 1;
                            s.sync(cx);
                            cx.notify();
                        }
                    }),
                ));
            }
            if !self.pages.is_empty() {
                paging = paging
                    .child(
                        chip("newer", "arrow-right", "较新消息").on_click(cx.listener(
                            |s, _, _, cx| {
                                if !s.syncing && !s.busy {
                                    s.pages.pop();
                                    s.history.follow = true;
                                    s.rev += 1;
                                    s.sync(cx);
                                    cx.notify();
                                }
                            },
                        )),
                    )
                    .child(
                        chip("latest", "refresh-cw", "回到最新").on_click(cx.listener(
                            |s, _, win, cx| {
                                if !s.busy {
                                    s.browse(String::new(), None, win, cx);
                                }
                            },
                        )),
                    );
            }
            log = log.child(paging);
        }
        if d.messages.is_empty() && (self.history.focus.is_some() || self.history.thread.is_some())
        {
            log = log.child(text(
                if self.syncing {
                    "正在定位…"
                } else {
                    "这条消息已不可用"
                },
                14.,
                SOFT,
            ));
        } else if d.messages.is_empty() && !self.history.query.is_empty() {
            log = log.child(text(
                if self.syncing {
                    "正在查找…"
                } else {
                    "没有找到匹配的消息"
                },
                14.,
                SOFT,
            ));
        } else if d.messages.is_empty()
            && let Some(filter) = self.history.collection
        {
            log = log.child(text(
                if self.syncing {
                    "正在加载…"
                } else {
                    filter.empty()
                },
                14.,
                SOFT,
            ));
        } else if d.messages.is_empty() && self.in_call() {
            log = log.child(text("还没有消息，打个招呼吧", 13., SOFT));
        } else if d.messages.is_empty() && self.pages.is_empty() {
            log = log.child(
                col()
                    .gap(px(10.))
                    .py(px(25.))
                    .child(
                        row()
                            .size(px(57.))
                            .justify_center()
                            .bg(rgb(SELECTED))
                            .rounded_full()
                            .child(icon(
                                if voice {
                                    "audio-lines"
                                } else {
                                    "messages-square"
                                },
                                26.,
                                MINT,
                            )),
                    )
                    .child(bold(
                        if voice {
                            "在这里一起说话、共享屏幕"
                        } else if n == 0 {
                            "选择或创建一个频道"
                        } else {
                            "开始第一段对话"
                        },
                        21.,
                        WHITE,
                    ))
                    .child(text(
                        if voice && !d.can(perm::VOICE) {
                            "当前身份组无法加入语音。"
                        } else if voice {
                            "双击左侧语音频道或点击「加入语音」即可通话。"
                        } else {
                            "发送文字或附件。输入 /help 查看可用命令。"
                        },
                        14.,
                        SOFT,
                    )),
            );
        }
        let compact = self.in_call();
        for message in &d.messages {
            let sender = message["sender"].as_i64().unwrap_or_default();
            let mid = id(message);
            let t = jiff::Timestamp::from_second(message["time"].as_i64().unwrap_or_default())
                .map(|x| {
                    x.to_zoned(jiff::tz::TimeZone::system())
                        .strftime(if compact { "%H:%M" } else { "%m-%d %H:%M" })
                        .to_string()
                })
                .unwrap_or_default();
            let mut body = col().flex_1().min_w_0().gap(px(5.)).child(
                row()
                    .min_w_0()
                    .gap(px(if compact { 6. } else { 11. }))
                    .child(
                        bold(
                            st(message, "name"),
                            14.,
                            COLORS[(sender.saturating_sub(1) as usize) % 4],
                        )
                        .truncate(),
                    )
                    .child(text(t, 11., SOFT).flex_shrink_0())
                    .when(message["pinned"] == true, |r| {
                        r.child(icon("pin", 14., 0xf2bd69))
                    })
                    .when(message["saved"] == true, |r| {
                        r.child(icon("bookmark-check", 14., MINT))
                    })
                    .when(message["edited_at"].is_number(), |r| {
                        r.child(text("已编辑", 11., SOFT).flex_shrink_0())
                    }),
            );
            if message["reply"].is_object() {
                body = body.child(self.quotation(&message["reply"], cx));
            }
            if !st(message, "text").is_empty() {
                body = body.child(text(st(message, "text"), 15., 0xe3e6ec));
            }
            if let Some(file) = message["file"].as_i64() {
                let filename = st(message, "filename");
                body = body.child(
                    row().child(
                        button(("file", mid as usize))
                            .max_w_full()
                            .bg(rgb(BUTTON))
                            .h(px(44.))
                            .px(px(12.))
                            .child(icon("paperclip", 16., LIGHT))
                            .child(text(filename.clone(), 14., WHITE).truncate())
                            .child(icon("download", 17., MINT))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.download(file, filename.clone(), cx)
                            })),
                    ),
                );
            }
            if self.collections
                && message["reactions"]
                    .as_array()
                    .is_some_and(|a| !a.is_empty())
            {
                body = body.child(self.reaction_bar(message, cx));
            }
            let count = message["reply_count"].as_i64().unwrap_or_default();
            let has_draft = self.history.has_draft(d.server, d.target, Some(mid));
            if self.threads && self.history.thread.is_none() && (count > 0 || has_draft) {
                let label = if has_draft {
                    "继续编辑讨论串草稿".to_owned()
                } else {
                    format!("{count} 条直接回复 · 展开讨论")
                };
                body = body.child(
                    row().child(
                        button(("branch", mid as usize))
                            .h(px(28.))
                            .px(px(9.))
                            .bg(rgb(SELECTED))
                            .child(icon("messages-square", 14., MINT))
                            .child(bold(label, 12., MINT))
                            .on_click(cx.listener(move |s, _, w, cx| s.open_thread(mid, w, cx))),
                    ),
                );
            }
            let message_row = div()
                .flex()
                .group("message-row")
                .mx(px(-8.))
                .px(px(8.))
                .rounded(px(9.))
                .when(self.history.focus != Some(mid), |r| {
                    r.hover(|r| r.bg(rgba(0x969fff12)))
                })
                .flex_shrink_0()
                .gap(px(13.))
                .child(self.avatar(sender, 39.))
                .child(body)
                .when(self.history.focus == Some(mid), |r| {
                    r.bg(rgb(SELECTED)).rounded(px(9.)).py(px(9.))
                })
                .child(self.message_actions(mid, cx));
            log = if self.incoming_message == Some(mid) {
                log.child(message_row.with_animation(
                    ("message-entry", mid as usize),
                    entrance(),
                    |r, t| r.relative().top(px(10. * (1. - t))).opacity(t),
                ))
            } else {
                log.child(message_row)
            };
        }
        let mut area = col().flex_1().h_full().min_w_0().child(head);
        if self.history.filtered() || self.history.focus.is_some() || self.history.thread.is_some()
        {
            area = area.child(self.history_banner(cx));
        }
        area = area.child(log.with_animation(
            (
                if d.server == 0 {
                    "direct-entry"
                } else {
                    "channel-entry"
                },
                n as usize,
            ),
            entrance(),
            |log, t| log.relative().top(px(8. * (1. - t))).opacity(0.3 + 0.7 * t),
        ));
        if n > 0
            && !self.history.filtered()
            && self.history.focus.is_none()
            && self.history.thread.is_none()
            && (!self.pages.is_empty() || (!self.at_bottom() && unread(channel) > 0))
        {
            area = area.child(self.jump_to_latest(unread(channel), cx));
        }
        if n > 0 && !d.can(perm::SEND) {
            return area
                .child(text("此频道为只读，你的身份组没有发言权限。", 13., SOFT).p(px(20.)));
        }
        if n > 0 {
            if let Some(parent) = &self.history.reply {
                area = area.child(self.reply_bar(parent, cx));
            }
            if let Some(f) = &self.file {
                area = area.child(
                    row()
                        .px(px(24.))
                        .gap(px(8.))
                        .child(icon("paperclip", 17., MINT))
                        .child(
                            text(
                                f.file_name()
                                    .unwrap_or_default()
                                    .to_string_lossy()
                                    .to_string(),
                                13.,
                                WHITE,
                            )
                            .truncate(),
                        )
                        .child(tool("detach", "x", "移除附件").on_click(cx.listener(
                            |s, _, _, cx| {
                                if !s.busy {
                                    s.file = None;
                                    s.error.clear();
                                    cx.notify();
                                }
                            },
                        ))),
                );
            }
            let ready = !self.busy
                && (self.file.is_some() || !self.draft.read(cx).value().trim().is_empty());
            area = area.child(
                row()
                    .h(px(54.))
                    .mx(px(20.))
                    .my(px(17.))
                    .px(px(10.))
                    .rounded(px(16.))
                    .bg(rgb(BUTTON))
                    .gap(px(8.))
                    .flex_shrink_0()
                    .when(d.can(perm::UPLOAD), |r| {
                        r.child(
                            tool("attach", "paperclip", "发送文件，最多 8 MiB")
                                .on_click(cx.listener(|s, _, _, cx| s.attach(cx))),
                        )
                    })
                    .child(
                        fill().child(
                            Input::new(&self.draft)
                                .appearance(false)
                                .readonly(self.busy),
                        ),
                    )
                    .child(
                        tool("emoji", "face-slightly-smiling", "插入表情")
                            .on_click(cx.listener(|s, _, w, cx| s.open(Dialog::Emoji, w, cx))),
                    )
                    .child(tool("commands", "puzzle", "命令与扩展").on_click(
                        cx.listener(|s, _, w, cx| s.preferences(Section::Plugins, w, cx)),
                    ))
                    .child(
                        row()
                            .id("send")
                            .size(px(36.))
                            .justify_center()
                            .rounded(px(11.))
                            .bg(rgb(if ready { PRIMARY } else { 0x393f62 }))
                            .child(icon("arrow-up", 20., if ready { WHITE } else { SOFT }))
                            .when(ready, |b| {
                                b.cursor_pointer()
                                    .hover(|b| b.bg(rgb(0x766dff)))
                                    .active(|b| b.bg(rgb(0x5445ca)))
                                    .on_click(cx.listener(|s, _, w, cx| {
                                        s.send(w, cx);
                                        cx.notify();
                                    }))
                            }),
                    ),
            );
        }
        area
    }
    fn panel(&self, d: Dialog, cx: &mut Context<Self>) -> Div {
        let (title, hint, action) = match d {
            Dialog::Community => (
                "创建社区",
                "输入社区名称。创建后自动添加文字和语音频道。",
                "创建社区",
            ),
            Dialog::Join => ("加入社区", "粘贴同一台服务器上的社区邀请码。", "加入社区"),
            Dialog::EditCommunity(_) => ("编辑社区", "社区名称 · 最长 48 字", "保存修改"),
            Dialog::EditChannel(_) => ("编辑频道", "频道名称 · 最长 48 字", "保存修改"),
            Dialog::Channel => ("新建文字频道", "输入频道名称", "创建文字频道"),
            Dialog::Voice => ("新建语音频道", "频道名称 · 最长 48 字", "创建语音频道"),
            Dialog::Friend => ("添加好友", "输入对方的完整用户名。", "发送申请"),
            Dialog::Sharing => (
                "共享主屏幕",
                "将向所有通话成员共享整个主屏幕，包括通知。请先关闭敏感内容。",
                "",
            ),
            Dialog::Sound => ("语音与音频", "", ""),
            Dialog::Device(input) => (
                if input {
                    "选择输入设备"
                } else {
                    "选择输出设备"
                },
                "",
                "",
            ),
            Dialog::Volume(_) => ("成员音量", "", ""),
            Dialog::Settings => ("设置与扩展", "", ""),
            Dialog::Password => (
                "修改密码",
                "所有登录将失效，当前通话和草稿也会清除。",
                "修改并重新登录",
            ),
            Dialog::Emoji => ("插入表情", "", ""),
            Dialog::Inbox => ("收件箱", "", ""),
            Dialog::Search => (
                match self.history.collection {
                    Some(Collection::Files) => "搜索聊天文件",
                    Some(Collection::Saved) => "搜索我的收藏",
                    Some(Collection::Pinned) => "搜索频道置顶",
                    None => "搜索聊天记录",
                },
                "按文字、发送者或文件名查找。",
                "搜索",
            ),
            Dialog::Edit(_) => (
                "编辑消息",
                "修改后，引用这条消息的回复也会更新。",
                "保存修改",
            ),
            Dialog::Message(_) => ("消息操作", "", ""),
            Dialog::Group(g) => (
                if g == 0 {
                    "创建身份组"
                } else {
                    "编辑身份组"
                },
                "权限适用于本社区所有频道。分配后将替代普通成员权限。",
                "保存身份组",
            ),
            Dialog::Groups(user) => (
                if user.is_some() {
                    "分配身份组"
                } else {
                    "社区身份组"
                },
                "",
                "",
            ),
            Dialog::Invite if !self.data.can(perm::INVITE) => {
                ("社区选项", "当前身份组无法查看邀请码。", "")
            }
            Dialog::Invite => (
                "邀请成员",
                "让朋友连接相同的服务器，在「加入社区」中填写下方邀请码。",
                "",
            ),
            Dialog::Member(_) => ("社区成员", "", ""),
            Dialog::Confirm("rotate_invite", _) => (
                "更换邀请码",
                "更换后，旧邀请码和网页邀请链接将立即失效。",
                "确认更换邀请码",
            ),
            Dialog::Confirm(op, _) => (
                "确认操作",
                match op {
                    "logout_others" => "仅保留当前登录，其他登录的通话也会结束。",
                    "remove_friend" => "移除该好友或取消这条申请？",
                    "delete_message" => "永久删除这条消息及附件？",
                    "delete_group" => "删除身份组？组内所有人将恢复普通成员权限，包括发言和语音。",
                    "delete_channel" => "永久删除整个频道及消息记录？",
                    "leave_server" => "离开该社区？重新加入需要邀请码。",
                    _ => "确定将该成员移出社区？",
                },
                "确认",
            ),
        };
        let mut card = col()
            .w(px(if d == Dialog::Inbox { 736. } else { 440. }))
            .p(px(24.))
            .rounded(px(19.))
            .bg(rgb(PANEL))
            .gap(px(16.))
            .child(row().child(bold(title, 20., WHITE)).child(fill()).child(
                tool("dismiss", "x", "关闭").on_click(cx.listener(|s, _, _, cx| {
                    if !s.busy {
                        s.modal = None;
                        s.error.clear();
                        cx.notify();
                    }
                })),
            ));
        if !hint.is_empty() {
            card = card.child(text(hint, 14., LIGHT));
        }
        match d {
            Dialog::Inbox => card = card.child(self.inbox_panel(cx)),
            Dialog::Group(g) => card = card.child(self.group_editor(g, cx)),
            Dialog::Groups(target) => card = card.child(self.group_list(target, cx)),
            Dialog::Sharing => card = card.child(self.share_options(cx)),
            Dialog::Volume(id) => card = card.child(self.peer_options(id, cx)),
            Dialog::Emoji => {
                let mut emojis = row().flex_wrap().gap(px(6.));
                for (i, symbol) in [
                    "👍", "❤️", "😂", "🎉", "🔥", "👏", "🥰", "👋", "😎", "🎮", "🎧", "✨", "🍿",
                    "😉", "🤝", "🚀",
                ]
                .iter()
                .copied()
                .enumerate()
                {
                    emojis = emojis.child(
                        button(("reaction", i))
                            .size(px(43.))
                            .child(text(symbol, 23., WHITE))
                            .on_click(cx.listener(move |s, _, w, cx| {
                                s.draft.update(cx, |v, cx| {
                                    v.set_value(format!("{}{symbol}", v.value()), w, cx);
                                    v.focus(w, cx);
                                });
                                s.modal = None;
                                cx.notify();
                            })),
                    );
                }
                card = card.child(emojis);
            }
            Dialog::Settings | Dialog::Sound | Dialog::Device(_) => {
                unreachable!("settings workspace")
            }
            Dialog::Invite => {
                if self.data.can(perm::INVITE) {
                    let invite = st(self.data.community(), "invite");
                    card = card
                        .child(text(self.client.addr.clone(), 13., SOFT).truncate())
                        .child(
                            text(invite.clone(), 14., MINT)
                                .p(px(12.))
                                .bg(rgb(BG))
                                .rounded(px(9.)),
                        )
                        .child(solid("copy", "复制邀请码", "copy").on_click(cx.listener(
                            move |s, _, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(invite.clone()));
                                s.notify("已复制邀请码");
                                s.modal = None;
                                cx.notify();
                            },
                        )));
                }
                if self.data.can(perm::ROTATE) {
                    card = card.child(chip("rotate", "refresh-cw", "更换邀请码").on_click(
                        cx.listener(|s, _, w, cx| {
                            s.open(Dialog::Confirm("rotate_invite", 0), w, cx)
                        }),
                    ));
                }
                if self.data.community()["role"] != "owner" {
                    card = card.child(chip("leave", "log-out", "退出社区").on_click(cx.listener(
                        |s, _, w, cx| s.open(Dialog::Confirm("leave_server", 0), w, cx),
                    )));
                }
            }
            Dialog::Member(n) => {
                let member = find(&self.data.members, n);
                let name = st(member, "name");
                let role = st(member, "role");
                card = card.child(
                    row()
                        .gap(px(12.))
                        .child(self.avatar(n, 42.))
                        .child(bold(name.clone(), 16., WHITE).truncate())
                        .child(badge(groups::member_label(member), ACCENT, SELECTED)),
                );
                if n != id(&self.user) {
                    let friend = find(&self.data.friends, n);
                    if friend["status"] == "friend" {
                        card = card.child(
                            chip("dm", "messages-square", "发送私信")
                                .on_click(cx.listener(move |s, _, w, cx| s.select(0, n, w, cx))),
                        );
                    } else if friend.is_null() {
                        card = card.child(chip("add", "user-plus", "添加好友").on_click(
                            cx.listener(move |s, _, _, cx| {
                                s.run(json!({"op":"add_friend","name":name}), cx);
                                cx.notify();
                            }),
                        ));
                    }
                    let owner = self.data.community()["role"] == "owner";
                    if self.data.groups_enabled() && role == "member" {
                        card = card.child(chip("assign", "shield", "分配身份组").on_click(
                            cx.listener(move |s, _, w, cx| s.open(Dialog::Groups(Some(n)), w, cx)),
                        ));
                    }
                    if owner {
                        let promote = role == "member";
                        card=card.child(chip("set-role","shield",if promote{"设为管理员"}else{"改为普通成员"}).on_click(cx.listener(move|s,_,_,cx|{
                            s.run(json!({"op":"set_role","server":s.data.server,"user":n,"role":if promote{"admin"}else{"member"}}),cx);cx.notify();
                        })));
                    }
                    if owner
                        || self.data.can(perm::KICK)
                            && role == "member"
                            && (member["group"].is_null()
                                || self.data.community()["role"] == "admin")
                    {
                        card = card.child(chip("kick", "x", "移出社区").on_click(cx.listener(
                            move |s, _, w, cx| s.open(Dialog::Confirm("kick", n), w, cx),
                        )));
                    }
                }
            }
            Dialog::Message(mid) => card = card.child(self.message_menu(mid, cx)),
            Dialog::Search => card = card.child(field(&self.arg, "search", false)),
            Dialog::Password => {
                if let Some(fields) = &self.password_fields {
                    for input in fields {
                        card = card.child(field(input, "lock", self.busy));
                    }
                }
            }
            Dialog::Confirm(..) => (),
            _ => card = card.child(field(&self.arg, "pencil", self.busy)),
        }
        if self.voice_rules_supported {
            let rules = match d {
                Dialog::Voice => Some(0),
                Dialog::EditChannel(id) => {
                    find(&self.data.channels, id)["voice_restrictions"].as_i64()
                }
                _ => None,
            };
            if let Some(disabled) = rules {
                card = card
                    .child(self.voice_rules_editor(self.voice_rules_draft.unwrap_or(disabled), cx));
            }
        }
        if let Some(input) = self.invite_input() {
            let hint = if matches!(d, Dialog::EditCommunity(_)) {
                card = card.child(text(
                    format!("当前邀请码：{}", st(self.data.community(), "invite")),
                    13.,
                    MINT,
                ));
                "留空保留原码。填写新码后，旧码和旧链接立即失效。"
            } else {
                "留空自动生成随机码，适合私密社区。"
            };
            card = card.child(field(input, "user-plus", self.busy)).child(text(
                format!("{hint}可用 4–24 位英文字母、数字、- 和 _，不区分大小写。"),
                13.,
                SOFT,
            ));
        }
        if !action.is_empty() {
            card = card.child(
                solid(
                    "submit",
                    if self.busy { "处理中…" } else { action },
                    "check",
                )
                .on_click(cx.listener(|s, _, win, cx| {
                    s.submit(win, cx);
                    cx.notify();
                })),
            );
        }
        if matches!(d, Dialog::Community | Dialog::Join) {
            let join = d == Dialog::Community;
            card = card.child(
                button("switch-dialog")
                    .h(px(30.))
                    .child(text(
                        if join {
                            "我有邀请码，加入社区"
                        } else {
                            "创建新社区"
                        },
                        14.,
                        MINT,
                    ))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.open(
                            if join {
                                Dialog::Join
                            } else {
                                Dialog::Community
                            },
                            w,
                            cx,
                        )
                    })),
            );
        }
        if !self.error.is_empty() {
            card = card.child(text(self.error.clone(), 14., RED));
        }
        col()
            .absolute()
            .inset_0()
            .bg(rgba(0x050609bb))
            .items_center()
            .justify_center()
            .occlude()
            .child(
                div()
                    .id("dialog-scroll")
                    .max_h(relative(0.96))
                    .overflow_y_scroll()
                    .child(card.with_animation("panel-entry", entrance(), |card, t| {
                        card.relative().top(px(12. * (1. - t))).opacity(t)
                    })),
            )
    }
}

impl Render for Desk {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.modal != Some(Dialog::Password) {
            self.password_fields = None;
        }
        if std::mem::take(&mut self.clear_inputs) {
            cx.defer_in(w, |s, w, cx| {
                clear(&s.password, w, cx);
                s.restore_draft(w, cx);
                if s.page == Page::Login {
                    focus(&s.username, w, cx);
                }
            });
        }
        if self.section != Section::Keys || self.modal != Some(Dialog::Settings) {
            self.keys.recording = None;
        }
        let home = self.page == Page::Home;
        let mut root = col()
            .track_focus(&self.shortcuts)
            .child(shortcuts::mouse_listener(cx))
            .capture_key_down(
                cx.listener(|s, event: &KeyDownEvent, w, cx| s.shortcut(event, w, cx)),
            )
            .on_modifiers_changed(cx.listener(|s, e: &ModifiersChangedEvent, _, _| {
                if s.keys.release_modifiers(e.modifiers) && s.ready() {
                    s.apply_mic();
                }
            }))
            .capture_key_up(cx.listener(|s, e: &KeyUpEvent, _, _| {
                s.release_key(Some(&e.keystroke));
            }))
            .size_full()
            .relative()
            .font_family(crate::UI_FONT)
            .text_color(rgb(WHITE))
            .bg(rgb(BG))
            .child(
                TitleBar::new().bg(rgb(0x11142a)).border_0().child(
                    row()
                        .gap(px(9.))
                        .pl(px(6.))
                        .child(app_icon())
                        .child(text("4dm  社区", 12., WHITE))
                        .child(badge(env!("CARGO_PKG_VERSION"), LIGHT, BUTTON)),
                ),
            );
        let preferences = matches!(
            self.modal,
            Some(Dialog::Settings | Dialog::Sound | Dialog::Device(_))
        );
        if !preferences || self.section != Section::Studio || self.call.is_some() {
            self.audio.studio.stop();
        }
        if home && !preferences {
            let mut content = row().flex_1().min_h_0().w_full();
            let expanded = self.in_call() && self.call.as_ref().is_some_and(|c| c.expanded);
            if !expanded {
                content = content.child(self.rail(cx)).child(self.sidebar(cx));
            }
            if self.in_call() {
                let call = self.call.as_ref().unwrap();
                content = content.child(self.voice_view(call, w, cx));
                if self.show_chat && !expanded {
                    content = content.child(
                        div()
                            .w(px(335.))
                            .flex_shrink_0()
                            .h_full()
                            .flex()
                            .bg(rgb(PANEL))
                            .child(self.chat(cx)),
                    );
                }
            } else if self.data.server == 0 && self.data.target == 0 {
                content = content.child(self.contacts(cx));
            } else {
                content = content.child(self.chat(cx));
                if self.data.server != 0 {
                    content = content.child(self.members(cx));
                }
            }
            if self.call.is_none()
                && self.direct_calls
                && let Some(caller) = self
                    .data
                    .friends
                    .iter()
                    .find(|f| f["incoming_call"].is_string())
            {
                let peer = id(caller);
                let ring = st(caller, "incoming_call");
                let decline = chip("decline-call", "phone-off", "拒绝")
                    .bg(rgb(0x733747))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        let req = json!({"op":"rtc_decline","user":peer,"answer":ring,
                            "session":uuid::Uuid::new_v4().simple().to_string()});
                        s.run(req, cx);
                    }));
                let answer = solid("answer-call", "接听", "phone")
                    .h(px(36.))
                    .on_click(cx.listener(move |s, _, w, cx| s.direct_call(peer, w, cx)));
                root = root.child(
                    row()
                        .h(px(60.))
                        .flex_shrink_0()
                        .px(px(20.))
                        .gap(px(12.))
                        .bg(rgb(0x1b3b33))
                        .child(self.avatar(peer, 35.))
                        .child(
                            bold(
                                format!("{} 邀请你进行语音通话", st(caller, "name")),
                                15.,
                                WHITE,
                            )
                            .flex_1()
                            .truncate(),
                        )
                        .child(decline)
                        .child(answer),
                );
            }
            root = root.child(content);
        } else if !home {
            root = root.child(
                div()
                    .flex_1()
                    .min_h_0()
                    .child(self.signin(w.viewport_size(), cx)),
            );
        }
        let scene = if preferences {
            Some((
                self.section as usize,
                self.section.scene(self.audio.prefs.volumes),
            ))
        } else if self.modal == Some(Dialog::Inbox) {
            Some(self.inbox.scene())
        } else {
            None
        };
        self.motion.frame(scene, w, cx);
        if preferences {
            root = root.child(self.settings_view(w.viewport_size(), cx));
        } else if let Some(d) = self.modal {
            root = root.child(self.panel(d, cx));
        }
        let err = home && self.modal.is_none() && !self.error.is_empty();
        if !self.info.is_empty() || err {
            root = root.child(
                row()
                    .absolute()
                    .bottom(px(90.))
                    .w_full()
                    .justify_center()
                    .child(
                        row()
                            .max_w(px(540.))
                            .bg(rgb(0x343958))
                            .rounded(px(10.))
                            .px(px(16.))
                            .py(px(10.))
                            .child(text(
                                if err {
                                    self.error.clone()
                                } else {
                                    self.info.clone()
                                },
                                14.,
                                if err { RED } else { WHITE },
                            ))
                            .when(err, |r| {
                                r.child(tool("clear-error", "x", "关闭").on_click(cx.listener(
                                    |s, _, _, cx| {
                                        s.error.clear();
                                        cx.notify();
                                    },
                                )))
                            }),
                    ),
            );
        }
        root
    }
}
