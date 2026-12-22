pub(super) mod media;
use super::*;
use anyhow::{Context as _, Result, ensure};
use media::{Crop, Picture, Source};
use sonora::{
    avatar::{self, Request},
    fingerprint,
};
use std::{fs, path::PathBuf, sync::mpsc};
use tokio::sync::{mpsc::Sender, oneshot};

fn cache_dir() -> PathBuf {
    beside("cache").join("avatars")
}

async fn transfer(
    channel: Sender<net::Transfer>,
    request: Request,
    body: Vec<u8>,
) -> Result<Vec<u8>> {
    let (reply, rx) = oneshot::channel();
    channel
        .send(net::Transfer {
            request,
            body,
            reply,
        })
        .await
        .map_err(|_| anyhow::anyhow!("已断开连接"))?;
    rx.await.context("连接已关闭")?
}

async fn fetch(
    dir: PathBuf,
    hash: String,
    channel: Option<Sender<net::Transfer>>,
) -> Result<Picture> {
    ensure!(avatar::valid_hash(&hash), "无效头像指纹");
    let path = dir.join(format!("{hash}.avatar"));
    if let Ok(bytes) = fs::read(&path)
        && fingerprint(&bytes) == hash
        && let Ok((pic, _)) = media::decode(&bytes, false)
    {
        return Ok(pic);
    }
    let bytes = transfer(
        channel.context("无本地缓存")?,
        Request::Get(hash),
        Vec::new(),
    )
    .await?;
    let (pic, _) = media::decode(&bytes, false)?;
    let _ = avatar::write_blob(&path, &bytes);
    Ok(pic)
}

enum Loaded {
    Picture(String, bool, Result<Picture>),
    Source(u64, Result<Option<Source>>),
    Saved(u64, Result<()>),
    Cleared(Result<()>),
}

#[derive(Default)]
pub(super) struct Editor {
    pub source: Option<Source>,
    pub crop: Crop,
    pub drag: Option<Point<Pixels>>,
    pub deleting: bool,
    pub busy: bool,
}

pub(super) struct Avatars {
    pub images: HashMap<String, Picture>,
    pub editor: Editor,
    pub dirty: bool,
    pub cache_message: String,
    pub elapsed: Duration,
    pub tick: usize,
    started: Instant,
    paused: Option<Instant>,
    generation: u64,
    needed: HashMap<String, bool>,
    pending: HashSet<String>,
    tx: mpsc::Sender<Loaded>,
    rx: mpsc::Receiver<Loaded>,
}

impl Avatars {
    pub(super) fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            images: HashMap::new(),
            editor: Editor::default(),
            generation: 0,
            needed: HashMap::new(),
            pending: HashSet::new(),
            dirty: true,
            cache_message: String::new(),
            elapsed: Duration::ZERO,
            tick: 0,
            started: Instant::now(),
            paused: None,
            tx,
            rx,
        }
    }
    pub(super) fn close(&mut self, w: &mut Window) {
        self.generation = self.generation.wrapping_add(1);
        if let Some(source) = self.editor.source.take() {
            let _ = w.drop_image(source.preview.image);
        }
        self.editor = Editor::default();
    }
    pub(super) fn animate(&mut self, w: &Window) {
        if !self.images.values().any(Picture::animated)
            && !self
                .editor
                .source
                .as_ref()
                .is_some_and(|s| s.preview.animated())
        {
            self.paused = None;
            return;
        }
        if native::hidden(w) {
            self.paused.get_or_insert_with(Instant::now);
        } else {
            if let Some(since) = self.paused.take() {
                self.started += since.elapsed();
            }
            self.elapsed = self.started.elapsed();
            self.tick = self.tick.wrapping_add(1);
            w.request_animation_frame();
        }
    }
    pub(super) fn adjust(&mut self, factor: f32, dx: f32, dy: f32) {
        let editor = &mut self.editor;
        if let Some(source) = &editor.source
            && !editor.busy
        {
            editor.crop.adjust(source.size, factor, dx, dy);
        }
    }
}

impl Client {
    fn refresh_avatars(&mut self, w: &mut Window, cx: &mut Ctx) {
        if self.id != 0
            && let Some(b) = self
                .prefs
                .bookmarks
                .iter_mut()
                .find(|b| b.address == self.prefs.address)
            && b.avatar != self.world.avatar
        {
            b.avatar = self.world.avatar.clone();
            self.persist();
        }
        let a = &mut self.avatars;
        a.dirty = false;
        a.needed.clear();
        for hash in self
            .prefs
            .bookmarks
            .iter()
            .filter_map(|b| b.avatar.as_ref())
        {
            a.needed.insert(hash.clone(), false);
        }
        for hash in self
            .world
            .avatar
            .iter()
            .chain(self.world.users.iter().filter_map(|u| u.avatar.as_ref()))
        {
            a.needed.insert(hash.clone(), true);
        }
        a.images.retain(|hash, img| {
            if a.needed.contains_key(hash) {
                return true;
            }
            let _ = w.drop_image(img.image.clone());
            if let Some(tree) = &img.tree {
                let _ = w.drop_image(tree.clone());
            }
            false
        });
        for (hash, &online) in &a.needed {
            if a.images.contains_key(hash) || !a.pending.insert(hash.clone()) {
                continue;
            }
            let channel = self
                .link
                .as_ref()
                .filter(|_| online)
                .map(|l| l.transfers.clone());
            let hash = hash.clone();
            let tx = a.tx.clone();
            cx.background_executor()
                .spawn(async move {
                    let result = fetch(cache_dir(), hash.clone(), channel).await;
                    let _ = tx.send(Loaded::Picture(hash, online, result));
                })
                .detach();
        }
    }
    pub(super) fn poll_avatars(&mut self, w: &mut Window, cx: &mut Ctx) {
        if self.avatars.dirty {
            self.refresh_avatars(w, cx);
        }
        if self.avatars.paused.is_some() && !native::hidden(w) {
            cx.notify();
        }
        if let Some(Panel::Avatar(id)) = self.panel
            && id != 0
            && self.world.user(id).is_none()
        {
            self.close_panel(w);
            cx.notify();
        }
        while let Ok(message) = self.avatars.rx.try_recv() {
            let a = &mut self.avatars;
            match message {
                Loaded::Picture(hash, online, result) => {
                    a.pending.remove(&hash);
                    if let Some(&needed_online) = a.needed.get(&hash) {
                        match result {
                            Ok(pic) => {
                                a.images.insert(hash, pic);
                            }
                            Err(_) if !online && needed_online => a.dirty = true,
                            Err(_) => {}
                        }
                    }
                }
                Loaded::Source(token, result) if token == a.generation => {
                    a.editor.busy = false;
                    match result {
                        Ok(Some(source)) => {
                            if let Some(old) = a.editor.source.replace(source) {
                                let _ = w.drop_image(old.preview.image);
                            }
                            a.editor.crop = Crop::default();
                        }
                        Ok(None) => {}
                        Err(e) => self.validation = format!("读取图片失败 · {e}"),
                    }
                }
                Loaded::Saved(token, result) if token == a.generation => {
                    a.editor.busy = false;
                    if let Err(error) = result {
                        self.validation = error.to_string();
                    } else {
                        self.close_panel(w);
                    }
                }
                Loaded::Cleared(result) => {
                    a.cache_message = match result {
                        Ok(()) => "已清理本地缓存".into(),
                        Err(e) => format!("清理失败 · {e}"),
                    }
                }
                _ => continue,
            }
            cx.notify();
        }
    }

    pub(super) fn choose_avatar(&mut self, cx: &mut Ctx) {
        if self.avatars.editor.busy {
            return;
        }
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(crate::i18n::tr("选择头像").into()),
        });
        self.validation.clear();
        self.avatars.editor.busy = true;
        let tx = self.avatars.tx.clone();
        let token = self.avatars.generation;
        cx.background_executor()
            .spawn(async move {
                let result = async {
                    let paths = picker.await.context("文件选择已取消")??;
                    paths
                        .and_then(|mut list| list.pop())
                        .map(|path| media::open(&path))
                        .transpose()
                }
                .await;
                let _ = tx.send(Loaded::Source(token, result));
            })
            .detach();
    }

    pub(super) fn save_avatar(&mut self, id: Id, cx: &mut Ctx) {
        let Some(link) = &self.link else { return };
        let a = &mut self.avatars;
        if a.editor.busy {
            return;
        }
        let source = a
            .editor
            .source
            .as_ref()
            .map(|s| (s.bytes.clone(), s.size, s.preview.animated()));
        if source.is_none() && !a.editor.deleting {
            return;
        }
        let crop = a.editor.crop;
        let channel = link.transfers.clone();
        let tx = a.tx.clone();
        let token = a.generation;
        self.validation.clear();
        a.editor.busy = true;
        cx.background_executor()
            .spawn(async move {
                let result = async {
                    let (action, bytes) = if let Some((data, size, animated)) = source {
                        (
                            Request::Put(id),
                            media::export(&data, crop, size, animated, id != avatar::SERVER)?,
                        )
                    } else {
                        (Request::Remove(id), Vec::new())
                    };
                    transfer(channel, action, bytes).await?;
                    Ok(())
                }
                .await;
                let _ = tx.send(Loaded::Saved(token, result));
            })
            .detach();
    }

    pub(super) fn clear_avatar_cache(&mut self, cx: &mut Ctx) {
        let tx = self.avatars.tx.clone();
        self.avatars.cache_message = "清理中…".into();
        cx.background_executor()
            .spawn(async move {
                let result = (|| -> Result<()> {
                    let dir = cache_dir();
                    if dir.try_exists()? {
                        for entry in fs::read_dir(dir)? {
                            let path = entry?.path();
                            if path.extension().is_some_and(|e| e == "avatar")
                                && path
                                    .file_stem()
                                    .and_then(|s| s.to_str())
                                    .is_some_and(avatar::valid_hash)
                            {
                                fs::remove_file(path)?;
                            }
                        }
                    }
                    Ok(())
                })();
                let _ = tx.send(Loaded::Cleared(result));
            })
            .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cached_avatar_is_verified_and_redownloaded_only_if_needed() -> Result<()> {
        let dir = beside(&format!("cache-test-{}", rand::random::<u64>()));
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(24, 24).write_to(&mut bytes, image::ImageFormat::Png)?;
        let data = bytes.into_inner();
        let hash = fingerprint(&data);
        let file = dir.join(format!("{hash}.avatar"));
        avatar::write_blob(&file, b"corrupt")?;
        assert!(fetch(dir.clone(), hash.clone(), None).await.is_err());
        let (tx, mut rx) = tokio::sync::mpsc::channel::<net::Transfer>(1);
        let expected = hash.clone();
        tokio::spawn(async move {
            let item = rx.recv().await.unwrap();
            assert!(matches!(item.request,Request::Get(h) if h==expected));
            item.reply.send(Ok(data)).unwrap();
        });
        fetch(dir.clone(), hash.clone(), Some(tx)).await?;
        let restored = fetch(dir.clone(), hash, None).await?;
        assert_eq!(restored.image.frame_count(), 1);
        assert!(fetch(dir.clone(), "../invalid".into(), None).await.is_err());
        fs::remove_file(file)?;
        fs::remove_dir(dir)?;
        Ok(())
    }
}
