#![cfg_attr(windows, windows_subsystem = "windows")]
mod audio;
mod avatars;
mod credentials;
mod i18n;
mod icons;
mod native;
mod net;
mod view;
use audio::{
    Controls, MemberVolume, Sound,
    cues::{self, Cue},
};
use gpui::*;
use gpui_component::{
    Root, Theme, ThemeMode,
    input::{InputEvent, InputState},
    slider::{SliderEvent, SliderState},
};
use i18n::{Language, tr};
use net::{Link, Update};
use serde::{Deserialize, Serialize};
use sonora::{
    Change, Command, Event, Id, PROTOCOL, State, Target, User, beside, load, save, valid_label,
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    time::{Duration, Instant},
};

const DEFAULT_WINDOW_SIZE: Size<Pixels> = size(px(400.), px(600.));
const MIN_WINDOW_SIZE: Size<Pixels> = DEFAULT_WINDOW_SIZE;

#[derive(Serialize, Deserialize, Clone)]
enum BookmarkPassword {
    Saved(Vec<u8>),
    Automatic(Vec<u8>),
}
#[derive(Serialize, Deserialize, Clone)]
#[serde(deny_unknown_fields)]
struct Bookmark {
    #[serde(skip_serializing_if = "Option::is_none")]
    avatar: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    password: Option<BookmarkPassword>,
    custom_name: bool,
    address: String,
    name: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Preferences {
    address: String,
    nickname: String,
    sound: Sound,
    bookmarks: Vec<Bookmark>,
    admin_keys: HashMap<String, Vec<u8>>,
    light: bool,
    language: Language,
    close_to_tray: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    window_size: Option<Size<Pixels>>,
    identity: String,
    #[serde(deserialize_with = "Option::deserialize")]
    auto_connect: Option<String>,
    pins: HashMap<String, String>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    room_passwords: HashMap<String, HashMap<Id, Vec<u8>>>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    member_volumes: HashMap<String, MemberVolume>,
    muted: bool,
    deaf: bool,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            address: net::address("127.0.0.1"),
            nickname: format!("访客{:04}", rand::random::<u16>() % 10000),
            sound: Sound::default(),
            bookmarks: vec![],
            admin_keys: HashMap::new(),
            light: false,
            language: Language::default(),
            close_to_tray: true,
            window_size: None,
            identity: format!("{:032x}", rand::random::<u128>()),
            auto_connect: None,
            pins: HashMap::new(),
            room_passwords: HashMap::new(),
            member_volumes: HashMap::new(),
            muted: false,
            deaf: false,
        }
    }
}
impl Preferences {
    fn read(file: &std::path::Path) -> anyhow::Result<Self> {
        if !file.try_exists()? {
            return Ok(Self::default());
        }
        let prefs: Self = load(file)?;
        anyhow::ensure!(
            prefs.member_volumes.values().all(MemberVolume::valid),
            "成员音量无效"
        );
        anyhow::ensure!((4..=254).contains(&prefs.sound.binding), "发言键无效");
        anyhow::ensure!(
            (-70..=-10).contains(&prefs.sound.threshold),
            "语音激活阈值无效"
        );
        anyhow::ensure!(
            prefs.identity.len() == 32 && prefs.identity.bytes().all(|c| c.is_ascii_hexdigit()),
            "身份 ID 无效"
        );
        Ok(prefs)
    }
    fn volume_key(&self, user: &User) -> Option<String> {
        Some(format!(
            "{}/{}",
            self.pins.get(&self.address)?,
            user.identity
        ))
    }
    fn room_secret(&self, room: Id, bytes: &[u8], encrypt: bool) -> Option<Vec<u8>> {
        let pin = self.pins.get(&self.address)?;
        let scope = format!("{pin}/channel/{room}");
        credentials::transform(bytes, &self.address, &scope, encrypt).ok()
    }
    fn room_password(&self, room: Id) -> Option<String> {
        let blob = self.room_passwords.get(&self.address)?.get(&room)?;
        String::from_utf8(self.room_secret(room, blob, false)?).ok()
    }
    fn remember_room_password(&mut self, room: Id, password: &str) -> bool {
        if password.is_empty() {
            return false;
        }
        let Some(blob) = self.room_secret(room, password.as_bytes(), true) else {
            return false;
        };
        self.room_passwords
            .entry(self.address.clone())
            .or_default()
            .insert(room, blob);
        true
    }
    fn retain_room_passwords(&mut self, keep: impl Fn(Id) -> bool) -> bool {
        let Some(rooms) = self.room_passwords.get_mut(&self.address) else {
            return false;
        };
        let count = rooms.len();
        rooms.retain(|&id, _| keep(id));
        let changed = rooms.len() != count;
        if rooms.is_empty() {
            self.room_passwords.remove(&self.address);
        }
        changed
    }
    fn sync_room_passwords(
        &mut self,
        state: &State,
        current: Id,
        pending: &mut Option<PendingJoin>,
    ) -> bool {
        let locked = |id| state.room(id).is_some_and(|room| room.locked);
        let mut changed = self.retain_room_passwords(locked);
        // Status and membership updates may arrive before the join is accepted.
        if let Some(join) = pending.take_if(|join| join.room == current || !locked(join.room))
            && join.room == current
            && locked(current)
            && let Some(password) = join.entered
        {
            changed |= self.remember_room_password(current, &password);
        }
        changed
    }
    fn password_blob(&self, address: &str) -> Option<&[u8]> {
        let mark = self.bookmarks.iter().find(|b| b.address == address)?;
        match mark.password.as_ref()? {
            BookmarkPassword::Saved(blob) | BookmarkPassword::Automatic(blob) => Some(blob),
        }
    }
    fn saved_password(&self, address: &str) -> std::result::Result<String, &'static str> {
        let Some(blob) = self.password_blob(address) else {
            return Ok(String::new());
        };
        let pin = self
            .pins
            .get(address)
            .map(String::as_str)
            .unwrap_or_default();
        credentials::transform(blob, address, pin, false)
            .ok()
            .and_then(|v| String::from_utf8(v).ok())
            .ok_or("无法解密已保存的服务器密码，请重新输入或编辑书签")
    }
    fn login_admin_key(&self, typed: &str) -> std::result::Result<String, &'static str> {
        // Collapsing the editor only changes its visibility.
        let typed = typed.trim();
        if !typed.is_empty() {
            return Ok(typed.to_owned());
        }
        let Some(blob) = self.admin_keys.get(&self.address) else {
            return Ok(String::new());
        };
        self.pins
            .get(&self.address)
            .and_then(|pin| credentials::transform(blob, &self.address, pin, false).ok())
            .and_then(|v| String::from_utf8(v).ok())
            .filter(|key| !key.is_empty())
            .ok_or("无法解密此服务器的管理密钥，请重新输入或选择忘记密钥")
    }
    // Before the first successful login there is no certificate pin yet.
    fn record_login(
        &mut self,
        address: &str,
        pin: &str,
        password: &str,
    ) -> std::io::Result<Option<Vec<u8>>> {
        let encrypted = if password.is_empty() {
            None
        } else {
            Some(credentials::transform(
                password.as_bytes(),
                address,
                pin,
                true,
            )?)
        };
        if let Some(mark) = self.bookmarks.iter_mut().find(|b| b.address == address) {
            if matches!(mark.password, Some(BookmarkPassword::Saved(_))) {
                mark.password = encrypted.clone().map(BookmarkPassword::Saved);
            } else if self.auto_connect.as_deref() == Some(address) {
                mark.password = encrypted.clone().map(BookmarkPassword::Automatic);
            }
        }
        Ok(encrypted)
    }
    fn save_bookmark(
        &mut self,
        index: Option<usize>,
        name: String,
        raw: &str,
        password: Option<&str>,
        auto: bool,
        cached: Option<&(String, Vec<u8>)>,
    ) -> std::result::Result<(), &'static str> {
        if !valid_label(&name, 64) {
            return Err("书签名称需要 1–64 个字符");
        }
        let address =
            net::bookmark_address(raw).ok_or("请填写有效的主机名或 IP 地址，端口范围为 1–65535")?;
        if self
            .bookmarks
            .iter()
            .enumerate()
            .any(|(i, b)| Some(i) != index && b.address == address)
        {
            return Err("该地址已在书签中，请编辑已有书签");
        }
        let encrypted = if let Some(pw) = password.filter(|pw| !pw.is_empty()) {
            if pw.len() > 256 || pw.chars().any(char::is_control) {
                return Err("服务器密码无效，最多 256 字节");
            }
            let pin = self
                .pins
                .get(&address)
                .map(String::as_str)
                .unwrap_or_default();
            Some(BookmarkPassword::Saved(
                credentials::transform(pw.as_bytes(), &address, pin, true)
                    .map_err(|_| "服务器密码加密失败，未保存书签")?,
            ))
        } else {
            None
        };
        let mut was_auto = false;
        if let Some(i) = index {
            let mark = self.bookmarks.get_mut(i).ok_or("找不到这条书签")?;
            was_auto = self.auto_connect.as_ref() == Some(&mark.address);
            if mark.address != address || password.is_some() {
                mark.password = encrypted;
            }
            if mark.address != address {
                mark.avatar = None;
            }
            mark.custom_name |= mark.name != name || mark.address != address;
            mark.name = name;
            mark.address = address.clone();
        } else {
            self.bookmarks.push(Bookmark {
                avatar: None,
                name,
                address: address.clone(),
                password: encrypted,
                custom_name: true,
            });
        }
        // A name-only change must preserve the encrypted password for the same endpoint.
        if auto && self.auto_connect.as_ref() != Some(&address) {
            self.select_auto(
                Some(address),
                if password.is_none() { cached } else { None },
            );
        } else if !auto && was_auto {
            self.select_auto(None, None);
        }
        Ok(())
    }
    fn delete_bookmark(&mut self, index: usize, session: &mut Option<(String, Vec<u8>)>) {
        if index >= self.bookmarks.len() {
            return;
        }
        let mark = self.bookmarks.remove(index);
        if session
            .as_ref()
            .is_some_and(|(host, _)| *host == mark.address)
        {
            *session = None;
        }
        if self.auto_connect.as_ref() == Some(&mark.address) {
            self.auto_connect = None;
        }
    }
    fn automatic(&self) -> Option<String> {
        self.auto_connect
            .clone()
            .filter(|a| self.bookmarks.iter().any(|b| b.address == *a))
    }
    fn forget_automatic_password(&mut self) {
        if let Some(b) = self
            .bookmarks
            .iter_mut()
            .find(|b| Some(&b.address) == self.auto_connect.as_ref())
            && matches!(b.password, Some(BookmarkPassword::Automatic(_)))
        {
            b.password = None;
        }
    }
    fn select_auto(&mut self, address: Option<String>, cached: Option<&(String, Vec<u8>)>) {
        if self.auto_connect == address {
            return;
        }
        self.forget_automatic_password();
        if let Some((host, blob)) = cached
            && Some(host) == address.as_ref()
            && let Some(b) = self.bookmarks.iter_mut().find(|b| b.address == *host)
            && b.password.is_none()
        {
            b.password = Some(BookmarkPassword::Automatic(blob.clone()));
        }
        self.auto_connect = address;
    }
}
// None until the server confirms our initial state. The handshake treats any
// queued command as cancellation. Keep the last enqueued pair on backpressure.
fn sync_status(
    sent: &mut Option<(bool, bool)>,
    prefs: &Preferences,
    commands: &tokio::sync::mpsc::Sender<Command>,
) {
    let (muted, deaf) = (prefs.muted, prefs.deaf);
    if sent.is_some_and(|old| old != (muted, deaf))
        && commands.try_send(Command::Status { muted, deaf }).is_ok()
    {
        *sent = Some((muted, deaf));
    }
}

// Keep the local conversation key stable. Only the destination on the wire
// changes when the same identity rejoins with a new connection ID.
struct PrivateChat {
    key: Id,
    peer: Id,
    identity: String,
    name: String,
}
impl PrivateChat {
    fn new(user: &User) -> Self {
        Self {
            key: user.id,
            peer: user.id,
            identity: user.identity.clone(),
            name: user.name.clone(),
        }
    }
    fn rejoin(chats: &mut [Self], user: &User, world: &State) {
        if let Some(chat) = chats
            .iter_mut()
            .find(|chat| chat.identity == user.identity && world.user(chat.peer).is_none())
        {
            chat.peer = user.id;
            chat.name.clone_from(&user.name);
        }
    }
}

struct Line {
    time: String,
    target: Target,
    author: String,
    text: String,
}

fn chat_log_line(world: &State, from: Id, name: &str, to: Target, text: &str) -> String {
    // Use the original recipient, before mapping incoming DMs to the sender's tab.
    let dest = match to {
        Target::Server => "全服".to_owned(),
        Target::Channel(id) => format!(
            "频道 #{id} {:?}",
            world.room(id).map_or("", |r| r.name.as_str())
        ),
        Target::Private(id) => format!(
            "私聊 #{id} {:?}",
            world.user(id).map_or("", |u| u.name.as_str())
        ),
    };
    format!("消息 #{from} {name:?} 目标={dest} 正文={text:?}")
}
#[derive(Clone, Copy)]
enum MenuTarget {
    Selection,
    Bookmark(usize),
}
#[derive(Clone, Copy, PartialEq)]
enum BookmarkEdit {
    New,
    Manager(usize),
    Sidebar(usize),
}
impl BookmarkEdit {
    fn index(self) -> Option<usize> {
        match self {
            Self::New => None,
            Self::Manager(i) | Self::Sidebar(i) => Some(i),
        }
    }
}
#[derive(Clone, Copy, PartialEq)]
enum SettingsTab {
    General,
    Voice,
    About,
}
#[derive(Clone, Copy, PartialEq)]
enum Panel {
    Avatar(Id),
    Details,
    Bookmarks,
    BookmarkForm(BookmarkEdit),
    DeleteBookmark(BookmarkEdit),
    Settings(SettingsTab),
    Server,
    New(Option<Id>),
    Edit(Id),
    Nickname,
    Delete(Id),
    Kick(Id),
    Move(Id),
    Join(Id),
    Mode,
}
#[derive(Clone, Copy, PartialEq)]
enum Pick {
    None,
    Server,
    Room(Id),
    Person(Id),
}
type Field = Entity<InputState>;
type Ctx<'a> = Context<'a, Client>;
struct PendingJoin {
    room: Id,
    // A cached attempt needs no write on success.
    entered: Option<String>,
}
// Chat and its server echoes share one ordered QUIC stream. Never replay a
// missing echo automatically: the original may already have been delivered.
#[derive(Default)]
struct Outbox {
    pending: VecDeque<(Target, String)>,
    unconfirmed: Vec<String>,
}
impl Outbox {
    fn confirm(&mut self, target: Target, text: &str) {
        if let Some(index) = self
            .pending
            .iter()
            .position(|(to, body)| *to == target && body == text)
        {
            // Replies are ordered. An earlier message without an echo was not
            // confirmed, even if the server only returned a generic error.
            self.unconfirmed
                .extend(self.pending.drain(..index).map(|(_, text)| text));
            self.pending.pop_front();
        }
    }
    fn disconnected(&mut self) {
        self.unconfirmed
            .extend(self.pending.drain(..).map(|(_, text)| text));
    }
}
struct Client {
    avatars: avatars::Avatars,
    prefs: Preferences,
    cues: cues::Player,
    can_save: bool,
    save_pending: Option<Instant>,
    addr: Field,
    bookmark_addr: Field,
    bookmark_auto: bool,
    nick: Field,
    password: Field,
    admin: Field,
    draft: Field,
    edit: Field,
    link: Option<Link>,
    id: Id,
    world: State,
    snapshot_at: Instant,
    pending_join: Option<PendingJoin>,
    copied_ip: Option<(Id, Instant)>,
    members: HashMap<Id, sonora::Network>,
    local_quality: sonora::Quality,
    watching: Option<Id>,
    sent_status: Option<(bool, bool)>,
    auto_pending: bool,
    session_password: Option<(String, Vec<u8>)>,
    pending_password: String,
    binding: bool,
    native_ready: bool,
    pending_admin: String,
    extra: Field,
    limit: Field,
    server_password: Field,
    bitrate: u16,
    remove_password: bool,
    validation: String,
    inputs: Vec<String>,
    outputs: Vec<String>,
    devices_open: Option<bool>,
    test: Option<audio::Test>,
    testing: bool,
    audio_error: String,
    speaking: HashMap<Id, Instant>,
    volume_slider: Entity<SliderState>,
    selected: Pick,
    collapsed: HashSet<Id>,
    panel: Option<Panel>,
    advanced: bool,
    tab: Target,
    private: Vec<PrivateChat>,
    unread: HashSet<Target>,
    lines: VecDeque<Line>,
    chat_log: sonora::daily_log::LogWriter,
    scroll: ScrollHandle,
    message: String,
    focus: FocusHandle,
    text_fields: Vec<FocusHandle>,
    placeholders: Vec<(Field, &'static str)>,
    menu: Option<(Point<Pixels>, MenuTarget)>,
    drafts: HashMap<Target, String>,
    outbox: Outbox,
}

fn set(input: &Field, value: String, w: &mut Window, cx: &mut Ctx) {
    input.update(cx, |i, cx| i.set_value(value, w, cx));
}
fn focus(input: &Field, w: &mut Window, cx: &mut Ctx) {
    input.update(cx, |i, cx| i.focus(w, cx));
}
impl Client {
    fn new(result: anyhow::Result<Preferences>, w: &mut Window, cx: &mut Ctx) -> Self {
        let can_save = result.is_ok();
        let message = result
            .as_ref()
            .err()
            .map(|e| format!("{e}，本次不覆盖原文件"))
            .unwrap_or_default();
        let mut prefs = result.unwrap_or_default();
        i18n::apply(prefs.language);
        view::apply_theme(prefs.light, w, cx);
        let auto_pending = prefs.automatic();
        if let Some(addr) = &auto_pending {
            prefs.address = addr.clone()
        }
        let native_ready = native::install(w);
        let mut placeholders = Vec::new();
        let mut field = |label: &'static str, initial: String, secret: bool| {
            let input = cx.new(|cx| {
                InputState::new(w, cx)
                    .default_value(initial)
                    .placeholder(tr(label))
                    .masked(secret)
            });
            placeholders.push((input.clone(), label));
            input
        };
        let addr = field("主机或 IP 地址，可带端口", prefs.address.clone(), false);
        let bookmark_addr = field("主机名或 IP 地址，默认端口 2303", String::new(), false);
        let nick = field("输入昵称", prefs.nickname.clone(), false);
        let password = field("可选", String::new(), true);
        let admin = field("填写 server.json 中的 admin_key", String::new(), true);
        let draft = field("输入消息，按 Enter 发送", String::new(), false);
        let edit = field("输入名称", String::new(), false);
        let extra = field("输入说明（可选）", String::new(), false);
        let limit = field("人数上限", String::new(), false);
        let server_password = field("输入密码", String::new(), true);
        let volume_slider = cx.new(|_| {
            SliderState::new()
                .max(MemberVolume::MAX as f32)
                .step(1.)
                .default_value(MemberVolume::default().percent() as f32)
        });
        cx.subscribe(&volume_slider, |this, _, event: &SliderEvent, cx| {
            if let (Some((_, MenuTarget::Selection)), Pick::Person(id)) = (this.menu, this.selected)
            {
                let SliderEvent::Change(value) = event;
                let percent = value.start().round() as u16;
                if this.member_volume(id) != percent {
                    this.change_volume(id, |v| v.set(percent));
                    cx.notify();
                }
            }
        })
        .detach();
        cx.subscribe_in(&addr, w, |this, _, evt: &InputEvent, w, cx| {
            if matches!(evt, InputEvent::Change) {
                // A manually entered admin key belongs to the current form. Saved
                // credentials are looked up by the final address when connecting.
                set(&this.password, String::new(), w, cx);
                cx.notify()
            }
        })
        .detach();
        let mut text_fields = Vec::new();
        for (input, _) in &placeholders {
            text_fields.push(input.focus_handle(cx));
            cx.subscribe_in(input, w, |this, source, event: &InputEvent, w, cx| {
                if matches!(event, InputEvent::Focus | InputEvent::Blur) {
                    this.sync_typing(w);
                }
                if source == &this.bookmark_addr && matches!(event, InputEvent::Change) {
                    this.remove_password = false;
                    cx.notify();
                }
                if let InputEvent::PressEnter { .. } = event {
                    if source == &this.draft && this.panel.is_none() {
                        this.send_chat(w, cx)
                    } else if [
                        &this.bookmark_addr,
                        &this.edit,
                        &this.extra,
                        &this.limit,
                        &this.server_password,
                    ]
                    .contains(&source)
                    {
                        this.confirm(w, cx)
                    } else if this.link.is_none() && this.panel.is_none() {
                        this.connect(cx)
                    }
                    cx.notify();
                }
            })
            .detach();
        }
        cx.observe_window_activation(w, |this, w, _| this.sync_typing(w))
            .detach();
        // WASAPI does not always report a disconnected stream promptly. Enumerate
        // off both the UI thread and the real-time capture/playback threads.
        cx.spawn(async move |this, cx| {
            let mut previous = None;
            loop {
                let Ok((input, output, active)) = this.read_with(cx, |client, _| {
                    let sound = &client.prefs.sound;
                    (
                        sound.input.clone(),
                        sound.output.clone(),
                        client.testing || client.room() != 0,
                    )
                }) else {
                    break;
                };
                if active || !input.is_empty() || !output.is_empty() {
                    let (input, output, status) = cx
                        .background_executor()
                        .spawn(async move {
                            let status = [audio::probe(true, &input), audio::probe(false, &output)];
                            (input, output, status)
                        })
                        .await;
                    if this
                        .update(cx, |client, cx| {
                            let sound = &client.prefs.sound;
                            if sound.input != input || sound.output != output {
                                return;
                            }
                            if status[0] == audio::DeviceStatus::Missing {
                                client.set_device(true, String::new());
                                cx.notify();
                            }
                            if status[1] == audio::DeviceStatus::Missing {
                                client.set_device(false, String::new());
                                cx.notify();
                            }
                            if let Some(old) = &previous
                                && status
                                    .iter()
                                    .zip(old)
                                    .any(|(new, prior)| new.default_changed(prior))
                                && let Some(controls) = client
                                    .link
                                    .as_ref()
                                    .map(|l| &l.controls)
                                    .or_else(|| client.test.as_ref().map(|t| &t.controls))
                            {
                                controls.lock().unwrap().reopen_devices = true;
                            }
                        })
                        .is_err()
                    {
                        break;
                    }
                    previous = Some(status);
                } else {
                    previous = None;
                }
                Timer::after(Duration::from_secs(2)).await;
            }
        })
        .detach();
        cx.observe_window_bounds(w, |this, w, _| {
            // GPUI reports the normal placement even while maximized or minimized.
            let size = w.window_bounds().get_bounds().size;
            if size != this.prefs.window_size.unwrap_or(DEFAULT_WINDOW_SIZE) {
                this.prefs.window_size = Some(size);
                this.save_pending = Some(Instant::now());
            }
        })
        .detach();
        cx.spawn_in(w, async move |this, cx| {
            loop {
                Timer::after(Duration::from_millis(50)).await;
                if !matches!(
                    cx.update(|w, cx| this.update(cx, |this, cx| this.poll(w, cx))),
                    Ok(Ok(()))
                ) {
                    break;
                }
            }
        })
        .detach();
        let handle = cx.focus_handle();
        handle.focus(w);
        Self {
            prefs,
            avatars: avatars::Avatars::new(),
            cues: cues::Player::new(),
            can_save,
            save_pending: None,
            addr,
            bookmark_addr,
            bookmark_auto: false,
            nick,
            password,
            admin,
            draft,
            edit,
            link: None,
            id: 0,
            world: State::default(),
            snapshot_at: Instant::now(),
            pending_join: None,
            copied_ip: None,
            members: HashMap::new(),
            local_quality: sonora::Quality::default(),
            watching: None,
            sent_status: None,
            auto_pending: auto_pending.is_some(),
            session_password: None,
            pending_password: String::new(),
            binding: false,
            native_ready,
            pending_admin: String::new(),
            extra,
            limit,
            server_password,
            bitrate: sonora::DEFAULT_BITRATE,
            remove_password: false,
            validation: String::new(),
            inputs: vec![],
            outputs: vec![],
            devices_open: None,
            test: None,
            testing: false,
            audio_error: String::new(),
            speaking: HashMap::new(),
            volume_slider,
            selected: Pick::Server,
            collapsed: HashSet::new(),
            panel: None,
            advanced: false,
            tab: Target::Server,
            private: vec![],
            unread: HashSet::new(),
            lines: VecDeque::new(),
            chat_log: sonora::daily_log::LogWriter::start(beside("logs")),
            scroll: ScrollHandle::new(),
            message,
            focus: handle,
            text_fields,
            placeholders,
            menu: None,
            drafts: HashMap::new(),
            outbox: Outbox::default(),
        }
    }
    fn persist(&mut self) {
        self.save_pending = None;
        if self.can_save
            && let Err(e) = save(&beside("client.json"), &self.prefs)
        {
            self.message = format!("无法保存设置：{e}")
        }
    }
    fn me(&self) -> Option<&User> {
        self.world.user(self.id)
    }
    fn room(&self) -> Id {
        self.me().map_or(0, |u| u.room)
    }
    fn is_admin(&self) -> bool {
        self.me().is_some_and(|u| u.admin)
    }
    fn send(&mut self, cmd: Command) -> bool {
        if let Some(link) = &self.link
            && link.commands.try_send(cmd).is_ok()
        {
            true
        } else {
            self.message = "连接不可用，请稍后重试".into();
            false
        }
    }
    fn play_cue(&self, cue: Cue) {
        self.cues.play(cue, &self.prefs.sound.output);
    }
    fn member_volume(&self, id: Id) -> u16 {
        self.link
            .as_ref()
            .map_or(100, |l| l.playback.lock().unwrap().volume(id).percent())
    }
    fn change_volume(&mut self, id: Id, edit: impl FnOnce(&mut MemberVolume)) {
        let Some(user) = self.world.user(id).filter(|u| u.id != self.id) else {
            return;
        };
        let Some(link) = &self.link else { return };
        let volume = link.playback.lock().unwrap().change_volume(id, edit);
        if let Some(key) = self.prefs.volume_key(user) {
            if volume == MemberVolume::default() {
                self.prefs.member_volumes.remove(&key);
            } else {
                self.prefs.member_volumes.insert(key, volume);
            }
            self.save_pending = Some(Instant::now());
        }
    }
    fn restore_volume(&self, user: &User) {
        if user.id != self.id
            && let Some(link) = &self.link
            && let Some(key) = self.prefs.volume_key(user)
            && let Some(volume) = self.prefs.member_volumes.get(&key)
        {
            link.playback
                .lock()
                .unwrap()
                .change_volume(user.id, |v| *v = *volume);
        }
    }
    fn sync_sound(&mut self, status: bool) {
        if let Some(link) = &self.link {
            link.controls.lock().unwrap().change(|s| {
                s.sound = self.prefs.sound.clone();
                s.muted = self.prefs.muted;
                s.deaf = self.prefs.deaf;
            });
            if status {
                sync_status(&mut self.sent_status, &self.prefs, &link.commands);
            }
        }
        self.persist();
    }
    fn sync_typing(&self, w: &Window) {
        if let Some(link) = &self.link {
            let typing = w.is_window_active() && self.text_fields.iter().any(|f| f.is_focused(w));
            link.controls.lock().unwrap().change(|s| s.typing = typing);
        }
    }
    fn connect(&mut self, cx: &mut Ctx) {
        if self.link.is_some() {
            return;
        }
        self.menu = None;
        let host = self.addr.read(cx).value().trim().to_owned();
        let nick = self.nick.read(cx).value().trim().to_owned();
        if host.is_empty() || host.len() > 255 || !valid_label(&nick, 24) {
            self.message = "请填写服务器地址和 1–24 个字符的昵称".into();
            return;
        }
        self.message.clear();
        self.prefs.address = net::address(&host);
        self.prefs.nickname = nick.clone();
        let pin = self.prefs.pins.get(&self.prefs.address).cloned();
        let state = Controls {
            sound: self.prefs.sound.clone(),
            muted: self.prefs.muted,
            deaf: self.prefs.deaf,
            level: -90,
            ..Default::default()
        };
        let key = match self.prefs.login_admin_key(&self.admin.read(cx).value()) {
            Ok(key) => key,
            Err(message) => {
                self.message = message.into();
                self.advanced = true;
                return;
            }
        };
        let mut password = self.password.read(cx).value().to_string();
        if password.is_empty() {
            match self.prefs.saved_password(&self.prefs.address) {
                Ok(saved) => password = saved,
                Err(e) => {
                    self.message = e.into();
                    return;
                }
            }
        }
        self.pending_password = password.clone();
        self.pending_admin = key.clone();
        let login = Command::Login {
            version: PROTOCOL,
            nick,
            password,
            identity: self.prefs.identity.clone(),
            admin: key,
            muted: state.muted,
            deaf: state.deaf,
        };
        self.link = Some(net::start(self.prefs.address.clone(), pin, login, state));
    }
    fn disconnect(&mut self, reason: String, w: &mut Window) {
        self.avatars.dirty = true;
        self.avatars.close(w);
        if self.id != 0 {
            self.play_cue(Cue::Leave);
        }
        self.stop_test();
        self.pending_admin.clear();
        self.pending_password.clear();
        self.session_password = None;
        self.sent_status = None;
        self.end_binding();

        self.link.take();
        self.menu = None;
        self.drafts.clear();
        self.outbox.disconnected();
        self.world = State::default();
        self.id = 0;
        self.panel = None;
        self.pending_join = None;
        self.copied_ip = None;
        self.selected = Pick::Server;
        self.message = reason;
        self.members.clear();
        self.local_quality = sonora::Quality::default();
        self.watching = None;
        self.tab = Target::Server;
        self.speaking.clear();
        self.private.clear();
        self.unread.clear();
        self.lines.clear();
        self.collapsed.clear();
    }
    fn choose(&mut self, addr: String, w: &mut Window, cx: &mut Ctx) {
        // A bookmark can connect immediately. Never forward a typed key to
        // another bookmark; reselecting the current server preserves it.
        if net::address(&self.addr.read(cx).value()) != addr {
            set(&self.addr, addr, w, cx);
            set(&self.admin, String::new(), w, cx);
            self.advanced = false;
        }
        set(&self.password, String::new(), w, cx);
        self.message.clear();
        focus(&self.nick, w, cx);
    }
    fn connect_bookmark(&mut self, index: usize, w: &mut Window, cx: &mut Ctx) {
        let Some(mark) = self.prefs.bookmarks.get(index) else {
            return;
        };
        let address = mark.address.clone();
        if self.link.is_some() {
            if self.id == 0 || address == self.prefs.address {
                return;
            }
            self.disconnect("已断开连接".into(), w);
            set(&self.nick, self.prefs.nickname.clone(), w, cx);
            set(&self.draft, String::new(), w, cx);
        }
        self.close_panel(w);
        self.choose(address, w, cx);
        self.connect(cx);
    }
    fn delete_bookmark(&mut self, index: usize) {
        if self
            .prefs
            .bookmarks
            .get(index)
            .is_some_and(|b| b.address == self.prefs.address)
        {
            self.pending_password.clear();
        }
        self.avatars.dirty = true;
        self.prefs
            .delete_bookmark(index, &mut self.session_password);
    }
    fn bookmark(&mut self) {
        let address = self.prefs.address.clone();
        if let Some(i) = self
            .prefs
            .bookmarks
            .iter()
            .position(|b| b.address == address)
        {
            self.delete_bookmark(i);
        } else {
            self.avatars.dirty = true;
            self.prefs.bookmarks.push(Bookmark {
                avatar: self.world.avatar.clone(),
                password: None,
                custom_name: false,
                address,
                name: self.world.name.clone(),
            })
        }
        self.persist();
    }
    fn remember_password(&mut self, password: &str, hash: &str) {
        let address = self.prefs.address.clone();
        self.session_password = match self.prefs.record_login(&address, hash, password) {
            Ok(data) => data.map(|blob| (address, blob)),
            Err(_) => {
                self.message = "服务器密码未能保存，请重新编辑书签".into();
                None
            }
        }
    }
    fn toggle_auto(&mut self, address: String) {
        let enable = self.prefs.auto_connect.as_ref() != Some(&address);
        self.prefs
            .select_auto(enable.then_some(address), self.session_password.as_ref());
        self.persist();
    }
    fn start_binding(&mut self) {
        if !self.native_ready {
            self.audio_error = "无法监听按键".into();
            return;
        }
        if self.binding {
            self.end_binding();
            return;
        }
        self.binding = true;
        if let Some(l) = &self.link {
            l.controls.lock().unwrap().change(|s| s.binding = true)
        }
        native::listen();
    }
    fn end_binding(&mut self) {
        self.binding = false;
        native::cancel();
        if let Some(l) = &self.link {
            l.controls.lock().unwrap().change(|s| s.binding = false)
        }
    }
    fn can_move(&self, id: Id) -> bool {
        self.world.user(id).is_some_and(|u| {
            u.room != 0 && self.world.rooms.iter().any(|r| !r.locked && r.id != u.room)
        })
    }
    fn room_tab(&self) -> Target {
        if self.room() == 0 {
            Target::Server
        } else {
            Target::Channel(self.room())
        }
    }
    fn join(&mut self, id: Id, w: &mut Window, cx: &mut Ctx) {
        if self.panel == Some(Panel::Details) {
            self.close_panel(w);
        }
        self.menu = None;
        if self.pending_join.is_some() {
            return;
        }
        if id == self.room() {
            self.switch(self.room_tab(), w, cx)
        } else if !self.is_admin() && self.world.room(id).is_some_and(|r| r.locked) {
            if let Some(password) = self.prefs.room_password(id)
                && self.send(Command::Join(id, password))
            {
                self.pending_join = Some(PendingJoin {
                    room: id,
                    entered: None,
                });
            } else {
                self.open(Panel::Join(id), w, cx)
            }
        } else {
            self.send(Command::Join(id, String::new()));
        }
    }
    fn close_panel(&mut self, w: &mut Window) {
        if matches!(self.panel, Some(Panel::Avatar(_))) {
            self.avatars.close(w);
        }
        self.end_binding();
        self.stop_test();
        self.panel = None;
        self.devices_open = None;
        self.focus.focus(w);
    }
    fn stop_test(&mut self) {
        self.test.take();
        if let Some(l) = &self.link {
            l.controls.lock().unwrap().change(|s| s.testing = false);
        }
        self.testing = false;
    }
    fn toggle_test(&mut self) {
        if self.testing {
            self.stop_test();
            return;
        }
        self.audio_error.clear();
        if let Some(l) = &self.link {
            l.controls.lock().unwrap().change(|s| s.testing = true);
        } else {
            self.test = Some(audio::Test::start(self.prefs.sound.clone()));
        }
        self.testing = true;
    }
    fn set_device(&mut self, input: bool, value: String) {
        self.devices_open = None;
        self.audio_error.clear();
        if input {
            self.prefs.sound.input = value
        } else {
            self.prefs.sound.output = value
        }
        if let Some(test) = &self.test {
            test.controls
                .lock()
                .unwrap()
                .change(|s| s.sound = self.prefs.sound.clone());
        }
        self.sync_sound(false)
    }
    fn open(&mut self, p: Panel, w: &mut Window, cx: &mut Ctx) {
        self.close_panel(w);
        self.menu = None;

        self.panel = Some(p);
        self.validation.clear();
        self.remove_password = false;
        self.bitrate = sonora::DEFAULT_BITRATE;
        set(&self.extra, String::new(), w, cx);
        set(&self.server_password, String::new(), w, cx);
        set(&self.limit, "0".to_string(), w, cx);
        let value = match p {
            Panel::BookmarkForm(editor) => {
                let mark = editor.index().and_then(|i| self.prefs.bookmarks.get(i));
                self.bookmark_auto =
                    mark.is_some_and(|b| self.prefs.auto_connect.as_ref() == Some(&b.address));
                set(
                    &self.bookmark_addr,
                    mark.map(|b| b.address.clone()).unwrap_or_default(),
                    w,
                    cx,
                );
                Some(mark.map(|b| b.name.clone()).unwrap_or_default())
            }
            Panel::Settings(SettingsTab::Voice) => {
                self.inputs = audio::names(true);
                self.outputs = audio::names(false);
                self.audio_error.clear();
                None
            }
            Panel::Server => {
                set(&self.extra, self.world.description.clone(), w, cx);
                set(&self.limit, self.world.capacity.to_string(), w, cx);
                Some(self.world.name.clone())
            }
            Panel::Edit(id) => self.world.room(id).cloned().map(|r| {
                self.bitrate = r.bitrate;
                set(&self.extra, r.topic, w, cx);
                set(&self.limit, r.limit.to_string(), w, cx);
                r.name
            }),
            Panel::Join(_) => {
                focus(&self.server_password, w, cx);
                None
            }
            Panel::New(_) => Some(String::new()),
            Panel::Nickname => Some(self.prefs.nickname.clone()),
            _ => None,
        };
        if let Some(text) = value {
            set(&self.edit, text, w, cx);
            focus(&self.edit, w, cx)
        }
    }
    fn finish_editor(&mut self, w: &mut Window, cx: &mut Ctx) {
        match self.panel {
            Some(
                Panel::BookmarkForm(BookmarkEdit::New | BookmarkEdit::Manager(_))
                | Panel::DeleteBookmark(BookmarkEdit::Manager(_)),
            ) => self.open(Panel::Bookmarks, w, cx),
            _ => self.close_panel(w),
        }
    }
    fn confirm(&mut self, w: &mut Window, cx: &mut Ctx) {
        if let Some(Panel::DeleteBookmark(editor)) = self.panel {
            if let Some(i) = editor.index() {
                self.delete_bookmark(i);
                self.persist();
            }
            self.finish_editor(w, cx);
            return;
        }
        let name = self.edit.read(cx).value().trim().to_owned();
        if let Some(Panel::BookmarkForm(editor)) = self.panel {
            let index = editor.index();
            let selected = matches!(editor, BookmarkEdit::Sidebar(_))
                && index
                    .and_then(|i| self.prefs.bookmarks.get(i))
                    .is_some_and(|b| b.address == net::address(&self.addr.read(cx).value()));
            let raw = self.bookmark_addr.read(cx).value();
            let pw = self.server_password.read(cx).value();
            let update = if self.remove_password {
                Some("")
            } else if pw.is_empty() {
                None
            } else {
                Some(pw.as_ref())
            };
            let old_address = index
                .and_then(|i| self.prefs.bookmarks.get(i))
                .map(|b| b.address.clone());
            match self.prefs.save_bookmark(
                index,
                name,
                &raw,
                update,
                self.bookmark_auto,
                self.session_password.as_ref(),
            ) {
                Ok(()) => {
                    self.avatars.dirty = true;
                    let new_address = net::bookmark_address(&raw);
                    if self.session_password.as_ref().is_some_and(|(host, _)| {
                        (update.is_some() && Some(host) == new_address.as_ref())
                            || (Some(host) == old_address.as_ref() && old_address != new_address)
                    }) {
                        self.session_password = None;
                    }
                    if selected
                        && let Some(b) = index.and_then(|i| self.prefs.bookmarks.get(i))
                        && b.address != net::address(&self.addr.read(cx).value())
                    {
                        self.choose(b.address.clone(), w, cx);
                    }
                    self.persist();
                    self.finish_editor(w, cx)
                }
                Err(message) => self.validation = message.into(),
            }
            return;
        }
        let number = self.limit.read(cx).value().trim().parse::<u16>();
        let pw = self.server_password.read(cx).value().to_string();
        let password = if self.remove_password {
            Some(String::new())
        } else if pw.is_empty() {
            None
        } else {
            Some(pw)
        };
        let command = match self.panel {
            Some(Panel::Join(id)) => {
                if self.pending_join.is_none() {
                    self.validation.clear();
                    let entered = password.unwrap_or_default();
                    if self.send(Command::Join(id, entered.clone())) {
                        self.pending_join = Some(PendingJoin {
                            room: id,
                            entered: Some(entered),
                        });
                    } else {
                        self.validation = "发送失败，请重试".into()
                    }
                }
                return;
            }
            Some(p @ (Panel::Edit(_) | Panel::New(_))) => {
                let Ok(limit) = number else {
                    self.validation = "人数上限应为非负整数".into();
                    return;
                };
                let (id, parent) = match p {
                    Panel::Edit(i) => (i, self.world.room(i).and_then(|r| r.parent)),
                    Panel::New(parent) => (0, parent),
                    _ => unreachable!(),
                };
                if !valid_label(&name, 40) {
                    self.validation = "频道名需要 1–40 个字符".into();
                    return;
                }
                let topic = self.extra.read(cx).value().trim().to_owned();
                if topic.len() > 512 {
                    self.validation = "频道说明不能超过 512 字节".into();
                    return;
                }
                Command::SaveRoom(
                    sonora::Room {
                        id,
                        name,
                        parent,
                        topic,
                        limit,
                        bitrate: self.bitrate,
                        locked: false,
                    },
                    password,
                )
            }
            Some(Panel::Server) => {
                let Ok(capacity @ 1..=256) = number else {
                    self.validation = "人数上限应为 1–256".into();
                    return;
                };
                if !valid_label(&name, 64) {
                    self.validation = "服务器名需要 1–64 个字符".into();
                    return;
                }
                let description = self.extra.read(cx).value().trim().to_owned();
                if description.len() > 512 || description.chars().any(char::is_control) {
                    self.validation = "服务器说明应为单行，最多 512 字节".into();
                    return;
                }
                Command::SaveServer {
                    description,
                    name,
                    capacity,
                    password,
                }
            }
            Some(Panel::Nickname) => Command::Rename(name),
            Some(Panel::Delete(id)) => Command::Delete(id),
            Some(Panel::Kick(id)) => Command::Kick(id),
            _ => return,
        };
        if let Command::SaveServer {
            password: Some(pw), ..
        } = &command
        {
            self.pending_password = pw.clone()
        }
        if self.send(command) {
            set(&self.server_password, String::new(), w, cx);
            self.close_panel(w);
        }
    }
    fn switch(&mut self, target: Target, w: &mut Window, cx: &mut Ctx) {
        if self.tab != target {
            self.drafts
                .insert(self.tab, self.draft.read(cx).value().to_string());
            set(
                &self.draft,
                self.drafts.remove(&target).unwrap_or_default(),
                w,
                cx,
            );
        }
        self.tab = target;
        self.unread.remove(&target);
        self.scroll.scroll_to_bottom();
    }
    fn private_target(&mut self, id: Id) -> Option<Target> {
        if let Some(chat) = self.private.iter().find(|c| c.peer == id) {
            return Some(Target::Private(chat.key));
        }
        self.private.push(PrivateChat::new(self.world.user(id)?));
        Some(Target::Private(id))
    }
    fn chat_with(&mut self, id: Id, w: &mut Window, cx: &mut Ctx) {
        if self.panel == Some(Panel::Details) {
            self.close_panel(w);
        }
        if id == self.id {
            return;
        }
        if let Some(target) = self.private_target(id) {
            self.switch(target, w, cx);
            focus(&self.draft, w, cx);
        }
    }
    fn send_chat(&mut self, w: &mut Window, cx: &mut Ctx) {
        let text = self.draft.read(cx).value().trim().to_owned();
        if !text.is_empty() && self.id != 0 {
            let to = match self.tab {
                Target::Private(key) => {
                    let Some(chat) = self
                        .private
                        .iter()
                        .find(|c| c.key == key && self.world.user(c.peer).is_some())
                    else {
                        self.line(self.tab, String::new(), "对方已离线".into());
                        return;
                    };
                    Target::Private(chat.peer)
                }
                tab => tab,
            };
            if !sonora::valid_chat(&text) {
                self.line(self.tab, String::new(), "消息须为单行，最多 1000 字".into());
            } else if self.outbox.pending.len() + self.outbox.unconfirmed.len() >= 64 {
                self.line(
                    self.tab,
                    String::new(),
                    "未确认的消息过多，请先复制保留或稍后再试".into(),
                );
            } else if self.send(Command::Chat(to, text.clone())) {
                self.outbox.pending.push_back((to, text));
                set(&self.draft, String::new(), w, cx);
            }
        }
        focus(&self.draft, w, cx);
    }
    fn line(&mut self, target: Target, author: String, text: String) {
        self.lines.push_back(Line {
            time: chrono::Local::now().format("%H:%M:%S").to_string(),
            target,
            author,
            text,
        });
        if self.lines.len() > 600 {
            self.lines.pop_front();
        }
        if target == self.tab {
            self.scroll.scroll_to_bottom()
        } else {
            self.unread.insert(target);
        }
    }
    fn handle(&mut self, msg: Event, w: &mut Window, cx: &mut Ctx) {
        match msg {
            Event::PasswordChanged(editor) => {
                let password = if editor == self.id {
                    std::mem::take(&mut self.pending_password)
                } else {
                    String::new()
                };
                if let Some(pin) = self.prefs.pins.get(&self.prefs.address).cloned() {
                    self.remember_password(&password, &pin);
                    self.persist()
                }
            }
            Event::Connections(stats) => {
                self.members = stats.into_iter().map(|s| (s.id, s)).collect()
            }
            Event::Notice(s) => self.line(Target::Server, String::new(), s),
            Event::Error(s) if s.starts_with(sonora::CHAT_REJECTED) => {
                if let Some((to, text)) = self.outbox.pending.pop_front() {
                    let target = match to {
                        Target::Private(peer) => self
                            .private
                            .iter()
                            .find(|c| c.peer == peer)
                            .map_or(to, |c| Target::Private(c.key)),
                        _ => to,
                    };
                    if target == self.tab && self.draft.read(cx).value().is_empty() {
                        set(&self.draft, text, w, cx);
                    } else {
                        self.outbox.unconfirmed.push(text);
                    }
                }
                self.line(self.tab, String::new(), s);
            }
            Event::Error(s) => {
                let pending = self.pending_join.take();
                if let Some(join) = &pending
                    && s.starts_with("频道密码错误")
                {
                    if self.prefs.retain_room_passwords(|id| id != join.room) {
                        self.persist();
                    }
                    if join.entered.is_none() && self.panel.is_none() {
                        self.open(Panel::Join(join.room), w, cx);
                    }
                }
                if pending.is_some() && matches!(self.panel, Some(Panel::Join(_))) {
                    self.validation = s;
                    set(&self.server_password, String::new(), w, cx);
                    focus(&self.server_password, w, cx);
                } else {
                    self.line(self.tab, String::new(), s)
                }
            }
            // The network task consumes handshake and disconnect events.
            Event::Welcome(_) | Event::Bye(_) => {}
            Event::Chat {
                from,
                name,
                to,
                text,
            } => {
                if from == self.id {
                    self.outbox.confirm(to, &text);
                }
                let mut target = to;
                if let Target::Private(other) = to {
                    let i = if from == self.id { other } else { from };
                    target = self.private_target(i).unwrap_or(Target::Private(i));
                    if from != self.id && !self.prefs.deaf {
                        self.play_cue(Cue::PrivateMessage);
                    }
                }
                let entry = chat_log_line(&self.world, from, &name, to, &text);
                if !self
                    .chat_log
                    .try_write(chrono::Local::now().fixed_offset(), entry)
                {
                    self.line(
                        Target::Server,
                        String::new(),
                        "聊天日志队列已满，部分消息未保存".into(),
                    );
                }
                self.line(target, name, text);
            }
            Event::Snapshot(state) => {
                for user in &state.users {
                    self.restore_volume(user);
                }
                self.avatars.dirty = true;
                self.world = state;
                self.snapshot_at = Instant::now();
                self.sync_world(sonora::WAITING, w, cx);
            }
            Event::Delta(change) => {
                if let Change::Joined(user) = &change {
                    PrivateChat::rejoin(&mut self.private, user, &self.world);
                    self.restore_volume(user);
                }
                if let Change::Address { id, .. } = &change
                    && self.copied_ip.is_some_and(|(uid, _)| uid == *id)
                {
                    self.copied_ip = None;
                }
                if matches!(
                    change,
                    Change::Avatar { .. } | Change::Joined(_) | Change::Left(_)
                ) {
                    self.avatars.dirty = true;
                }
                let membership_changed = matches!(
                    change,
                    Change::Left(_) | Change::Moved { .. } | Change::RoomDeleted(_)
                );
                let before = if membership_changed {
                    cues::membership(&self.world, self.id)
                } else {
                    None
                };
                let left = if let Change::Left(id) = &change {
                    Some(*id)
                } else {
                    None
                };
                let refresh = match &change {
                    Change::Avatar { .. }
                    | Change::Address { .. }
                    | Change::Joined(_)
                    | Change::Status { .. }
                    | Change::RoomReordered { .. } => false,
                    Change::Moved { id, .. } => *id == self.id,
                    Change::Left(id) => self.selected == Pick::Person(*id),
                    _ => true,
                };
                if let Err(e) = self.world.apply(change) {
                    self.disconnect(format!("成员或频道状态不同步，请重新连接：{e}"), w);
                    return;
                }
                if let Some(id) = left {
                    self.members.remove(&id);
                    self.speaking.remove(&id);
                    if let Some(link) = &self.link {
                        link.playback.lock().unwrap().forget(id);
                    }
                }
                if membership_changed
                    && let Some(cue) = cues::change_cue(
                        before,
                        cues::membership(&self.world, self.id),
                        self.prefs.deaf,
                    )
                {
                    self.play_cue(cue);
                }
                if refresh {
                    self.sync_world(before.map_or_else(|| self.room(), |(room, _)| room), w, cx);
                }
            }
        }
    }
    fn sync_world(&mut self, old: Id, w: &mut Window, cx: &mut Ctx) {
        let room = self.room();
        if self
            .prefs
            .sync_room_passwords(&self.world, room, &mut self.pending_join)
        {
            self.persist();
        }
        if let Some(Panel::Join(id)) = self.panel
            && (room == id || !self.world.room(id).is_some_and(|r| r.locked))
        {
            set(&self.server_password, String::new(), w, cx);
            self.close_panel(w);
        }
        if let Some(mark) = self
            .prefs
            .bookmarks
            .iter_mut()
            .find(|b| b.address == self.prefs.address)
            && !mark.custom_name
            && mark.name != self.world.name
        {
            mark.name.clone_from(&self.world.name);
            self.persist();
        }
        if room != old && room == 0 {
            self.selected = Pick::Server;
            self.switch(Target::Server, w, cx);
            self.speaking.clear();
        } else if room != old {
            self.selected = Pick::Room(room);
            self.switch(Target::Channel(room), w, cx);
            let name = self
                .world
                .room(room)
                .map_or(String::new(), |r| r.name.clone());
            self.line(self.tab, String::new(), format!("已加入「{name}」频道"));
            self.speaking.clear();
            let mut path = Some(room);
            while let Some(id) = path {
                self.collapsed.remove(&id);
                path = self.world.room(id).and_then(|r| r.parent);
            }
        }
        if match self.selected {
            Pick::Room(i) => self.world.room(i).is_none(),
            Pick::Person(i) => self.world.user(i).is_none(),
            _ => false,
        } {
            self.menu = None;
            self.selected = Pick::Server
        }
        for chat in &mut self.private {
            if let Some(u) = self.world.user(chat.peer) {
                chat.name.clone_from(&u.name)
            }
        }
        if let Some(me) = self.me()
            && me.name != self.prefs.nickname
        {
            self.prefs.nickname = me.name.clone();
            self.persist();
        }
    }
    fn poll(&mut self, w: &mut Window, cx: &mut Ctx) {
        if self.chat_log.take_error() {
            self.line(
                Target::Server,
                String::new(),
                "聊天日志写入失败，请检查目录权限和磁盘空间".into(),
            );
            cx.notify();
        }
        self.poll_avatars(w, cx);
        if self
            .save_pending
            .is_some_and(|at| at.elapsed() >= Duration::from_millis(400))
        {
            self.persist();
        }
        if self
            .copied_ip
            .is_some_and(|(_, at)| at.elapsed() >= Duration::from_millis(1500))
        {
            self.copied_ip = None;
            cx.notify();
        }
        for error in self.cues.errors.try_iter() {
            self.audio_error = error;
            cx.notify();
        }
        if std::mem::take(&mut self.auto_pending) {
            self.connect(cx);
            cx.notify();
        }
        if self.binding
            && let Some(key) = native::captured()
        {
            if key != 0 {
                self.prefs.sound.binding = key;
                self.sync_sound(false);
            }
            self.end_binding();
            cx.notify();
        }
        if let Some(test) = &self.test {
            for event in test.events.try_iter() {
                if let Update::Error(s) = event {
                    self.audio_error = s;
                }
            }
            cx.notify();
        }
        let Some(link) = &self.link else { return };
        let batch = link.events.try_iter().take(512).collect::<Vec<_>>();
        let mut changed = self.panel == Some(Panel::Settings(SettingsTab::Voice));
        for event in batch {
            match event {
                Update::Quality(report) => self.local_quality = report,
                Update::Control(msg) => {
                    self.handle(msg, w, cx);
                    if self.link.is_none() {
                        changed = true;
                        break;
                    }
                }
                Update::DeviceWarning(s) => self.line(Target::Server, String::new(), s),
                Update::Error(s) => {
                    if self.panel == Some(Panel::Settings(SettingsTab::Voice)) {
                        self.audio_error = s.clone();
                    }
                    self.line(Target::Server, String::new(), s)
                }
                Update::Joined { hash, id, state } => {
                    self.id = id;
                    self.sent_status = state.user(id).map(|me| (me.muted, me.deaf));
                    let password = std::mem::take(&mut self.pending_password);
                    self.remember_password(&password, &hash);
                    let key = std::mem::take(&mut self.pending_admin);
                    if !key.is_empty() {
                        match credentials::transform(
                            key.as_bytes(),
                            &self.prefs.address,
                            &hash,
                            true,
                        ) {
                            Ok(data) => {
                                self.prefs
                                    .admin_keys
                                    .insert(self.prefs.address.clone(), data);
                            }
                            Err(_) => self.message = "管理密钥未能保存".into(),
                        }
                    }
                    set(&self.admin, String::new(), w, cx);
                    set(&self.password, String::new(), w, cx);
                    self.advanced = false;
                    self.focus.focus(w);
                    self.prefs.pins.insert(self.prefs.address.clone(), hash);
                    self.persist();
                    self.handle(Event::Snapshot(state), w, cx);
                    let message = if self.is_admin() {
                        "已进入等候区（服务器管理员），加入频道后可通话。"
                    } else {
                        "已进入等候区，加入频道后可通话。"
                    };
                    self.line(Target::Server, String::new(), message.into());
                }
                Update::Closed(s) => {
                    if self.id == 0 && s.contains("管理密钥") {
                        self.advanced = true;
                        focus(&self.admin, w, cx);
                    }
                    if self.id == 0 && s.contains("服务器密码错误") {
                        set(&self.password, String::new(), w, cx);
                        focus(&self.password, w, cx);
                    }
                    if self.id == 0
                        && s.contains("服务器密码错误")
                        && self.prefs.auto_connect.as_ref() == Some(&self.prefs.address)
                    {
                        self.prefs.forget_automatic_password();
                        self.session_password = None;
                        self.persist();
                    }
                    if self.id != 0 {
                        set(&self.nick, self.prefs.nickname.clone(), w, cx);
                        set(&self.draft, String::new(), w, cx);
                    }
                    self.disconnect(s, w);
                    changed = true;
                    break;
                }
            }
            changed = true;
        }
        if let Some(link) = &self.link
            && self.id != 0
        {
            let room = self.room();
            let mut playback = link.playback.lock().unwrap();
            playback.sync_listening(&link.commands);
            let activity = playback.drain_activity().collect::<Vec<_>>();
            drop(playback);
            for (id, (source, at)) in activity {
                if room != 0
                    && source == room
                    && self.world.user(id).is_some_and(|u| u.room == room)
                {
                    self.speaking.insert(id, at);
                }
            }
            sync_status(&mut self.sent_status, &self.prefs, &link.commands);
            let target = match self.selected {
                Pick::Person(id) if id != self.id => Some(id),
                _ => None,
            };
            if self.watching != target && link.commands.try_send(Command::Watch(target)).is_ok() {
                self.watching = target;
            }
        }
        let n = self.speaking.len();
        self.speaking
            .retain(|_, t| t.elapsed() < Duration::from_millis(260));
        if self.id != 0 && !self.message.is_empty() {
            let text = std::mem::take(&mut self.message);
            self.line(Target::Server, String::new(), text);
            changed = true;
        }
        if changed || self.speaking.len() != n || !self.speaking.is_empty() {
            cx.notify()
        }
    }
}

fn startup_size(saved: Option<Size<Pixels>>, screen: Size<Pixels>) -> Size<Pixels> {
    saved
        .unwrap_or(DEFAULT_WINDOW_SIZE)
        .max(&MIN_WINDOW_SIZE)
        .min(&screen)
}

fn main() {
    sonora::licenses::print_if_requested();
    let Some(_instance) = native::single_instance() else {
        return;
    };
    std::panic::set_hook(Box::new(|info| {
        let _ = std::fs::write(beside("client-error.txt"), info.to_string());
    }));
    Application::new().with_assets(icons::Icons).run(|cx| {
        gpui_component::init(cx);
        let prefs = Preferences::read(&beside("client.json"));
        let saved = prefs.as_ref().ok().and_then(|prefs| prefs.window_size);
        let screen = cx
            .primary_display()
            .map_or(DEFAULT_WINDOW_SIZE, |d| d.bounds().size);
        let bounds = WindowBounds::centered(startup_size(saved, screen), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(bounds),
                window_min_size: Some(MIN_WINDOW_SIZE),
                titlebar: Some(TitlebarOptions {
                    title: Some("Sonora".into()),
                    appears_transparent: true,
                    ..Default::default()
                }),
                ..Default::default()
            },
            move |w, cx| {
                let client = cx.new(|cx| Client::new(prefs, w, cx));
                let client_ref = client.downgrade();
                w.on_window_should_close(cx, move |w, cx| {
                    client_ref
                        .update(cx, |this, cx| {
                            if this.save_pending.is_some() {
                                this.persist();
                            }
                            if this.prefs.close_to_tray && !native::exiting() {
                                this.close_panel(w);
                                if !this.native_ready || !native::hide(w) {
                                    this.message =
                                        "无法创建托盘图标，请取消关闭到托盘后退出".into();
                                }
                                cx.notify();
                                false
                            } else {
                                this.link.take();
                                true
                            }
                        })
                        .unwrap_or(true)
                });
                cx.new(|cx| Root::new(client, w, cx))
            },
        )
        .expect("无法创建窗口");
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit()
            }
        })
        .detach();
        cx.activate(true);
    });
}
#[cfg(test)]
mod tests {
    fn member(id: sonora::Id, name: &str, identity: &str) -> super::User {
        super::User {
            id,
            name: name.into(),
            identity: identity.into(),
            avatar: None,
            room: 9,
            ip: None,
            muted: false,
            deaf: false,
            admin: false,
        }
    }

    #[test]
    fn private_tab_survives_renamed_reconnect_but_not_name_reuse() {
        use super::{PrivateChat, State};
        let mut world = State::default();
        let original = member(7, "Bob", "one");
        let mut tabs = vec![PrivateChat::new(&original)];
        PrivateChat::rejoin(&mut tabs, &member(8, "Bob", "two"), &world);
        assert_eq!(tabs[0].peer, 7);
        world.users.push(original);
        PrivateChat::rejoin(&mut tabs, &member(9, "Other", "one"), &world);
        assert_eq!(tabs[0].peer, 7);
        world.users.clear();
        PrivateChat::rejoin(&mut tabs, &member(10, "Bobby", "one"), &world);
        assert_eq!(
            (tabs[0].key, tabs[0].peer, tabs[0].name.as_str()),
            (7, 10, "Bobby")
        );
    }

    #[test]
    fn saved_volume_and_block_follow_identity_only_on_the_same_server() {
        let mut p = Preferences::default();
        p.pins.insert(p.address.clone(), "cert-one".into());
        let key = p.volume_key(&member(7, "Bob", "one")).unwrap();
        let mut v = super::MemberVolume::default();
        v.set(237);
        v.toggle_block();
        p.member_volumes.insert(key, v);
        let mut p: Preferences = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
        let returning = member(11, "Bobby", "one");
        let mut v = p.member_volumes[&p.volume_key(&returning).unwrap()];
        assert_eq!(v.percent(), 0);
        v.toggle_block();
        assert_eq!(v.percent(), 237);
        assert!(
            !p.member_volumes
                .contains_key(&p.volume_key(&member(7, "Bob", "two")).unwrap())
        );
        p.pins.insert(p.address.clone(), "cert-two".into());
        assert!(
            !p.member_volumes
                .contains_key(&p.volume_key(&returning).unwrap())
        );
    }

    #[test]
    fn chat_log_preserves_original_recipient_and_plain_text_layout() {
        use super::{State, Target, chat_log_line};
        let mut state = State::default();
        state.rooms.push(sonora::Room {
            id: 9,
            name: "小队".into(),
            parent: None,
            topic: String::new(),
            limit: 0,
            bitrate: 64,
            locked: false,
        });
        state.users.push(member(7, "Bob", "local"));
        let line = |to| chat_log_line(&state, 3, "Alice", to, "你好");
        assert_eq!(
            line(Target::Server),
            "消息 #3 \"Alice\" 目标=全服 正文=\"你好\""
        );
        assert_eq!(
            line(Target::Channel(9)),
            "消息 #3 \"Alice\" 目标=频道 #9 \"小队\" 正文=\"你好\""
        );
        assert_eq!(
            line(Target::Private(7)),
            "消息 #3 \"Alice\" 目标=私聊 #7 \"Bob\" 正文=\"你好\""
        );
    }

    #[test]
    fn chat_echo_confirms_one_matching_message_and_disconnect_keeps_the_rest() {
        use super::{Outbox, Target};
        let mut out = Outbox::default();
        out.pending.push_back((Target::Server, "hello".into()));
        out.pending.push_back((Target::Private(2), "hello".into()));
        out.pending.push_back((Target::Private(2), "hello".into()));
        out.confirm(Target::Channel(2), "hello");
        assert_eq!(out.pending.len(), 3);
        out.confirm(Target::Server, "hello");
        out.confirm(Target::Private(2), "hello");
        assert_eq!(out.pending.front().unwrap().0, Target::Private(2));
        out.disconnected();
        assert!(out.pending.is_empty());
        assert_eq!(out.unconfirmed, ["hello"]);
    }
    use super::{Bookmark, Command, PendingJoin, Preferences, net, startup_size, sync_status};
    use gpui::{px, size};

    #[test]
    fn window_size_defaults_and_survives_restart() {
        let screen = size(px(1920.), px(1080.));
        let mut prefs = Preferences::default();
        assert_eq!(
            startup_size(prefs.window_size, screen),
            size(px(400.), px(600.))
        );
        let resized = size(px(975.5), px(678.));
        prefs.window_size = Some(resized);
        let data = serde_json::to_vec(&prefs).unwrap();
        let restored: Preferences = serde_json::from_slice(&data).unwrap();
        assert_eq!(startup_size(restored.window_size, screen), resized);
    }

    #[test]
    fn window_size_respects_layout_and_screen_limits() {
        let screen = size(px(1280.), px(720.));
        assert_eq!(
            startup_size(Some(size(px(1800.), px(20.))), screen),
            size(px(1280.), px(600.))
        );
        assert_eq!(
            startup_size(Some(size(px(0.), px(1080.))), screen),
            size(px(400.), px(720.))
        );
    }

    #[test]
    fn channel_password_scope_and_persistence() {
        let mut prefs = Preferences::default();
        let host = prefs.address.clone();
        let secret = " 测试-频道-123 ";
        assert!(!prefs.remember_room_password(2, secret));
        prefs.pins.insert(host.clone(), "cert-a".into());
        assert!(prefs.remember_room_password(2, secret));
        let json = serde_json::to_string(&prefs).unwrap();
        assert!(!json.contains(secret));
        let mut prefs: Preferences = serde_json::from_str(&json).unwrap();
        assert_eq!(prefs.room_password(2).as_deref(), Some(secret));
        let blob = prefs.room_passwords[&host][&2].clone();
        assert!(prefs.room_secret(3, &blob, false).is_none());
        prefs.pins.insert(host, "cert-b".into());
        assert!(prefs.room_password(2).is_none());
        prefs.address = "other:2303".into();
        prefs.pins.insert(prefs.address.clone(), "cert-a".into());
        assert!(prefs.room_secret(2, &blob, false).is_none());
        assert!(prefs.room_password(2).is_none());
    }
    #[test]
    fn channel_password_requires_success_and_expires_when_unlocked_or_deleted() {
        let mut prefs = Preferences::default();
        prefs.pins.insert(prefs.address.clone(), "cert".into());
        let mut state = sonora::State::default();
        state.rooms.push(sonora::Room {
            id: 7,
            parent: None,
            name: "频道".into(),
            topic: String::new(),
            limit: 0,
            bitrate: 64,
            locked: true,
        });
        let mut pending = Some(PendingJoin {
            room: 7,
            entered: Some("secret".into()),
        });
        assert!(!prefs.sync_room_passwords(&state, 0, &mut pending));
        assert!(pending.is_some());
        assert!(prefs.room_passwords.is_empty());
        assert!(prefs.sync_room_passwords(&state, 7, &mut pending));
        assert!(pending.is_none());
        assert_eq!(prefs.room_password(7).as_deref(), Some("secret"));
        assert!(!prefs.sync_room_passwords(&state, 0, &mut pending));
        state.rooms[0].locked = false;
        assert!(prefs.sync_room_passwords(&state, 0, &mut pending));
        assert!(prefs.room_passwords.is_empty());
        assert!(prefs.remember_room_password(7, "changed"));
        state.rooms.clear();
        assert!(prefs.sync_room_passwords(&state, 0, &mut pending));
        assert!(prefs.room_passwords.is_empty());
    }
    #[test]
    fn delete_bookmark_removes_its_password_and_auto_connect_only() {
        let mut prefs = Preferences::default();
        let host = "chat.example:2303";
        prefs
            .save_bookmark(None, "A".into(), host, Some("pw"), true, None)
            .unwrap();
        prefs
            .save_bookmark(None, "B".into(), "other.example", None, false, None)
            .unwrap();
        prefs.pins.insert(host.into(), "pinned".into());
        let mut session = Some((host.to_owned(), vec![1, 2, 3]));
        prefs.delete_bookmark(1, &mut session);
        assert!(session.is_some());
        assert_eq!(prefs.automatic().as_deref(), Some(host));
        assert!(prefs.password_blob(host).is_some());
        prefs.delete_bookmark(0, &mut session);
        assert!(session.is_none());
        assert!(prefs.bookmarks.is_empty());
        assert!(prefs.auto_connect.is_none());
        assert!(prefs.password_blob(host).is_none());
        assert_eq!(prefs.pins[host], "pinned");
        prefs
            .save_bookmark(None, "A".into(), host, None, true, session.as_ref())
            .unwrap();
        assert!(prefs.password_blob(host).is_none());
    }
    #[test]
    fn login_reconciles_only_latest_sound_state_and_retries_full_queue() {
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let mut sent = None;
        let mut prefs = Preferences {
            muted: true,
            ..Default::default()
        };
        sync_status(&mut sent, &prefs, &tx);
        assert!(rx.try_recv().is_err());
        sent = Some((false, false));
        tx.try_send(Command::Watch(None)).unwrap();
        sync_status(&mut sent, &prefs, &tx);
        assert_eq!(sent, Some((false, false)));
        prefs.muted = false;
        prefs.deaf = true;
        rx.try_recv().unwrap();
        sync_status(&mut sent, &prefs, &tx);
        assert!(matches!(
            rx.try_recv(),
            Ok(Command::Status {
                muted: false,
                deaf: true
            })
        ));
        sync_status(&mut sent, &prefs, &tx);
        assert!(rx.try_recv().is_err());
    }
    #[test]
    fn login_reconciles_muting_and_unmuting_in_both_directions() {
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        for original in [(true, true), (true, false), (false, true), (false, false)] {
            for final_state in [(true, true), (true, false), (false, true), (false, false)] {
                let mut sent = None;
                let mut prefs = Preferences::default();
                for pair in [original, (!original.0, !original.1), final_state] {
                    (prefs.muted, prefs.deaf) = pair;
                    sync_status(&mut sent, &prefs, &tx);
                    assert!(rx.try_recv().is_err());
                }
                sent = Some(original);
                sync_status(&mut sent, &prefs, &tx);
                if original != final_state {
                    assert!(
                        matches!(rx.try_recv(), Ok(Command::Status { muted, deaf }) if (muted, deaf) == final_state)
                    );
                }
                assert!(rx.try_recv().is_err());
            }
        }
    }
    #[test]
    fn bookmark_password_roundtrip() {
        let mut prefs = Preferences::default();
        let addr = "chat.example:2303";
        let secret = " 123-测试-321 ";
        prefs
            .save_bookmark(
                None,
                "小队".into(),
                "CHAT.example",
                Some(secret),
                false,
                None,
            )
            .unwrap();
        let json = serde_json::to_string(&prefs).unwrap();
        assert!(!json.contains(secret));
        let mut prefs: Preferences = serde_json::from_str(&json).unwrap();
        assert_eq!(prefs.saved_password(addr).unwrap(), secret);
        assert_eq!(prefs.saved_password("other:2303").unwrap(), "");
        prefs.record_login(addr, "pinned", secret).unwrap();
        prefs.pins.insert(addr.into(), "pinned".into());
        assert_eq!(prefs.saved_password(addr).unwrap(), secret);
        prefs.pins.insert(addr.into(), "different".into());
        assert!(prefs.saved_password(addr).is_err());
        prefs.pins.insert(addr.into(), "pinned".into());
        prefs
            .save_bookmark(Some(0), "改名".into(), addr, None, true, None)
            .unwrap();
        assert_eq!(
            prefs.saved_password(&prefs.automatic().unwrap()).unwrap(),
            secret
        );
        prefs
            .save_bookmark(Some(0), "改名".into(), addr, Some("new-pass"), false, None)
            .unwrap();
        assert_eq!(prefs.saved_password(addr).unwrap(), "new-pass");
        assert!(
            prefs
                .save_bookmark(
                    Some(0),
                    "改名".into(),
                    addr,
                    Some(&"x".repeat(257)),
                    false,
                    None
                )
                .is_err()
        );
        assert_eq!(prefs.saved_password(addr).unwrap(), "new-pass");
        prefs
            .save_bookmark(Some(0), "改名".into(), addr, Some(""), false, None)
            .unwrap();
        assert!(prefs.password_blob(addr).is_none());
        prefs
            .save_bookmark(Some(0), "改名".into(), addr, Some("example"), true, None)
            .unwrap();
        prefs
            .save_bookmark(Some(0), "改名".into(), "other", None, true, None)
            .unwrap();
        assert_eq!(prefs.saved_password("other:2303").unwrap(), "");
        assert_eq!(prefs.saved_password(addr).unwrap(), "");
    }
    #[test]
    fn bookmark_editor_validates_and_preserves_credentials() {
        let mut prefs = Preferences::default();
        let existing = Bookmark {
            avatar: None,
            name: "测试服".into(),
            address: "example.com:2303".into(),
            custom_name: false,
            password: None,
        };
        assert!(!existing.custom_name);
        prefs.bookmarks.push(existing);
        let cached = ("example.com:2303".to_owned(), vec![9, 8, 7]);
        prefs.select_auto(Some(cached.0.clone()), Some(&cached));
        for bad in [
            "",
            "a b",
            "https://example.net",
            "host:0",
            "host:65536",
            "EXAMPLE.COM",
        ] {
            assert!(
                prefs
                    .save_bookmark(None, "另一台".into(), bad, None, false, None)
                    .is_err()
            );
        }
        assert!(
            prefs
                .save_bookmark(None, "".into(), "host", None, false, None)
                .is_err()
        );
        prefs
            .save_bookmark(
                Some(0),
                "我的服务器".into(),
                "EXAMPLE.COM",
                None,
                true,
                None,
            )
            .unwrap();
        assert_eq!(prefs.password_blob(&cached.0), Some(cached.1.as_slice()));
        let mut prefs: Preferences =
            serde_json::from_slice(&serde_json::to_vec(&prefs).unwrap()).unwrap();
        assert!(prefs.bookmarks[0].custom_name);
        assert_eq!(prefs.bookmarks[0].name, "我的服务器");
        prefs
            .save_bookmark(None, "本机".into(), "::1", None, false, None)
            .unwrap();
        assert_eq!(prefs.bookmarks[1].address, "[::1]:2303");
        assert!(
            prefs
                .save_bookmark(Some(0), "冲突".into(), "[::1]:2303", None, true, None)
                .is_err()
        );
        assert_eq!(prefs.automatic().as_ref(), Some(&cached.0));
        prefs
            .save_bookmark(
                Some(0),
                "迁移".into(),
                "new.example:4455",
                None,
                true,
                Some(&cached),
            )
            .unwrap();
        assert_eq!(prefs.automatic().as_deref(), Some("new.example:4455"));
        assert!(prefs.password_blob("new.example:4455").is_none());
        prefs
            .save_bookmark(
                Some(0),
                "迁移".into(),
                "new.example:4455",
                None,
                false,
                None,
            )
            .unwrap();
        assert_eq!(prefs.automatic(), None);
    }
    #[test]
    fn automatic_bookmark_and_identity() {
        let mut p = Preferences::default();
        assert!(p.close_to_tray);
        assert_eq!(p.address, "127.0.0.1:2303");
        assert_eq!(net::address("Example.com"), "example.com:2303");
        assert_eq!(p.identity.len(), 32);
        assert_ne!(p.identity, Preferences::default().identity);
        let addr = p.address.clone();
        let encrypted = (addr.clone(), vec![1, 2, 3]);
        assert!(p.automatic().is_none());
        p.bookmarks.push(Bookmark {
            avatar: None,
            password: None,
            custom_name: false,
            address: addr.clone(),
            name: "测试".into(),
        });
        p.select_auto(Some(addr.clone()), Some(&encrypted));
        let mut restored: Preferences =
            serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
        assert_eq!(p.identity, restored.identity);
        assert_eq!(restored.automatic(), Some(addr.clone()));
        assert_eq!(restored.password_blob(&addr), Some(encrypted.1.as_slice()));
        restored.select_auto(None, None);
        assert!(restored.password_blob(&addr).is_none());
        assert!(restored.automatic().is_none());
    }
    #[test]
    fn required_preferences_must_be_explicit() {
        for key in ["auto_connect", "language"] {
            let mut data = serde_json::to_value(Preferences::default()).unwrap();
            data.as_object_mut().unwrap().remove(key);
            assert!(serde_json::from_value::<Preferences>(data).is_err());
        }
    }
    #[test]
    fn rejects_obsolete_preference_fields() {
        let mut data = serde_json::to_value(Preferences::default()).unwrap();
        data["auto_password"] = serde_json::Value::Null;
        assert!(serde_json::from_value::<Preferences>(data).is_err());
        let mut data = serde_json::to_value(Preferences::default()).unwrap();
        data["sound"]["key"] = serde_json::json!(0);
        assert!(serde_json::from_value::<Preferences>(data).is_err());
    }
    #[test]
    fn strict_preferences() -> anyhow::Result<()> {
        let file = sonora::beside(&format!("prefs-{}.json", rand::random::<u64>()));
        let prefs = Preferences::read(&file)?;
        sonora::save(&file, &prefs)?;
        assert_eq!(Preferences::read(&file)?.identity, prefs.identity);
        let mut input = serde_json::to_value(&prefs)?;
        input["extra"] = serde_json::json!(true);
        sonora::save(&file, &input)?;
        assert!(Preferences::read(&file).is_err());
        assert_eq!(sonora::load::<serde_json::Value>(&file)?, input);
        let mut input = serde_json::to_value(&prefs)?;
        input.as_object_mut().unwrap().remove("identity");
        sonora::save(&file, &input)?;
        assert!(Preferences::read(&file).is_err());
        assert_eq!(sonora::load::<serde_json::Value>(&file)?, input);
        std::fs::remove_file(file)?;
        Ok(())
    }
}
