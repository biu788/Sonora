#![windows_subsystem = "windows"]
#[path = "server/avatars.rs"]
mod avatars;
#[path = "server/limits.rs"]
mod limits;
#[path = "server/tray.rs"]
mod tray;
use anyhow::{Context, Result, ensure};
use limits::{Admission, AudioAction, AudioLimit, ControlLimit, Passwords, Scope, Slots, Verdict};
use quinn::{Connection, Endpoint};
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use serde::{Deserialize, Serialize};
use sonora::daily_log::{LogWriter, write_log};
use sonora::*;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    net::IpAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{sync::mpsc, time::timeout};

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
struct Config {
    bind: String,
    description: String,
    name: String,
    password: String,
    admin_key: String,
    max_clients: u16,
    room_passwords: BTreeMap<Id, String>,
    rooms: Vec<Room>,
    next_room_id: Id,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            description: String::new(),
            bind: format!("0.0.0.0:{PORT}"),
            name: "Sonora 语音服务器".into(),
            password: String::new(),
            admin_key: format!("{:032x}", rand::random::<u128>()),
            max_clients: 128,
            room_passwords: BTreeMap::new(),
            rooms: vec![],
            next_room_id: 1,
        }
    }
}
impl Config {
    fn allocate_room(&mut self) -> Result<Id> {
        let id = self.next_room_id;
        self.next_room_id = id.checked_add(1).context("频道编号已用尽")?;
        Ok(id)
    }

    fn read(file: &std::path::Path) -> Result<Self> {
        if !file.try_exists()? {
            let cfg = Self::default();
            save(file, &cfg)?;
            return Ok(cfg);
        }
        let mut cfg: Self = load(file)?;
        cfg.validate()?;
        for r in &mut cfg.rooms {
            r.locked = cfg.room_passwords.contains_key(&r.id);
        }
        Ok(cfg)
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            valid_label(&self.name, 64) && (1..=256).contains(&self.max_clients),
            "服务器名称或人数上限不合法 (1–256)"
        );
        ensure!(
            self.description.len() <= 512 && !self.description.chars().any(char::is_control),
            "服务器说明应为单行，最多 512 字节"
        );
        ensure!(self.rooms.len() <= 128, "频道数量不能超过 128");
        let mut parents = HashMap::with_capacity(self.rooms.len());
        let mut names = HashSet::with_capacity(self.rooms.len());
        for room in &self.rooms {
            ensure!(
                BITRATES.contains(&room.bitrate),
                "频道 #{} 码率无效，仅支持 {:?} kbps",
                room.id,
                BITRATES
            );
            ensure!(
                room.id > 0 && valid_label(&room.name, 40) && room.topic.len() <= 512,
                "频道配置错误"
            );
            ensure!(
                parents.insert(room.id, room.parent).is_none(),
                "频道 ID 重复"
            );
            ensure!(
                names.insert((room.parent, room.name.as_str())),
                "同层频道重名"
            );
        }
        ensure!(
            self.next_room_id > 0 && parents.keys().all(|&id| id < self.next_room_id),
            "next_room_id 必须大于所有现有频道编号"
        );
        ensure!(
            self.room_passwords
                .iter()
                .all(|(id, pw)| !pw.is_empty() && parents.contains_key(id)),
            "频道密码表中存在空密码或无效频道"
        );
        // Parents may follow their children in the saved order.
        for room in &self.rooms {
            let mut parent = room.parent;
            for _ in 0..3 {
                let Some(id) = parent else { break };
                parent = *parents.get(&id).context("上级频道不存在")?;
            }
            ensure!(parent.is_none(), "频道最多四层，不能循环嵌套");
        }
        Ok(())
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Identity {
    cert: Vec<u8>,
    key: Vec<u8>,
}
fn tls(id: Identity) -> Result<quinn::ServerConfig> {
    let mut config = quinn::ServerConfig::with_single_cert(
        vec![CertificateDer::from(id.cert)],
        PrivatePkcs8KeyDer::from(id.key).into(),
    )?;
    let mut settings = transport();
    settings
        .stream_receive_window(65536u32.into())
        .receive_window(131072u32.into())
        .datagram_receive_buffer_size(Some(128 * 1024))
        .send_window(1024 * 1024);
    config
        .max_incoming(256)
        .incoming_buffer_size(16 * 1024)
        .incoming_buffer_size_total(2 * 1024 * 1024)
        .transport_config(Arc::new(settings));
    Ok(config)
}
fn generate() -> Result<Identity> {
    let pair = rcgen::generate_simple_self_signed(vec!["sonora.local".into()])?;
    Ok(Identity {
        cert: pair.cert.der().to_vec(),
        key: pair.key_pair.serialize_der(),
    })
}
fn main() {
    licenses::print_if_requested();
    if let Err(e) = run() {
        let msg = format!("服务器启动或运行失败：{e:#}");
        let _ = log_at(&beside("logs"), &msg);
        tray::error(tray::text(&msg, &format!("Server error: {e:#}")));
    }
}
fn log_at(dir: &std::path::Path, msg: &str) -> std::io::Result<()> {
    write_log(dir, chrono::Local::now().fixed_offset(), msg)
}

// Stop accepting entries under the lock, then drain the queue outside it.
fn finish_logs(hub: &Shared) {
    let mut h = hub.lock().unwrap();
    let logs = h.logs.take();
    let lost = h.dropped_logs.get();
    drop(h);
    if let Some(logs) = logs
        && lost > 0
    {
        logs.write_final(format!("日志队列已满，遗漏 {lost} 条记录"));
    }
}
#[tokio::main]
async fn run() -> Result<()> {
    let file = beside("server.json");
    let cfg = Config::read(&file)?;
    let key = beside("identity.json");
    let id = if key.try_exists()? {
        load(&key)?
    } else {
        let id = generate()?;
        save(&key, &id)?;
        id
    };
    let hash = fingerprint(&id.cert);
    let endpoint = Endpoint::server(tls(id)?, cfg.bind.parse()?)?;
    log_at(
        &file.with_file_name("logs"),
        &format!("服务器启动 {} UDP {}", cfg.name, endpoint.local_addr()?),
    )
    .context("无法写入 logs 日志目录")?;
    let shared = Arc::new(Mutex::new(Hub::new(cfg, file)?));
    let accept = tokio::spawn(serve(endpoint.clone(), shared.clone()));
    let stats_hub = shared.clone();
    let stats = tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            stats_hub.lock().unwrap().network();
        }
    });
    let result = tray::run(endpoint.local_addr()?, hash);
    stats.abort();
    accept.abort();
    endpoint.close(0u8.into(), b"server shutdown");
    let _ = timeout(Duration::from_millis(400), endpoint.wait_idle()).await;
    shared.lock().unwrap().log("服务器停止");
    finish_logs(&shared);
    result
}

type Shared = Arc<Mutex<Hub>>;
async fn serve(listener: Endpoint, hub: Shared) {
    let edits = EditGate::default();
    let mut gate = Admission::new(Instant::now());
    while let Some(incoming) = listener.accept().await {
        let now = Instant::now();
        if !incoming.remote_address_validated() {
            if gate.retries.take(now) {
                let _ = incoming.retry();
            } else {
                incoming.ignore();
            }
            continue;
        }
        let ip = incoming.remote_address().ip().to_canonical();
        let Some(slots) = gate.admit(ip, now) else {
            incoming.refuse();
            continue;
        };
        let hub = hub.clone();
        let edits = edits.clone();
        tokio::spawn(async move {
            if let Ok(Ok(conn)) = timeout(Duration::from_secs(8), incoming).await {
                let _ = session(conn, hub, edits, slots).await;
            }
        });
    }
}
// Encode shared events once on the connection task, outside the hub lock.
struct Outbound {
    event: Event,
    encoded: std::sync::OnceLock<serde_json::Result<Vec<u8>>>,
}
impl Outbound {
    fn new(event: Event) -> Arc<Self> {
        Arc::new(Self {
            event,
            encoded: Default::default(),
        })
    }
    fn bytes(&self) -> Option<&[u8]> {
        self.encoded
            .get_or_init(|| serde_json::to_vec(&self.event))
            .as_deref()
            .ok()
    }
}

struct Peer {
    user: User,
    quality: Quality,
    watch: Option<Id>,
    source: IpAddr,
    listening: bool,
    blocked: HashSet<Id>,
    connected: Instant,
    conn: Connection,
    tx: mpsc::Sender<Arc<Outbound>>,
}
impl Peer {
    fn visible_user(&self, admin: bool) -> User {
        User {
            ip: admin.then(|| self.conn.remote_address().ip().to_canonical()),
            ..self.user.clone()
        }
    }
    fn network(&self) -> Network {
        Network {
            id: self.user.id,
            quality: self.quality,
            seconds: self.connected.elapsed().as_secs(),
        }
    }
    fn push(&self, msg: Event) {
        self.enqueue(Outbound::new(msg));
    }
    fn enqueue(&self, msg: Arc<Outbound>) {
        if self.tx.try_send(msg).is_err() {
            self.conn.close(1u8.into(), b"control queue full");
        }
    }
}
struct Hub {
    avatars: avatars::Store,
    started: Instant,
    passwords: Passwords,
    cfg: Config,
    file: PathBuf,
    logs: Option<LogWriter>,
    dropped_logs: std::cell::Cell<u64>,
    peers: BTreeMap<Id, Peer>,
    next: Id,
}
impl Hub {
    fn new(cfg: Config, file: PathBuf) -> Result<Self> {
        Ok(Self {
            avatars: avatars::Store::open(file.with_file_name("avatars"))?,
            started: Instant::now(),
            passwords: Passwords::default(),
            cfg,
            logs: Some(LogWriter::start(file.with_file_name("logs"))),
            dropped_logs: std::cell::Cell::new(0),
            file,
            peers: BTreeMap::new(),
            next: 1,
        })
    }
    fn log(&self, msg: impl Into<String>) {
        let Some(logs) = &self.logs else { return };
        let now = chrono::Local::now().fixed_offset();
        let lost = self.dropped_logs.get();
        if lost > 0 && logs.try_write(now, format!("日志队列已满，遗漏 {lost} 条记录"))
        {
            self.dropped_logs.set(0);
        }
        if !logs.try_write(now, msg.into()) {
            self.dropped_logs
                .set(self.dropped_logs.get().saturating_add(1));
        }
    }
    fn broadcast(&self, msg: Event) {
        let msg = Outbound::new(msg);
        for p in self.peers.values() {
            p.enqueue(msg.clone())
        }
    }
    fn network(&mut self) {
        // QUIC can migrate to a different network without another login.
        let mut changes = Vec::new();
        for (&id, peer) in &mut self.peers {
            let ip = peer.conn.remote_address().ip().to_canonical();
            if peer.source != ip {
                peer.source = ip;
                changes.push(Outbound::new(Event::Delta(Change::Address { id, ip })));
            }
        }
        for peer in self.peers.values() {
            if peer.user.admin {
                for change in &changes {
                    peer.enqueue(change.clone());
                }
            }
            self.send_network(peer);
        }
    }
    fn send_network(&self, peer: &Peer) {
        peer.push(Event::Connections {
            seconds: peer.connected.elapsed().as_secs(),
            watched: peer
                .watch
                .and_then(|id| self.peers.get(&id))
                .map(Peer::network),
        });
    }
    fn announce_join(&self, id: Id) {
        let new = &self.peers[&id];
        new.push(Event::Snapshot(State {
            avatar: self.avatars.hash("server"),
            description: self.cfg.description.clone(),
            uptime_secs: self.started.elapsed().as_secs(),
            name: self.cfg.name.clone(),
            capacity: self.cfg.max_clients,
            password_required: !self.cfg.password.is_empty(),
            rooms: self.cfg.rooms.clone(),
            users: self
                .peers
                .values()
                .map(|p| p.visible_user(new.user.admin))
                .collect(),
        }));
        self.send_network(new);

        // Only the new member receives a snapshot. Keep the two visibility
        // classes separate when sharing the encoded join event.
        let mut guest = None;
        let mut admin = None;
        for peer in self.peers.values().filter(|p| p.user.id != id) {
            let slot = if peer.user.admin {
                &mut admin
            } else {
                &mut guest
            };
            let msg = slot.get_or_insert_with(|| {
                Outbound::new(Event::Delta(Change::Joined(
                    new.visible_user(peer.user.admin),
                )))
            });
            peer.enqueue(msg.clone());
        }
        self.broadcast(Event::Notice(format!("{} 已连接", new.user.name)));
    }
    fn notice(&self, s: String) {
        self.log(&s);
        self.broadcast(Event::Notice(s))
    }
    fn check_name(&self, nick: &str, except: Id) -> Result<()> {
        ensure!(valid_label(nick, 24), "昵称应为 1–24 个字符");
        let normalized = nick.to_lowercase();
        ensure!(
            !self
                .peers
                .values()
                .any(|p| p.user.id != except && p.user.name.to_lowercase() == normalized),
            "昵称已被使用"
        );
        Ok(())
    }
    fn verify(&mut self, ip: IpAddr, scope: Scope, supplied: &str) -> Result<()> {
        let (expected, label) = match scope {
            Scope::Server => (&self.cfg.password, "服务器密码"),
            Scope::Admin => (&self.cfg.admin_key, "管理密钥"),
            Scope::Channel(id) => {
                let Some(password) = self.cfg.room_passwords.get(&id) else {
                    return Ok(());
                };
                (password, "频道密码")
            }
        };
        if expected.is_empty() {
            ensure!(supplied.is_empty(), "{label}错误");
            return Ok(());
        }
        match self
            .passwords
            .check(ip, scope, expected, supplied, Instant::now())
        {
            Verdict::Allowed => Ok(()),
            Verdict::Wrong(left) => anyhow::bail!("{label}错误，还可尝试 {left} 次"),
            Verdict::Locked {
                seconds,
                just_locked,
            } => {
                if just_locked {
                    let target = match scope {
                        Scope::Channel(id) => format!("频道 #{id}"),
                        _ => label.to_owned(),
                    };
                    self.log(format!("临时封禁 IP={ip} 范围={target} 时长={seconds}秒"));
                    anyhow::bail!("{label}错误次数过多，请在 {seconds} 秒后重试");
                }
                anyhow::bail!("{label}验证已临时限制，请在 {seconds} 秒后重试")
            }
            Verdict::Busy => anyhow::bail!("验证请求过多，请稍后再试"),
        }
    }
    fn login(
        &mut self,
        msg: Command,
        conn: Connection,
        tx: mpsc::Sender<Arc<Outbound>>,
        ip: IpAddr,
    ) -> Result<Id> {
        let Command::Login {
            version,
            nick,
            identity,
            password,
            admin,
            muted,
            deaf,
        } = msg
        else {
            anyhow::bail!("需要登录")
        };
        ensure!(
            version == PROTOCOL,
            "协议版本不匹配，请将客户端和服务器都升级到 Sonora v{PROTOCOL}"
        );
        self.verify(ip, Scope::Server, &password)?;
        if !admin.is_empty() {
            self.verify(ip, Scope::Admin, &admin)?;
        }
        ensure!(
            self.peers.len() < self.cfg.max_clients as usize,
            "服务器已满"
        );
        self.check_name(&nick, 0)?;
        ensure!(
            identity.len() == 32 && identity.bytes().all(|b| b.is_ascii_hexdigit()),
            "身份 ID 无效"
        );
        let id = self.next;
        self.next = self.next.checked_add(1).context("ID 已用尽")?;
        let user = User {
            avatar: self.avatars.hash(&identity),
            id,
            name: nick,
            room: WAITING,
            identity,
            ip: None,
            muted,
            deaf,
            admin: !admin.is_empty(),
        };
        self.log(format!(
            "登录 #{id} 用户={:?} IP={ip} 管理员={}",
            user.name, user.admin
        ));
        let peer = Peer {
            user,
            quality: Quality::default(),
            watch: None,
            source: ip,
            listening: false,
            blocked: HashSet::new(),
            conn,
            tx,
            connected: Instant::now(),
        };
        peer.push(Event::Welcome(id));
        self.peers.insert(id, peer);
        self.announce_join(id);
        Ok(id)
    }
    fn leave(&mut self, id: Id) {
        if let Some(peer) = self.peers.remove(&id) {
            for other in self.peers.values_mut() {
                other.blocked.remove(&id);
                if other.watch == Some(id) {
                    other.watch = None;
                }
            }
            self.broadcast(Event::Delta(Change::Left(id)));
            self.notice(format!("{} 已断开", peer.user.name));
        }
    }
    fn command(&mut self, id: Id, msg: Command) -> Result<()> {
        let me = &self.peers.get(&id).context("未连接")?.user;
        match msg {
            Command::ReportQuality(report) => {
                ensure!(
                    report.loss_tenths.is_none_or(|loss| loss <= 1000),
                    "无效的丢包率"
                );
                self.peers.get_mut(&id).unwrap().quality = report;
            }
            Command::Listen { enabled, blocked } => {
                ensure!(blocked.len() <= 256, "屏蔽列表过长");
                let blocked = blocked
                    .into_iter()
                    .filter(|i| self.peers.contains_key(i))
                    .collect();
                let peer = self.peers.get_mut(&id).unwrap();
                peer.listening = enabled;
                peer.blocked = blocked;
            }
            Command::Watch(target) => {
                let watch = target.filter(|other| *other != id && self.peers.contains_key(other));
                let peer = self.peers.get_mut(&id).unwrap();
                if peer.watch != watch {
                    peer.watch = watch;
                    self.send_network(&self.peers[&id]);
                }
            }
            Command::Chat(to, text) => {
                ensure!(valid_chat(&text), "消息须为单行，最多 1000 字");
                let chat = Event::Chat {
                    from: id,
                    name: me.name.clone(),
                    to,
                    text,
                };
                match to {
                    Target::Server => self.broadcast(chat),
                    Target::Channel(room) => {
                        ensure!(room != WAITING && me.room == room, "请先加入频道");
                        let message = Outbound::new(chat);
                        for p in self.peers.values().filter(|p| p.user.room == room) {
                            p.enqueue(message.clone());
                        }
                    }
                    Target::Private(other) => {
                        let recipient = self.peers.get(&other).context("对方已离线")?;
                        let message = Outbound::new(chat);
                        recipient.enqueue(message.clone());
                        if other != id {
                            self.peers[&id].enqueue(message);
                        }
                    }
                }
            }
            Command::Join(room, password) => {
                if me.room == room {
                    return Ok(());
                }
                if !me.admin {
                    let ip = self.peers[&id].conn.remote_address().ip().to_canonical();
                    self.verify(ip, Scope::Channel(room), &password)?;
                }
                self.move_user(id, room)?;
            }
            Command::Status { muted, deaf } => {
                if (me.muted, me.deaf) == (muted, deaf) {
                    return Ok(());
                }
                let u = &mut self.peers.get_mut(&id).unwrap().user;
                (u.muted, u.deaf) = (muted, deaf);
                self.broadcast(Event::Delta(Change::Status { id, muted, deaf }));
            }
            Command::Rename(name) => {
                if name == me.name {
                    return Ok(());
                }
                self.check_name(&name, id)?;
                self.notice(format!("{} 更名为 {name}", me.name));
                self.peers.get_mut(&id).unwrap().user.name.clone_from(&name);
                self.broadcast(Event::Delta(Change::Renamed { id, name }));
            }
            Command::Move(uid, r) if me.admin => {
                ensure!(
                    self.peers.get(&uid).context("用户已离线")?.user.room != WAITING,
                    "请等待该成员自行加入频道"
                );
                ensure!(
                    !self.cfg.room_passwords.contains_key(&r),
                    "密码频道需要成员自行加入"
                );
                self.move_user(uid, r)?;
            }
            Command::Kick(uid) if me.admin && uid != id => {
                let p = self.peers.get(&uid).context("用户已离线")?;
                p.push(Event::Bye("管理员已将你移出服务器".into()));
                self.leave(uid);
            }
            _ => anyhow::bail!("此操作需要管理员权限"),
        }
        Ok(())
    }
    fn prepare_edit(&self, id: Id, msg: Command) -> Result<Option<Edit>> {
        ensure!(
            self.peers.get(&id).context("未连接")?.user.admin,
            "此操作需要管理员权限"
        );
        let mut cfg = self.cfg.clone();
        let change = match msg {
            Command::ReorderRoom { id, target, after } => {
                reorder_rooms(&mut cfg.rooms, id, target, after)?;
                Some(Change::RoomReordered { id, target, after })
            }
            Command::SaveServer {
                name,
                description,
                capacity,
                password,
            } => {
                ensure!(
                    capacity as usize >= self.peers.len(),
                    "人数上限低于在线人数"
                );
                if let Some(pw) = password {
                    ensure!(
                        pw.len() <= 256 && !pw.chars().any(char::is_control),
                        "密码无效"
                    );
                    cfg.password = pw;
                }
                cfg.description = description;
                cfg.name = name;
                cfg.max_clients = capacity;
                let visible = cfg.name != self.cfg.name
                    || cfg.description != self.cfg.description
                    || capacity != self.cfg.max_clients
                    || cfg.password.is_empty() != self.cfg.password.is_empty();
                visible.then(|| Change::Server {
                    name: cfg.name.clone(),
                    description: cfg.description.clone(),
                    capacity,
                    password_required: !cfg.password.is_empty(),
                })
            }
            Command::SaveRoom(mut room, password) => {
                let create = room.id == 0;
                if create {
                    room.id = cfg.allocate_room()?;
                }
                ensure!(
                    room.limit == 0
                        || room.limit as usize
                            >= self
                                .peers
                                .values()
                                .filter(|p| p.user.room == room.id)
                                .count(),
                    "人数上限低于当前频道人数"
                );
                if let Some(pw) = password {
                    ensure!(
                        pw.len() <= 256 && !pw.chars().any(char::is_control),
                        "频道密码无效"
                    );
                    if pw.is_empty() {
                        cfg.room_passwords.remove(&room.id);
                    } else {
                        cfg.room_passwords.insert(room.id, pw);
                    }
                }
                room.locked = cfg.room_passwords.contains_key(&room.id);
                let visible = if create {
                    cfg.rooms.push(room.clone());
                    true
                } else {
                    let id = room.id;
                    let old = cfg
                        .rooms
                        .iter_mut()
                        .find(|r| r.id == id)
                        .context("频道不存在")?;
                    let changed = *old != room;
                    if changed {
                        old.clone_from(&room);
                    }
                    changed
                };
                visible.then_some(Change::RoomSaved(room))
            }
            Command::Delete(id) => {
                delete_room(&mut cfg.rooms, id)?;
                cfg.room_passwords.remove(&id);
                Some(Change::RoomDeleted(id))
            }
            _ => unreachable!(),
        };
        // Include passwords: a password-only edit may leave the public fields unchanged.
        if cfg == self.cfg {
            return Ok(None);
        }
        cfg.validate()?;

        Ok(Some(Edit {
            file: self.file.clone(),
            cfg,
            change,
        }))
    }

    fn commit_edit(&mut self, id: Id, cfg: Config, change: Option<Change>) {
        if let Some(Change::RoomDeleted(deleted)) = &change {
            for p in self.peers.values_mut() {
                if p.user.room == *deleted {
                    p.user.room = WAITING;
                }
            }
        }
        let changed = self.cfg.password != cfg.password;
        self.cfg = cfg;
        if changed {
            self.broadcast(Event::PasswordChanged(id));
        }
        if let Some(change) = change {
            self.broadcast(Event::Delta(change));
        }
    }

    fn move_user(&mut self, uid: Id, room: Id) -> Result<()> {
        if room == WAITING {
            let u = &mut self.peers.get_mut(&uid).context("用户已离线")?.user;
            if u.room != WAITING {
                u.room = WAITING;
                let notice = format!("{} 返回了等候区", u.name);
                self.notice(notice);
                self.broadcast(Event::Delta(Change::Moved {
                    id: uid,
                    room: WAITING,
                    bitrate: 0,
                }));
            }
            return Ok(());
        }
        let dest = self
            .cfg
            .rooms
            .iter()
            .find(|r| r.id == room)
            .context("频道不存在")?;
        let u = &self.peers.get(&uid).context("用户已离线")?.user;
        if u.room == room {
            return Ok(());
        }
        ensure!(
            dest.limit == 0
                || self.peers.values().filter(|p| p.user.room == room).count()
                    < dest.limit as usize,
            "频道已满"
        );
        self.notice(format!("{} 进入了 {}", u.name, dest.name));
        self.peers.get_mut(&uid).unwrap().user.room = room;
        self.broadcast(Event::Delta(Change::Moved {
            id: uid,
            room,
            bitrate: dest.bitrate,
        }));
        Ok(())
    }
    fn voice(&self, id: Id, packet: &[u8]) {
        // Activity carries just the room ID. Both paths enforce the same sender rules.
        let activity = packet.len() == 4;
        debug_assert!(activity || (9..=1008).contains(&packet.len()));
        let Some(p) = self.peers.get(&id) else { return };
        let u = &p.user;
        if u.room == WAITING || u.muted || u.deaf || packet[..4] != u.room.to_be_bytes() {
            return;
        }
        let mut frame = None;
        for (&i, other) in &self.peers {
            if id != i
                && u.room == other.user.room
                && (activity
                    || (other.listening && !other.user.deaf && !other.blocked.contains(&id)))
            {
                let bytes = frame.get_or_insert_with(|| {
                    bytes::Bytes::from([&id.to_be_bytes()[..], packet].concat())
                });
                let _ = other.conn.send_datagram(bytes.clone());
            }
        }
    }
}

// Only edits, admissions and moves can invalidate capacity/password checks.
type EditGate = Arc<tokio::sync::Mutex<()>>;
struct Edit {
    file: PathBuf,
    cfg: Config,
    change: Option<Change>,
}

impl Edit {
    fn persist(
        self,
        hub: &Shared,
        id: Id,
        write: impl FnOnce(&std::path::Path, &Config) -> Result<()>,
    ) -> Result<()> {
        write(&self.file, &self.cfg).context("无法保存设置")?;
        hub.lock().unwrap().commit_edit(id, self.cfg, self.change);
        Ok(())
    }
}

async fn dispatch(hub: &Shared, edits: &EditGate, id: Id, msg: Command) -> Result<()> {
    match msg {
        Command::SaveServer { .. }
        | Command::SaveRoom(..)
        | Command::ReorderRoom { .. }
        | Command::Delete(_) => {
            let permit = edits.clone().lock_owned().await;
            let Some(edit) = hub.lock().unwrap().prepare_edit(id, msg)? else {
                return Ok(());
            };
            let hub = hub.clone();
            // Keep serialization through commit even if the editor disconnects
            // and the session stops polling this future during the disk write.
            tokio::task::spawn_blocking(move || {
                let _permit = permit;
                edit.persist(&hub, id, save)
            })
            .await?
        }
        Command::Join(..) | Command::Move(..) => {
            let _permit = edits.lock().await;
            hub.lock().unwrap().command(id, msg)
        }
        _ => hub.lock().unwrap().command(id, msg),
    }
}

async fn session(conn: Connection, hub: Shared, edits: EditGate, slots: Slots) -> Result<()> {
    let (mut tx, mut rx, login) = timeout(Duration::from_secs(8), async {
        let (tx, mut rx) = conn.accept_bi().await?;
        let msg = recv::<Command>(&mut rx, 4096).await?;
        Ok::<_, anyhow::Error>((tx, rx, msg))
    })
    .await??;
    let (sender, mut events) = mpsc::channel(128);
    let result = {
        let _permit = edits.lock().await;
        let ip = conn.remote_address().ip().to_canonical();
        hub.lock().unwrap().login(login, conn.clone(), sender, ip)
    };
    let id = match result {
        Ok(id) => id,
        Err(e) => {
            let _ = timeout(Duration::from_secs(2), async {
                send(&mut tx, &Event::Bye(e.to_string())).await?;
                tx.finish()?;
                tx.stopped().await?;
                Ok::<_, anyhow::Error>(())
            })
            .await;
            return Ok(());
        }
    };
    drop(slots);
    conn.set_max_concurrent_bi_streams(2u8.into());
    let outgoing = async {
        while let Some(event) = events.recv().await {
            let bye = matches!(event.event, Event::Bye(_));
            let Some(bytes) = event.bytes() else { break };
            if send_bytes(&mut tx, bytes).await.is_err() {
                break;
            }
            if bye {
                let _ = tx.finish();
                let _ = timeout(Duration::from_secs(2), tx.stopped()).await;
                break;
            }
        }
    };
    let incoming = async {
        let mut control = ControlLimit::new(Instant::now());
        // Periodic reports must not consume the user's command allowance.
        let mut reports = limits::Bucket::new(3, 2, Instant::now());
        while let Ok(msg) = recv::<Command>(&mut rx, 8192).await {
            if matches!(msg, Command::Logout) {
                break;
            }
            if matches!(msg, Command::Login { .. }) {
                return Some("重复登录请求");
            }
            let chat = matches!(msg, Command::Chat(..));
            let now = Instant::now();
            let periodic = matches!(msg, Command::ReportQuality(_)) && reports.take(now);
            if !periodic && !control.allow(chat, now) {
                return Some("控制消息频率超限");
            }
            if let Err(e) = dispatch(&hub, &edits, id, msg).await
                && let Some(p) = hub.lock().unwrap().peers.get(&id)
            {
                let message = if chat {
                    format!("{CHAT_REJECTED}{e}")
                } else {
                    e.to_string()
                };
                p.push(Event::Error(message))
            }
        }
        None
    };
    let audio = async {
        let mut rate = AudioLimit::new(Instant::now());
        while let Ok(frame) = conn.read_datagram().await {
            match rate.check(frame.len(), Instant::now()) {
                AudioAction::Forward => hub.lock().unwrap().voice(id, &frame),
                AudioAction::Drop => {}
                AudioAction::Disconnect => return Some("异常语音流量"),
            }
        }
        None
    };
    let violation = tokio::select! {
        result = avatars::serve(&conn,&hub,id) => result,
        _ = outgoing => None,
        result = incoming => result,
        result = audio => result,
    };
    let mut h = hub.lock().unwrap();
    if let Some(reason) = violation {
        let ip = conn.remote_address().ip().to_canonical();
        h.log(format!("异常断开 #{id} IP={ip} 原因={reason}"));
        conn.close(2u8.into(), reason.as_bytes());
    } else {
        conn.close(0u8.into(), b"bye");
    }
    h.leave(id);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use quinn::{RecvStream, SendStream};
    use std::net::SocketAddr;

    fn member_count(state: &State, room: Id) -> usize {
        state.users.iter().filter(|u| u.room == room).count()
    }
    struct Bot {
        conn: Connection,
        tx: SendStream,
        rx: RecvStream,
        id: Id,
        world: State,
    }
    impl Bot {
        async fn enter(ep: &Endpoint, addr: SocketAddr, nick: &str, admin: &str) -> Result<Self> {
            Self::login(ep, addr, nick, admin, PROTOCOL, "").await
        }
        async fn login(
            ep: &Endpoint,
            addr: SocketAddr,
            nick: &str,
            admin: &str,
            version: u32,
            password: &str,
        ) -> Result<Self> {
            let conn = ep.connect(addr, "sonora.local")?.await?;
            let (mut tx, mut rx) = conn.open_bi().await?;
            send(
                &mut tx,
                &Command::Login {
                    version,
                    nick: nick.into(),
                    identity: format!("{:032x}", rand::random::<u128>()),
                    password: password.into(),
                    admin: admin.into(),
                    muted: false,
                    deaf: false,
                },
            )
            .await?;
            let event = recv::<Event>(&mut rx, 8192).await?;
            let Event::Welcome(id) = event else {
                anyhow::bail!("{event:?}")
            };
            let Event::Snapshot(world) = recv(&mut rx, 512 * 1024).await? else {
                anyhow::bail!("missing initial snapshot")
            };
            ensure!(world.user(id).is_some(), "missing current user");
            Ok(Self {
                conn,
                tx,
                rx,
                id,
                world,
            })
        }
        async fn command(&mut self, c: Command) {
            send(&mut self.tx, &c).await.unwrap()
        }
        async fn receive(&mut self) -> Event {
            let event = recv::<Event>(&mut self.rx, 512 * 1024).await.unwrap();
            match &event {
                Event::Snapshot(_) => panic!("unexpected full snapshot after login"),
                Event::Delta(change) => self.world.apply(change.clone()).unwrap(),
                Event::Connections {
                    watched: Some(n), ..
                } => {
                    assert_ne!(n.id, self.id);
                    assert!(n.quality.loss_tenths.is_none_or(|v| v <= 1000));
                }
                _ => {}
            }
            event
        }
        async fn until(&mut self, predicate: impl Fn(&Event) -> bool) -> Event {
            timeout(Duration::from_secs(3), async {
                loop {
                    let event = self.receive().await;
                    if predicate(&event) {
                        return event;
                    }
                }
            })
            .await
            .expect("event timed out")
        }
        async fn state(&mut self, check: impl Fn(&State) -> bool) {
            timeout(Duration::from_secs(3), async {
                while !check(&self.world) {
                    self.receive().await;
                }
            })
            .await
            .expect("state update timed out");
        }
        async fn next_text(&mut self) -> String {
            let Event::Chat { text, .. } = self.until(|e| matches!(e, Event::Chat { .. })).await
            else {
                unreachable!()
            };
            text
        }
        fn speak(&self, room: Id) {
            let mut bytes = room.to_be_bytes().to_vec();
            bytes.extend([0, 0, 0, 1, 0xf8, 0xff, 0xfe]);
            self.conn.send_datagram(bytes.into()).unwrap()
        }
    }
    fn endpoints() -> Result<(Endpoint, Endpoint, SocketAddr)> {
        let identity = generate()?;
        let mut roots = rustls::RootCertStore::empty();
        roots.add(CertificateDer::from(identity.cert.clone()))?;
        let server = Endpoint::server(tls(identity)?, "127.0.0.1:0".parse()?)?;
        let addr = server.local_addr()?;
        let mut ep = Endpoint::client("127.0.0.1:0".parse()?)?;
        ep.set_default_client_config(quinn::ClientConfig::with_root_certificates(Arc::new(
            roots,
        ))?);
        Ok((server, ep, addr))
    }

    #[tokio::test]
    async fn avatars_over_quic_are_scoped_persistent_and_incremental() -> Result<()> {
        use avatar::{Request::*, transfer};
        let (server, ep, addr) = endpoints()?;
        let dir = beside(&format!("avatars-test-{}", rand::random::<u64>()));
        let cfg = Config::default();
        let admin = cfg.admin_key.clone();
        let hub = Arc::new(Mutex::new(Hub::new(cfg, dir.join("server.json"))?));
        let handle = tokio::spawn(serve(server, hub.clone()));
        let mut a = Bot::enter(&ep, addr, "Admin", &admin).await?;
        let mut b = Bot::enter(&ep, addr, "Guest", "").await?;
        let uid = b.id;
        let key = b.world.user(uid).unwrap().identity.clone();
        let mut bytes = std::io::Cursor::new(Vec::new());
        let image = image::RgbaImage::from_fn(256, 256, |x, y| {
            image::Rgba([x as u8, y as u8, rand::random(), 255])
        });
        image.write_to(&mut bytes, image::ImageFormat::Png)?;
        let bytes = bytes.into_inner();
        let hash = fingerprint(&bytes);
        assert!(bytes.len() > 65536);
        assert!(transfer(&b.conn, Put(0), b"bad").await.is_err());
        assert!(transfer(&a.conn, Put(uid), b"bad").await.is_err());
        assert!(
            transfer(&a.conn, Get("../outside".into()), &[])
                .await
                .is_err()
        );
        transfer(&b.conn, Put(uid), &bytes).await?;
        a.state(|s| s.avatar(uid) == Some(hash.as_str())).await;
        assert_eq!(transfer(&a.conn, Get(hash.clone()), &[]).await?, bytes);
        transfer(&b.conn, Put(uid), &bytes).await?;
        b.command(Command::Chat(Target::Server, "after duplicate".into()))
            .await;
        a.until(|event| {
            assert!(!matches!(event, Event::Delta(Change::Avatar { .. })));
            matches!(event, Event::Chat { .. })
        })
        .await;
        // A second owner can repair a damaged shared blob, even at the same length.
        let path = dir.join("avatars").join(format!("{hash}.avatar"));
        std::fs::write(&path, vec![0; bytes.len()])?;
        transfer(&a.conn, Put(0), &bytes).await?;
        b.state(|s| s.avatar(0) == Some(hash.as_str())).await;
        assert_eq!(std::fs::read(path)?, bytes);
        let store = avatars::Store::open(dir.join("avatars"))?;
        assert_eq!(store.hash(&key), Some(hash.clone()));
        assert_eq!(store.hash("server"), Some(hash.clone()));
        let c = Bot::enter(&ep, addr, "Late", "").await?;
        assert_eq!(c.world.avatar(uid), Some(hash.as_str()));
        assert_eq!(c.world.avatar(0), Some(hash.as_str()));
        transfer(&a.conn, Remove(uid), &[]).await?;
        b.state(|s| s.avatar(uid).is_none()).await;
        assert_eq!(transfer(&b.conn, Get(hash.clone()), &[]).await?, bytes);
        let store = avatars::Store::open(dir.join("avatars"))?;
        assert_eq!(store.hash(&key), None);
        assert!(transfer(&c.conn, Remove(a.id), &[]).await.is_err());
        assert!(transfer(&c.conn, Put(c.id), b"not an image").await.is_err());
        b.command(Command::Chat(Target::Server, "ok".into())).await;
        assert_eq!(a.next_text().await, "ok");
        handle.abort();
        finish_logs(&hub);
        std::fs::remove_dir_all(&dir)?;
        Ok(())
    }
    #[tokio::test]
    async fn guest_login_does_not_clear_admin_lock() -> Result<()> {
        let (server, ep, addr) = endpoints()?;
        let dir = beside(&format!("admin-limit-{}", rand::random::<u64>()));
        let cfg = Config::default();
        let admin = cfg.admin_key.clone();
        let hub = Arc::new(Mutex::new(Hub::new(cfg, dir.join("server.json"))?));
        let handle = tokio::spawn(serve(server, hub.clone()));
        for _ in 0..5 {
            let error = Bot::enter(&ep, addr, "tester", "invalid-key")
                .await
                .err()
                .unwrap();
            assert!(error.to_string().contains("管理密钥错误"));
        }
        let mut guest = Bot::enter(&ep, addr, "guest", "").await?;
        guest
            .until(|e| matches!(e, Event::Notice(text) if text == "guest 已连接"))
            .await;
        let blocked = Bot::enter(&ep, addr, "tester", &admin).await.err().unwrap();
        assert!(blocked.to_string().contains("管理密钥验证已临时限制"));
        handle.abort();
        drop(guest);
        timeout(Duration::from_secs(3), ep.wait_idle()).await?;
        finish_logs(&hub);
        let entries = collect_test_logs(&dir)?;
        assert_eq!(entries.matches("用户=\"guest\" IP=127.0.0.1").count(), 1);
        assert!(!entries.contains("guest 已连接"));
        assert_eq!(entries.matches("临时封禁 IP=127.0.0.1").count(), 1);
        assert!(!entries.contains("invalid-key") && !entries.contains(&admin));
        std::fs::remove_dir(dir)?;
        Ok(())
    }

    fn collect_test_logs(dir: &std::path::Path) -> Result<String> {
        let logs = dir.join("logs");
        let mut entries = String::new();
        for file in std::fs::read_dir(&logs)? {
            let path = file?.path();
            entries.push_str(&std::fs::read_to_string(&path)?);
            std::fs::remove_file(path)?;
        }
        std::fs::remove_dir(logs)?;
        Ok(entries)
    }

    #[tokio::test]
    async fn bans_survive_reconnect_without_kicking_shared_ip_peers() -> Result<()> {
        let (server, ep, addr) = endpoints()?;
        let dir = beside(&format!("limits-{}", rand::random::<u64>()));
        let mut cfg = Config {
            password: "secret".into(),
            next_room_id: 2,
            ..Config::default()
        };
        let admin = cfg.admin_key.clone();
        cfg.rooms.push(Room {
            id: 1,
            name: "test".into(),
            topic: String::new(),
            limit: 0,
            bitrate: DEFAULT_BITRATE,
            locked: true,
            parent: None,
        });
        cfg.room_passwords.insert(1, "room-secret".into());
        let hub = Arc::new(Mutex::new(Hub::new(cfg, dir.join("server.json"))?));
        let handle = tokio::spawn(serve(server, hub.clone()));
        let mut a = Bot::login(&ep, addr, "A", &admin, PROTOCOL, "secret").await?;
        let mut b = Bot::login(&ep, addr, "B", "", PROTOCOL, "secret").await?;
        for _ in 0..5 {
            b.command(Command::Join(1, "bad-guess".into())).await;
            b.until(|e| matches!(e, Event::Error(s) if s.contains("频道密码错误")))
                .await;
        }
        b.command(Command::Join(1, "room-secret".into())).await;
        b.until(|e| matches!(e, Event::Error(s) if s.contains("临时限制")))
            .await;
        a.command(Command::Join(1, String::new())).await;
        a.state(|s| member_count(s, 1) == 1 && member_count(s, WAITING) == 1)
            .await;
        for _ in 0..5 {
            let error = Bot::login(&ep, addr, "C", "", PROTOCOL, "bad-guess")
                .await
                .err()
                .unwrap();
            assert!(error.to_string().contains("服务器密码错误"));
        }
        let blocked = Bot::login(&ep, addr, "C", "", PROTOCOL, "secret")
            .await
            .err()
            .unwrap();
        assert!(blocked.to_string().contains("临时限制"));
        b.command(Command::Chat(Target::Server, "still online".into()))
            .await;
        assert_eq!(a.next_text().await, "still online");
        handle.abort();
        drop((a, b));
        timeout(Duration::from_secs(3), ep.wait_idle()).await?;
        finish_logs(&hub);
        let entries = collect_test_logs(&dir)?;
        assert_eq!(entries.matches("临时封禁 IP=127.0.0.1").count(), 2);
        assert!(
            !entries.contains("bad-guess")
                && !entries.contains("secret")
                && !entries.contains(&admin)
        );
        std::fs::remove_dir(dir)?;
        Ok(())
    }

    #[tokio::test]
    async fn migrated_ip_reaches_only_admins_without_relogin() -> Result<()> {
        let (server, ep, addr) = endpoints()?;
        let cfg = Config::default();
        let admin = cfg.admin_key.clone();
        let dir = beside(&format!("test-migration-{}", rand::random::<u64>()));
        std::fs::create_dir(&dir)?;
        let hub = Arc::new(Mutex::new(Hub::new(cfg, dir.join("server.json"))?));
        let task = tokio::spawn(serve(server, hub.clone()));
        let mut a = Bot::enter(&ep, addr, "Admin", &admin).await?;
        let mut b = Bot::enter(&ep, addr, "Guest", "").await?;
        a.state(|s| s.user(b.id).is_some()).await;
        let ip: IpAddr = "127.0.0.2".parse()?;
        let socket = std::net::UdpSocket::bind((ip, 0))?;
        socket.set_nonblocking(true)?;
        ep.rebind(socket)?;
        b.command(Command::Chat(Target::Server, "move".into()))
            .await;
        assert_eq!(a.next_text().await, "move");
        hub.lock().unwrap().network();
        a.state(|s| s.user(b.id).unwrap().ip == Some(ip)).await;
        b.until(|e| matches!(e, Event::Connections { .. })).await;
        assert!(b.world.users.iter().all(|user| user.ip.is_none()));
        task.abort();
        finish_logs(&hub);
        std::fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[tokio::test]
    async fn three_users_over_quic() -> Result<()> {
        let (server, ep, addr) = endpoints()?;
        let cfg = Config::default();
        let admin = cfg.admin_key.clone();
        let dir = beside(&format!("test-{}", rand::random::<u64>()));
        std::fs::create_dir(&dir)?;
        let file = dir.join("server.json");
        let mut server_hub = Hub::new(cfg, file.clone())?;
        server_hub.started -= Duration::from_secs(90);
        let hub = Arc::new(Mutex::new(server_hub));
        let handle = tokio::spawn(serve(server, hub.clone()));
        assert!(
            Bot::login(&ep, addr, "Other", "", PROTOCOL - 1, "")
                .await
                .err()
                .unwrap()
                .to_string()
                .contains("协议版本")
        );
        let mut a = Bot::enter(&ep, addr, "Alice", &admin).await?;
        let mut b = Bot::enter(&ep, addr, "Bob", "").await?;
        let mut c = Bot::enter(&ep, addr, "Carol", "").await?;
        assert!(
            Bot::enter(&ep, addr, "bob", "")
                .await
                .err()
                .unwrap()
                .to_string()
                .contains("昵称")
        );
        assert!(
            Bot::enter(&ep, addr, "Dan", "wrong")
                .await
                .err()
                .unwrap()
                .to_string()
                .contains("密钥")
        );
        a.state(|s| {
            s.rooms.is_empty()
                && s.uptime_secs >= 90
                && s.users.len() == 3
                && s.users.iter().all(|u| u.ip.is_some() && u.room == WAITING)
        })
        .await;
        b.state(|s| s.users.len() == 3 && s.users.iter().all(|u| u.ip.is_none()))
            .await;
        let sample = Quality {
            ms: Some(81),
            loss_tenths: Some(17),
        };
        b.command(Command::ReportQuality(sample)).await;
        b.command(Command::Watch(Some(a.id))).await;
        b.until(|e| matches!(e, Event::Connections { watched: Some(n), .. } if n.id == a.id && n.quality == Quality::default())).await;
        b.command(Command::Watch(None)).await;
        b.until(|e| matches!(e, Event::Connections { watched: None, .. }))
            .await;
        a.command(Command::Watch(Some(b.id))).await;
        a.until(|e| matches!(e, Event::Connections { watched: Some(n), .. } if n.id == b.id && n.quality == sample))
            .await;
        a.command(Command::Watch(None)).await;
        a.until(|e| matches!(e, Event::Connections { watched: None, .. }))
            .await;
        b.command(Command::Chat(
            Target::Channel(WAITING),
            "禁止等候区频道消息".into(),
        ))
        .await;
        b.until(|e| matches!(e,Event::Error(s) if s.contains("先加入")))
            .await;
        b.command(Command::Listen {
            enabled: true,
            blocked: vec![],
        })
        .await;
        c.command(Command::Listen {
            enabled: true,
            blocked: vec![],
        })
        .await;
        a.command(Command::Listen {
            enabled: true,
            blocked: vec![],
        })
        .await;
        a.speak(WAITING);
        assert!(
            timeout(Duration::from_millis(100), b.conn.read_datagram())
                .await
                .is_err()
        );
        let room = |id, name: &str, rate| Room {
            id,
            name: name.into(),
            topic: "".into(),
            limit: 0,
            bitrate: rate,
            locked: false,
            parent: None,
        };
        a.command(Command::SaveRoom(room(0, "接待大厅", 128), None))
            .await;
        a.command(Command::SaveRoom(
            room(0, "小队", 64),
            Some("room-secret".into()),
        ))
        .await;
        c.state(|s| s.room(2).is_some_and(|r| r.locked)).await;
        let stored = Config::read(&file)?;
        assert!(stored.rooms[1].locked);
        assert_eq!(
            stored.room_passwords.get(&2).map(String::as_str),
            Some("room-secret")
        );
        {
            let h = hub.lock().unwrap();
            let server_edit = |password| Command::SaveServer {
                name: stored.name.clone(),
                description: stored.description.clone(),
                capacity: stored.max_clients,
                password,
            };
            assert!(h.prepare_edit(a.id, server_edit(None))?.is_none());
            assert!(
                h.prepare_edit(a.id, server_edit(Some("changed".into())))?
                    .is_some()
            );
            let room_edit = |password| Command::SaveRoom(room(2, "小队", 64), password);
            assert!(h.prepare_edit(a.id, room_edit(None))?.is_none());
            assert!(
                h.prepare_edit(a.id, room_edit(Some("room-secret".into())))?
                    .is_none()
            );
            assert!(
                h.prepare_edit(a.id, room_edit(Some("changed".into())))?
                    .is_some()
            );
        }
        let reorder = || Command::ReorderRoom {
            id: 2,
            target: 1,
            after: false,
        };
        b.command(reorder()).await;
        b.until(|e| matches!(e, Event::Error(s) if s.contains("权限")))
            .await;
        assert_eq!(Config::read(&file)?.rooms[0].id, 1);
        a.command(reorder()).await;
        c.state(|s| s.rooms.first().is_some_and(|r| r.id == 2 && r.locked))
            .await;
        let sorted = Config::read(&file)?;
        assert_eq!(sorted.rooms[0].id, 2);
        assert_eq!(sorted.room_passwords, stored.room_passwords);
        a.command(Command::Join(2, String::new())).await;
        let admin_id = a.id;
        a.state(|s| s.user(admin_id).unwrap().room == 2).await;
        a.command(Command::Move(b.id, 1)).await;
        a.until(|e| matches!(e,Event::Error(s) if s.contains("自行")))
            .await;
        b.command(Command::Join(2, "bad".into())).await;
        b.until(|e| matches!(e,Event::Error(s) if s.contains("频道密码")))
            .await;
        a.command(Command::Join(1, String::new())).await;
        b.command(Command::Join(1, String::new())).await;
        c.command(Command::Join(2, "room-secret".into())).await;
        a.state(|s| member_count(s, 1) == 2 && member_count(s, 2) == 1)
            .await;

        a.command(Command::Move(b.id, 2)).await;
        a.until(|e| matches!(e,Event::Error(s) if s.contains("密码频道")))
            .await;
        a.command(Command::Chat(Target::Channel(1), "频道".into()))
            .await;
        a.command(Command::Chat(Target::Private(c.id), "私聊".into()))
            .await;
        a.command(Command::Chat(Target::Private(a.id), "自己".into()))
            .await;
        a.command(Command::Chat(Target::Server, "全服".into()))
            .await;
        for expected in ["频道", "私聊", "自己", "全服"] {
            assert_eq!(a.next_text().await, expected);
        }
        assert_eq!(b.next_text().await, "频道");
        assert_eq!(b.next_text().await, "全服");
        assert_eq!(c.next_text().await, "私聊");
        assert_eq!(c.next_text().await, "全服");
        a.speak(1);
        let bytes = timeout(Duration::from_secs(2), b.conn.read_datagram()).await??;
        assert_eq!(bytes[..4], a.id.to_be_bytes());
        assert_eq!(bytes[8..], [0, 0, 0, 1, 0xf8, 0xff, 0xfe]);
        for (enabled, blocked) in [(false, vec![]), (true, vec![a.id])] {
            b.command(Command::Listen { enabled, blocked }).await;
            b.command(Command::Watch(Some(a.id))).await;
            b.until(|e| matches!(e, Event::Connections { watched: Some(n), .. } if n.id == a.id))
                .await;
            a.speak(1);
            a.conn
                .send_datagram(bytes::Bytes::copy_from_slice(&1u32.to_be_bytes()))?;
            let signal = timeout(Duration::from_secs(1), b.conn.read_datagram()).await??;
            assert_eq!(
                signal.as_ref(),
                [a.id.to_be_bytes(), 1u32.to_be_bytes()].concat()
            );
            assert!(
                timeout(Duration::from_millis(90), b.conn.read_datagram())
                    .await
                    .is_err()
            );
            b.command(Command::Watch(None)).await;
            b.until(|e| matches!(e, Event::Connections { watched: None, .. }))
                .await;
        }
        b.command(Command::Listen {
            enabled: true,
            blocked: vec![],
        })
        .await;
        assert!(
            timeout(Duration::from_millis(120), c.conn.read_datagram())
                .await
                .is_err()
        );
        b.command(Command::Status {
            muted: true,
            deaf: true,
        })
        .await;
        a.state(|s| s.user(b.id).unwrap().deaf).await;
        b.command(Command::Rename("Bobby".into())).await;
        a.state(|s| {
            s.user(b.id)
                .is_some_and(|u| u.name == "Bobby" && u.deaf && u.muted && u.ip.is_some())
        })
        .await;
        c.state(|s| {
            s.user(b.id)
                .is_some_and(|u| u.name == "Bobby" && u.deaf && u.muted && u.ip.is_none())
        })
        .await;
        a.speak(1);
        b.speak(1);
        a.conn
            .send_datagram(bytes::Bytes::copy_from_slice(&1u32.to_be_bytes()))?;
        b.conn
            .send_datagram(bytes::Bytes::copy_from_slice(&1u32.to_be_bytes()))?;
        let signal = timeout(Duration::from_secs(1), b.conn.read_datagram()).await??;
        assert_eq!(
            signal.as_ref(),
            [a.id.to_be_bytes(), 1u32.to_be_bytes()].concat()
        );
        assert!(
            timeout(Duration::from_millis(120), b.conn.read_datagram())
                .await
                .is_err()
        );
        assert!(
            timeout(Duration::from_millis(120), a.conn.read_datagram())
                .await
                .is_err()
        );
        b.command(Command::Delete(2)).await;
        b.until(|e| matches!(e,Event::Error(s) if s.contains("权限")))
            .await;
        let server_edit = |password| Command::SaveServer {
            name: "新服".into(),
            description: "服务器说明测试".into(),
            capacity: 32,
            password,
        };
        b.command(server_edit(None)).await;
        b.until(|e| matches!(e,Event::Error(s) if s.contains("权限")))
            .await;
        a.command(Command::SaveRoom(room(1, "接待大厅", 32), None))
            .await;
        a.until(|e| matches!(e,Event::Error(s) if s.contains("码率")))
            .await;
        a.command(server_edit(Some("test-password".into()))).await;
        b.state(|s| {
            s.password_required
                && s.description == "服务器说明测试"
                && s.capacity == 32
                && s.room(1).unwrap().bitrate == 128
        })
        .await;
        // Both passwords change on disk, but both locks remain enabled.
        let locked_room = b.world.room(2).unwrap().clone();
        assert!(locked_room.locked);
        a.command(Command::SaveRoom(locked_room, Some("new-room-key".into())))
            .await;
        a.command(server_edit(Some("new-server-key".into()))).await;
        // Use the ordered chat echo to bound the check without a timing delay.
        a.command(Command::Chat(Target::Server, "edits-done".into()))
            .await;
        let editor = a.id;
        b.until(|event| {
            assert!(!matches!(
                event,
                Event::Delta(Change::RoomSaved(_) | Change::Server { .. }) | Event::Chat { .. }
            ));
            matches!(event, Event::PasswordChanged(id) if *id == editor)
        })
        .await;
        b.until(|event| {
            assert!(!matches!(
                event,
                Event::Delta(Change::RoomSaved(_) | Change::Server { .. })
                    | Event::PasswordChanged(_)
            ));
            matches!(event, Event::Chat { text, .. } if text == "edits-done")
        })
        .await;
        let saved = Config::read(&file)?;
        assert_eq!(saved.password, "new-server-key");
        assert_eq!(saved.room_passwords[&2], "new-room-key");
        a.command(server_edit(Some(String::new()))).await;
        a.command(Command::SaveRoom(room(2, "改名", 192), None))
            .await;
        b.state(|s| {
            !s.password_required && s.room(2).is_some_and(|r| r.bitrate == 192 && r.locked)
        })
        .await;
        a.command(Command::SaveRoom(room(2, "改名", 16), Some(String::new())))
            .await;
        c.state(|s| s.room(2).is_some_and(|r| r.bitrate == 16 && !r.locked))
            .await;
        a.command(Command::Move(b.id, 2)).await;
        c.state(|s| member_count(s, 2) == 2).await;
        c.command(Command::Chat(Target::Channel(2), "改名后发言".into()))
            .await;
        assert_eq!(c.next_text().await, "改名后发言");
        a.command(Command::Delete(1)).await;
        a.command(Command::Delete(2)).await;
        c.state(|s| s.rooms.is_empty() && member_count(s, WAITING) == 3 && s.name == "新服")
            .await;
        let mut restarted = Config::read(&file)?;
        assert!(restarted.rooms.is_empty());
        assert_eq!(restarted.allocate_room()?, 3);
        a.command(Command::Kick(b.id)).await;
        b.until(|e| matches!(e, Event::Bye(_))).await;
        c.state(|s| s.user(b.id).is_none() && s.users.len() == 2)
            .await;
        c.command(Command::Logout).await;
        timeout(Duration::from_secs(1), c.conn.closed()).await?;
        let reconnected = Bot::enter(&ep, addr, "Carol", "").await?;
        assert_ne!(c.id, reconnected.id);
        a.state(|s| {
            s.users.len() == 2
                && s.user(c.id).is_none()
                && s.user(reconnected.id).is_some_and(|u| u.ip.is_some())
        })
        .await;
        assert!(reconnected.world.users.iter().all(|u| u.ip.is_none()));
        finish_logs(&hub);
        let logs = dir.join("logs");
        let mut entries = String::new();
        for log in std::fs::read_dir(&logs)? {
            let path = log?.path();
            entries.push_str(&std::fs::read_to_string(&path)?);
            std::fs::remove_file(path)?;
        }
        assert_eq!(Config::read(&file)?.description, "服务器说明测试");
        assert!(
            entries.contains("IP=127.0.0.1")
                && [
                    "正文=",
                    "目标=",
                    "改名后发言",
                    "禁止等候区频道消息",
                    "全服",
                    "私聊",
                    "编辑",
                    "创建频道",
                    "删除频道",
                    "闭麦",
                    "静音",
                    "test-password",
                    "room-secret",
                    admin.as_str()
                ]
                .iter()
                .all(|s| !entries.contains(s))
        );
        handle.abort();
        std::fs::remove_dir(logs)?;
        std::fs::remove_file(file)?;
        std::fs::remove_dir(dir)?;
        Ok(())
    }
    #[test]
    fn daily_log_uses_local_date() -> Result<()> {
        let dir = beside(&format!("test-log-{}", rand::random::<u64>()));
        let writer = LogWriter::start(dir.clone());
        for (time, msg) in [
            ("2026-12-15T23:59:58+08:00", "first"),
            ("2026-12-15T23:59:59+08:00", "second"),
            ("2026-12-16T00:00:00+08:00", "third\r\nline\nend\r!"),
        ] {
            assert!(writer.try_write(chrono::DateTime::parse_from_rfc3339(time)?, msg.into()));
        }
        drop(writer);
        let day1 = dir.join("2026-12-15.log");
        let day2 = dir.join("2026-12-16.log");
        let first = std::fs::read_to_string(&day1)?;
        assert_eq!(first.lines().count(), 2);
        assert!(first.contains("first") && first.contains("second") && !first.contains("third"));
        let second = std::fs::read_to_string(&day2)?;
        assert_eq!(second.lines().count(), 1);
        assert!(second.contains("third  line end !"));
        std::fs::remove_file(day1)?;
        std::fs::remove_file(day2)?;
        std::fs::remove_dir(dir)?;
        Ok(())
    }
    #[test]
    fn config_write_leaves_hub_available_and_failure_does_not_commit() {
        let file = beside("unused.json");
        let hub = Arc::new(Mutex::new(
            Hub::new(Config::default(), file.clone()).unwrap(),
        ));
        let mut cfg = hub.lock().unwrap().cfg.clone();
        cfg.name = "new".into();
        let edit = Edit {
            file,
            cfg,
            change: Some(Change::RoomDeleted(1)),
        };
        let result = edit.persist(&hub, 1, |_, _| {
            assert!(
                hub.try_lock().is_ok(),
                "voice forwarding must have access during disk IO"
            );
            anyhow::bail!("write failed")
        });
        assert!(result.is_err());
        assert_ne!(hub.lock().unwrap().cfg.name, "new");
        finish_logs(&hub);
    }
    #[test]
    fn config_creation_and_strict_validation() -> Result<()> {
        let file = beside(&format!("config-{}.json", rand::random::<u64>()));
        let fresh = Config::read(&file)?;
        assert_eq!(fresh.admin_key.len(), 32);
        assert_eq!(Config::read(&file)?.admin_key, fresh.admin_key);
        let mut invalid = serde_json::to_value(&fresh)?;
        invalid.as_object_mut().unwrap().remove("admin_key");
        save(&file, &invalid)?;
        assert!(Config::read(&file).is_err());
        assert_eq!(load::<serde_json::Value>(&file)?, invalid);
        let mut invalid = serde_json::to_value(&fresh)?;
        invalid["bitrate"] = serde_json::json!(64);
        assert!(serde_json::from_value::<Config>(invalid).is_err());
        let mut invalid = serde_json::to_value(&fresh)?;
        invalid["rooms"] = serde_json::json!([{
            "id": 1, "parent": null, "name": "test", "topic": "", "limit": 0, "locked": false
        }]);
        save(&file, &invalid)?;
        assert!(Config::read(&file).is_err());
        invalid["rooms"][0]["bitrate"] = serde_json::json!(32);
        save(&file, &invalid)?;
        assert!(Config::read(&file).is_err());
        assert_eq!(load::<serde_json::Value>(&file)?, invalid);
        std::fs::remove_file(file)?;
        Ok(())
    }
    #[test]
    fn room_counter_is_required_and_survives_deletion_and_restart() -> Result<()> {
        let file = beside(&format!("counter-{}.json", rand::random::<u64>()));
        let mut existing = serde_json::to_value(Config::default())?;
        existing["rooms"] = serde_json::json!([{
            "id": 42, "parent": null, "name": "test", "topic": "", "limit": 0, "locked": false, "bitrate": 64
        }]);
        save(&file, &existing)?;
        assert!(Config::read(&file).is_err());
        existing.as_object_mut().unwrap().remove("next_room_id");
        save(&file, &existing)?;
        assert!(Config::read(&file).is_err());
        existing["next_room_id"] = serde_json::json!(43);
        save(&file, &existing)?;
        let mut cfg = Config::read(&file)?;
        cfg.rooms.clear();
        save(&file, &cfg)?;
        assert_eq!(Config::read(&file)?.allocate_room()?, 43);
        cfg.next_room_id = Id::MAX;
        assert!(cfg.allocate_room().is_err());
        std::fs::remove_file(file)?;
        Ok(())
    }
    #[test]
    fn sort_only_siblings_and_keep_subtrees() {
        let mut cfg = Config {
            next_room_id: 6,
            ..Config::default()
        };
        for (id, parent) in [
            (1, None),
            (2, None),
            (3, Some(1)),
            (4, Some(1)),
            (5, Some(3)),
        ] {
            cfg.rooms.push(Room {
                id,
                parent,
                name: format!("频道{id}"),
                topic: String::new(),
                limit: 0,
                bitrate: DEFAULT_BITRATE,
                locked: false,
            });
        }
        reorder_rooms(&mut cfg.rooms, 1, 2, true).unwrap();
        reorder_rooms(&mut cfg.rooms, 4, 3, false).unwrap();
        let ids = cfg.rooms.iter().map(|r| r.id).collect::<Vec<_>>();
        assert_eq!(ids, [2, 1, 4, 3, 5]);
        assert_eq!(cfg.rooms[4].parent, Some(3));
        let previous = cfg.rooms.clone();
        assert!(reorder_rooms(&mut cfg.rooms, 1, 3, true).is_err());
        assert!(reorder_rooms(&mut cfg.rooms, 2, 999, false).is_err());
        assert!(reorder_rooms(&mut cfg.rooms, 0, 1, false).is_err());
        assert_eq!(cfg.rooms, previous);
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn channel_index_accepts_unsorted_parents_and_checks_scope() {
        let mut cfg = Config {
            next_room_id: 6,
            ..Config::default()
        };
        for id in (1..=5).rev() {
            cfg.rooms.push(Room {
                id,
                parent: (id > 1).then_some(id - 1),
                name: "同名".into(),
                limit: 0,
                topic: String::new(),
                locked: false,
                bitrate: DEFAULT_BITRATE,
            });
        }
        assert!(cfg.validate().is_err()); // Five levels.
        cfg.rooms[0].parent = Some(2);
        assert!(cfg.validate().is_err()); // Duplicate sibling name.
        cfg.rooms[0].name = "另一间".into();
        cfg.room_passwords.insert(5, "test".into());
        cfg.validate().unwrap();
        cfg.rooms[0].id = 3;
        assert!(
            cfg.validate()
                .unwrap_err()
                .to_string()
                .contains("频道 ID 重复")
        );
        cfg.rooms[0].id = 5;
        cfg.room_passwords.insert(6, "test".into());
        assert!(cfg.validate().is_err());
    }

    #[test]
    fn rejects_broken_channel_trees() {
        let mut cfg = Config::default();
        assert!(cfg.validate().is_ok());
        assert_eq!(cfg.bind, "0.0.0.0:2303");
        assert!(
            cfg.rooms.is_empty()
                && cfg.max_clients == 128
                && cfg.admin_key != Config::default().admin_key
        );
        cfg.next_room_id = 2;
        cfg.rooms.push(Room {
            id: 1,
            parent: Some(1),
            name: "test".into(),
            limit: 0,
            topic: String::new(),
            locked: false,
            bitrate: DEFAULT_BITRATE,
        });
        assert!(cfg.validate().is_err());
        cfg.rooms[0].parent = Some(777);
        assert!(cfg.validate().is_err());
    }
}
