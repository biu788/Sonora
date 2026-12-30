use anyhow::{Context, Result, ensure};
use quinn::{RecvStream, SendStream};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
pub mod avatar;
pub mod daily_log;
#[cfg(windows)]
pub mod licenses;
#[cfg(windows)]
pub mod windows_icon;
use std::{
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

pub const PORT: u16 = 2303;
pub const PROTOCOL: u32 = 10;
#[derive(Copy, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Language {
    #[default]
    #[serde(rename = "zh-CN")]
    Chinese,
    #[serde(rename = "en")]
    English,
}
pub const DEFAULT_BITRATE: u16 = 64;
pub const BITRATES: [u16; 4] = [16, DEFAULT_BITRATE, 128, 192];

pub type Id = u32;
pub const WAITING: Id = 0;
pub const CHAT_REJECTED: &str = "消息发送失败：";

#[cfg(windows)]
fn windows_resource(kind: u16, id: u16) -> Option<&'static [u8]> {
    use windows_sys::Win32::System::LibraryLoader::*;
    // Numeric resource identifiers use MAKEINTRESOURCEW. The main executable
    // owns the read-only bytes for the entire lifetime of the process.
    unsafe {
        let module = GetModuleHandleW(std::ptr::null());
        let resource = FindResourceW(module, id as _, kind as _);
        if resource.is_null() {
            return None;
        }
        let len = SizeofResource(module, resource) as usize;
        let handle = LoadResource(module, resource);
        if handle.is_null() || len == 0 {
            return None;
        }
        let data = LockResource(handle).cast::<u8>();
        if data.is_null() {
            return None;
        }
        Some(std::slice::from_raw_parts(data, len))
    }
}

pub fn valid_chat(text: &str) -> bool {
    !text.trim().is_empty() && text.chars().count() <= 1000 && !text.chars().any(char::is_control)
}

pub fn beside(name: &str) -> PathBuf {
    std::env::current_exe()
        .expect("无法获取程序路径")
        .with_file_name(name)
}
pub fn load<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let bytes = fs::read(path)?;
    serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
        .with_context(|| format!("配置文件格式错误 {}", path.display()))
}
pub fn save(path: &Path, data: &impl Serialize) -> Result<()> {
    use std::io::Write;
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut f = fs::File::create(&tmp)?;
    f.write_all(&serde_json::to_vec_pretty(data)?)?;
    f.sync_all()?;
    drop(f);
    fs::rename(&tmp, path)?;
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Room {
    pub id: Id,
    // A top-level room sends null. A missing field is a malformed room.
    #[serde(deserialize_with = "Option::deserialize")]
    pub parent: Option<Id>,
    pub name: String,
    pub topic: String,
    pub limit: u16,
    pub bitrate: u16,
    pub locked: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct User {
    pub avatar: Option<String>,
    pub id: Id,
    pub name: String,
    pub room: Id,
    pub identity: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ip: Option<std::net::IpAddr>,
    pub muted: bool,
    pub deaf: bool,
    pub admin: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub avatar: Option<String>,
    pub description: String,
    pub uptime_secs: u64,
    pub name: String,
    pub rooms: Vec<Room>,
    pub users: Vec<User>,
    pub capacity: u16,
    pub password_required: bool,
}

// A connection begins with one snapshot. All later changes share the same
// reliable, ordered control stream. No voice datagrams mutate this state.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Change {
    Avatar {
        id: Id,
        hash: Option<String>,
    },
    Joined(User),
    Left(Id),
    Address {
        id: Id,
        ip: std::net::IpAddr,
    },
    Status {
        id: Id,
        muted: bool,
        deaf: bool,
    },
    Renamed {
        id: Id,
        name: String,
    },
    Moved {
        id: Id,
        room: Id,
        bitrate: u16,
    },
    RoomSaved(Room),
    RoomDeleted(Id),
    RoomReordered {
        id: Id,
        target: Id,
        after: bool,
    },
    Server {
        name: String,
        description: String,
        capacity: u16,
        password_required: bool,
    },
}

pub fn reorder_rooms(rooms: &mut Vec<Room>, id: Id, target: Id, after: bool) -> Result<()> {
    let index = |id| rooms.iter().position(|r| r.id == id).context("频道不存在");
    let from = index(id)?;
    let to = index(target)?;
    ensure!(rooms[from].parent == rooms[to].parent, "只能对同级频道排序");
    if from != to {
        let room = rooms.remove(from);
        rooms.insert(to - usize::from(from < to) + usize::from(after), room);
    }
    Ok(())
}

pub fn delete_room(rooms: &mut Vec<Room>, id: Id) -> Result<()> {
    let index = rooms
        .iter()
        .position(|r| r.id == id)
        .context("频道不存在")?;
    let parent = rooms.remove(index).parent;
    for child in rooms.iter_mut().filter(|r| r.parent == Some(id)) {
        child.parent = parent;
    }
    Ok(())
}

impl State {
    pub fn avatar(&self, id: Id) -> Option<&str> {
        if id == 0 {
            self.avatar.as_deref()
        } else {
            self.user(id)?.avatar.as_deref()
        }
    }
    fn user_mut(&mut self, id: Id) -> Result<&mut User> {
        self.users
            .iter_mut()
            .find(|u| u.id == id)
            .context("未知成员")
    }
    pub fn apply(&mut self, change: Change) -> Result<()> {
        match change {
            Change::Avatar { id, hash } => {
                ensure!(
                    hash.as_deref().is_none_or(avatar::valid_hash),
                    "头像标识无效"
                );
                if id == 0 {
                    self.avatar = hash;
                } else {
                    self.user_mut(id)?.avatar = hash;
                }
            }
            Change::Joined(user) => {
                ensure!(
                    user.id != 0 && self.user(user.id).is_none() && user.room == WAITING,
                    "无效的成员加入事件"
                );
                self.users.push(user);
            }
            Change::Left(id) => {
                let index = self
                    .users
                    .iter()
                    .position(|u| u.id == id)
                    .context("未知成员")?;
                self.users.remove(index);
            }
            Change::Address { id, ip } => self.user_mut(id)?.ip = Some(ip),
            Change::Status { id, muted, deaf } => {
                let u = self.user_mut(id)?;
                (u.muted, u.deaf) = (muted, deaf);
            }
            Change::Renamed { id, name } => self.user_mut(id)?.name = name,
            Change::Moved { id, room, bitrate } => {
                ensure!(
                    if room == WAITING {
                        bitrate == 0
                    } else {
                        self.room(room).is_some_and(|r| r.bitrate == bitrate)
                    },
                    "频道状态不同步"
                );
                self.user_mut(id)?.room = room;
            }
            Change::RoomSaved(room) => {
                ensure!(
                    room.id != WAITING && BITRATES.contains(&room.bitrate),
                    "无效的频道设置"
                );
                if let Some(existing) = self.rooms.iter_mut().find(|r| r.id == room.id) {
                    *existing = room;
                } else {
                    self.rooms.push(room);
                }
            }
            Change::RoomDeleted(id) => {
                delete_room(&mut self.rooms, id)?;
                for u in self.users.iter_mut().filter(|u| u.room == id) {
                    u.room = WAITING;
                }
            }
            Change::RoomReordered { id, target, after } => {
                reorder_rooms(&mut self.rooms, id, target, after)?
            }
            Change::Server {
                name,
                description,
                capacity,
                password_required,
            } => {
                self.name = name;
                self.description = description;
                self.capacity = capacity;
                self.password_required = password_required;
            }
        }
        Ok(())
    }
    pub fn user(&self, id: Id) -> Option<&User> {
        self.users.iter().find(|u| u.id == id)
    }
    pub fn room(&self, id: Id) -> Option<&Room> {
        self.rooms.iter().find(|u| u.id == id)
    }
}
#[derive(Copy, Clone, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
pub enum Target {
    Server,
    Channel(Id),
    Private(Id),
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Command {
    Login {
        version: u32,
        nick: String,
        identity: String,
        password: String,
        admin: String,
        muted: bool,
        deaf: bool,
    },
    Join(Id, String),
    Watch(Option<Id>),
    ReportQuality(Quality),
    Listen {
        enabled: bool,
        blocked: Vec<Id>,
    },
    Status {
        muted: bool,
        deaf: bool,
    },
    Chat(Target, String),
    Rename(String),
    SaveRoom(Room, Option<String>), // id 0 creates a new room
    ReorderRoom {
        id: Id,
        target: Id,
        after: bool,
    },
    SaveServer {
        description: String,
        name: String,
        capacity: u16,
        #[serde(deserialize_with = "Option::deserialize")]
        password: Option<String>,
    },
    Delete(Id),
    Move(Id, Id),
    Kick(Id),
    Logout,
}
// Only the two client measurements go upstream. The server supplies the
// connection ID and online duration when forwarding a member's report.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Quality {
    pub ms: Option<u32>,
    pub loss_tenths: Option<u16>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Network {
    pub id: Id,
    pub quality: Quality,
    pub seconds: u64,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Event {
    Welcome(Id),
    PasswordChanged(Id), // editor only, never the password
    Snapshot(State),
    Delta(Change),
    Connections {
        seconds: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        watched: Option<Network>,
    },
    Notice(String),
    Error(String),
    Chat {
        from: Id,
        name: String,
        to: Target,
        text: String,
    },
    Bye(String),
}

// One ordered bidirectional stream carries length-prefixed control frames.
// Voice uses independent, unreliable QUIC datagrams.
pub async fn send<T: Serialize>(tx: &mut SendStream, value: &T) -> Result<()> {
    let bytes = serde_json::to_vec(value)?;
    send_bytes(tx, &bytes).await
}
pub async fn send_bytes(tx: &mut SendStream, bytes: &[u8]) -> Result<()> {
    tx.write_all(&(bytes.len() as u32).to_be_bytes()).await?;
    tx.write_all(bytes).await?;
    Ok(())
}
pub async fn recv<T: DeserializeOwned>(rx: &mut RecvStream, limit: usize) -> Result<T> {
    let mut header = [0; 4];
    rx.read_exact(&mut header).await?;
    let len = u32::from_be_bytes(header) as usize;
    ensure!(len > 0 && len <= limit, "无效消息长度");
    let mut data = vec![0; len];
    rx.read_exact(&mut data).await?;
    Ok(serde_json::from_slice(&data)?)
}
pub fn transport() -> quinn::TransportConfig {
    let mut cfg = quinn::TransportConfig::default();
    cfg.max_concurrent_bidi_streams(1u8.into())
        .max_concurrent_uni_streams(0u8.into())
        .max_idle_timeout(Some(Duration::from_secs(15).try_into().unwrap()))
        .keep_alive_interval(Some(Duration::from_secs(4)))
        .datagram_send_buffer_size(8192);
    cfg
}
pub fn fingerprint(cert: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(cert))
}
pub fn valid_label(s: &str, max: usize) -> bool {
    !s.is_empty() && s.trim() == s && s.chars().count() <= max && !s.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn member(id: Id) -> User {
        User {
            avatar: None,
            id,
            name: format!("User{id}"),
            identity: format!("{id:032x}"),
            room: WAITING,
            muted: false,
            deaf: false,
            admin: false,
            ip: None,
        }
    }

    #[test]
    fn label_rejects_empty_padding_and_controls() {
        assert!(valid_label("声 音", 3));
        assert!(!valid_label("声 音", 2));
        for name in ["", " ", " 声音", "声音\u{3000}", "声\n音"] {
            assert!(!valid_label(name, 10));
        }
    }

    #[test]
    fn connection_update_omits_local_quality() -> Result<()> {
        let frame = serde_json::to_value(Event::Connections {
            seconds: 9,
            watched: None,
        })?;
        assert_eq!(frame, json!({"Connections": {"seconds": 9}}));
        assert!(matches!(
            serde_json::from_value::<Event>(frame)?,
            Event::Connections {
                seconds: 9,
                watched: None
            }
        ));
        Ok(())
    }

    #[test]
    fn status_delta_size_and_isolation() -> Result<()> {
        let mut world = State {
            name: "Sonora".into(),
            capacity: 128,
            users: (1..=128).map(member).collect(),
            ..Default::default()
        };
        let payload = serde_json::to_vec(&Event::Delta(Change::Status {
            id: 64,
            muted: true,
            deaf: false,
        }))?;
        let Event::Delta(change) = serde_json::from_slice(&payload)? else {
            unreachable!()
        };
        world.apply(change)?;
        assert!(
            world
                .users
                .iter()
                .all(|u| u.muted == (u.id == 64) && !u.deaf)
        );
        let full = serde_json::to_vec(&Event::Snapshot(world))?;
        println!(
            "128 users, JSON bytes per recipient: snapshot={}, status={}",
            full.len(),
            payload.len()
        );
        assert!(payload.len() < 100 && payload.len() * 100 < full.len());
        Ok(())
    }

    #[test]
    fn deletion_delta_reparents_children_and_only_evicts_direct_members() -> Result<()> {
        let mut world = State::default();
        let room = |id, parent| Room {
            id,
            parent,
            name: id.to_string(),
            topic: String::new(),
            limit: 0,
            bitrate: 64,
            locked: false,
        };
        world.apply(Change::RoomSaved(room(1, None)))?;
        world.apply(Change::RoomSaved(room(2, Some(1))))?;
        for id in [1, 2] {
            world.apply(Change::Joined(member(id)))?;
            world.apply(Change::Moved {
                id,
                room: id,
                bitrate: 64,
            })?;
        }
        world.apply(Change::RoomDeleted(1))?;
        assert_eq!(world.room(2).unwrap().parent, None);
        assert_eq!(world.user(1).unwrap().room, WAITING);
        assert_eq!(world.user(2).unwrap().room, 2);
        assert!(world.apply(Change::Joined(member(2))).is_err());
        assert!(
            world
                .apply(Change::Moved {
                    id: 2,
                    room: 1,
                    bitrate: 64
                })
                .is_err()
        );
        world.apply(Change::Left(2))?;
        assert!(
            world
                .apply(Change::Renamed {
                    id: 2,
                    name: "gone".into()
                })
                .is_err()
        );
        Ok(())
    }

    #[test]
    fn room_requires_explicit_parent() {
        let mut room = json!({
            "id": 1, "parent": null, "name": "test", "topic": "",
            "limit": 0, "bitrate": DEFAULT_BITRATE, "locked": false
        });
        assert!(serde_json::from_value::<Room>(room.clone()).is_ok());
        room.as_object_mut().unwrap().remove("parent");
        assert!(serde_json::from_value::<Room>(room).is_err());
    }

    #[test]
    fn server_edit_requires_explicit_password_action() {
        let mut edit = json!({"SaveServer": {
            "name": "test", "description": "", "capacity": 128, "password": null
        }});
        assert!(serde_json::from_value::<Command>(edit.clone()).is_ok());
        edit["SaveServer"]
            .as_object_mut()
            .unwrap()
            .remove("password");
        assert!(serde_json::from_value::<Command>(edit).is_err());
    }
}
