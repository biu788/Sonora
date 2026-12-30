use super::*;
use limits::Bucket;
use sonora::avatar::{self, Request};
use std::fs;

#[derive(Clone)]
pub(super) struct Store {
    dir: PathBuf,
    hashes: Arc<BTreeMap<String, String>>,
    writes: EditGate,
}

impl Store {
    pub(super) fn open(dir: PathBuf) -> Result<Self> {
        let index = dir.join("index.json");
        let hashes: BTreeMap<String, String> = if index.try_exists()? {
            load(&index)?
        } else {
            BTreeMap::new()
        };
        ensure!(
            hashes.values().all(|hash| avatar::valid_hash(hash)),
            "头像索引损坏"
        );
        Ok(Self {
            dir,
            hashes: Arc::new(hashes),
            writes: EditGate::default(),
        })
    }

    pub(super) fn hash(&self, key: &str) -> Option<String> {
        self.hashes.get(key).cloned()
    }

    fn blob(&self, hash: &str) -> PathBuf {
        self.dir.join(format!("{hash}.avatar"))
    }
}

fn owner(h: &Hub, caller: Id, id: Id, remove: bool) -> Result<String> {
    let me = &h.peers.get(&caller).context("未连接")?.user;
    if id == avatar::SERVER {
        ensure!(me.admin, "仅管理员可编辑服务器头像");
        return Ok("server".to_owned());
    }
    ensure!(id == caller || (remove && me.admin), "没有权限修改此头像");
    Ok(h.peers
        .get(&id)
        .context("成员已离线")?
        .user
        .identity
        .clone())
}

async fn change(hub: Shared, caller: Id, id: Id, data: Option<Vec<u8>>) -> Result<()> {
    let gate = hub.lock().unwrap().avatars.writes.clone();
    let permit = gate.lock_owned().await;
    tokio::task::spawn_blocking(move || -> Result<()> {
        let _permit = permit;
        // Share the index while checking the upload. Copy only for an actual edit,
        // outside the hub lock, with the write permit held through commit.
        let (mut store, key) = {
            let h = hub.lock().unwrap();
            (h.avatars.clone(), owner(&h, caller, id, data.is_none())?)
        };
        let old = store.hash(&key);
        let hash = if let Some(data) = data {
            let hash = fingerprint(&data);
            let path = store.blob(&hash);
            // A matching index alone cannot rule out a missing or damaged file.
            let intact = fs::metadata(&path)
                .is_ok_and(|m| m.is_file() && m.len() == data.len() as u64)
                && fs::read(&path).is_ok_and(|bytes| bytes == data);
            if old.as_ref() == Some(&hash) && intact {
                return Ok(());
            }
            avatar::validate(&data).context("无效的头像文件")?;
            if !intact {
                avatar::write_blob(&path, &data).context("保存头像失败")?;
            }
            Some(hash)
        } else {
            if old.is_none() {
                return Ok(());
            }
            None
        };
        if old != hash {
            let hashes = Arc::make_mut(&mut store.hashes);
            if let Some(value) = &hash {
                hashes.insert(key.clone(), value.clone());
            } else {
                hashes.remove(&key);
            }
            if let Err(error) = save(&store.dir.join("index.json"), hashes) {
                if let Some(hash) = &hash
                    && !hub
                        .lock()
                        .unwrap()
                        .avatars
                        .hashes
                        .values()
                        .any(|h| h == hash)
                {
                    let _ = fs::remove_file(store.blob(hash));
                }
                return Err(error.context("保存头像索引失败"));
            }
        }
        let unused = old
            .filter(|old| !store.hashes.values().any(|h| h == old))
            .map(|h| store.blob(&h));
        {
            let mut h = hub.lock().unwrap();
            h.avatars = store;
            let ids = if id == avatar::SERVER {
                vec![avatar::SERVER]
            } else {
                h.peers
                    .values_mut()
                    .filter(|p| p.user.identity == key)
                    .map(|p| {
                        p.user.avatar.clone_from(&hash);
                        p.user.id
                    })
                    .collect()
            };
            for id in ids {
                h.broadcast(Event::Delta(Change::Avatar {
                    id,
                    hash: hash.clone(),
                }));
            }
        }
        if let Some(path) = unused {
            let _ = fs::remove_file(path);
        }
        Ok(())
    })
    .await?
}

async fn handle(
    hub: &Shared,
    id: Id,
    rx: &mut quinn::RecvStream,
    writes: &mut Bucket,
) -> Result<Vec<u8>> {
    let request: Request = recv(rx, 512).await?;
    match request {
        Request::Get(hash) => {
            let path = {
                let h = hub.lock().unwrap();
                ensure!(h.peers.contains_key(&id), "未连接");
                ensure!(
                    avatar::valid_hash(&hash)
                        && (h.avatars.hashes.get("server") == Some(&hash)
                            || h.peers
                                .values()
                                .any(|p| p.user.avatar.as_ref() == Some(&hash))),
                    "头像已更换"
                );
                h.avatars.blob(&hash)
            };
            tokio::task::spawn_blocking(move || fs::read(path))
                .await?
                .context("头像暂不可用")
        }
        Request::Put(target) | Request::Remove(target) => {
            ensure!(writes.take(Instant::now()), "修改过于频繁，请稍后再试");
            let remove = matches!(request, Request::Remove(_));
            owner(&hub.lock().unwrap(), id, target, remove)?;
            let data = if remove {
                None
            } else {
                Some(
                    rx.read_to_end(avatar::MAX_BYTES)
                        .await
                        .context("头像超过 5 MB 或传输中断")?,
                )
            };
            change(hub.clone(), id, target, data).await?;
            Ok(Vec::new())
        }
    }
}

pub(super) async fn serve(conn: &Connection, hub: &Shared, id: Id) -> Option<&'static str> {
    let mut writes = Bucket::new(3, 1, Instant::now());
    let mut requests = Bucket::new(300, 32, Instant::now());
    while let Ok((mut tx, mut rx)) = conn.accept_bi().await {
        if !requests.take(Instant::now()) {
            return Some("头像请求频率超限");
        }
        let _ = tx.set_priority(-10);
        let _ = timeout(Duration::from_secs(55), async {
            let result = handle(hub, id, &mut rx, &mut writes).await;
            let status = result.as_ref().map(|_| ()).map_err(ToString::to_string);
            send(&mut tx, &status).await?;
            if let Ok(bytes) = result {
                tx.write_all(&bytes).await?;
            }
            tx.finish()?;
            Ok::<(), anyhow::Error>(())
        })
        .await;
    }
    None
}
