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

async fn upload(
    dir: PathBuf,
    channel: Sender<net::Transfer>,
    id: Id,
    bytes: Vec<u8>,
    tx: &mpsc::Sender<Loaded>,
    token: u64,
) -> Result<()> {
    let hash = fingerprint(&bytes);
    let path = dir.join(format!("{hash}.avatar"));
    // The control stream can announce the hash before the upload is acknowledged.
    let _ = tx.send(Loaded::Uploading(token, hash));
    let bytes = transfer(channel, Request::Put(id), bytes).await?;
    // A failed cache write is harmless: fetch will still request the verified blob.
    let _ = avatar::write_blob(&path, &bytes);
    Ok(())
}

enum Loaded {
    Picture(String, bool, Result<Picture>),
    Source(u64, Result<Option<Source>>),
    Uploading(u64, String),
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
    has_animation: bool,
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
    uploading: HashMap<u64, String>,
    tx: mpsc::Sender<Loaded>,
    rx: mpsc::Receiver<Loaded>,
}

impl Avatars {
    pub(super) fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            images: HashMap::new(),
            has_animation: false,
            editor: Editor::default(),
            generation: 0,
            needed: HashMap::new(),
            pending: HashSet::new(),
            uploading: HashMap::new(),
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
    pub(super) fn affected_by(state: &State, change: &Change) -> bool {
        match change {
            // A repeated hash can announce a repaired blob.
            Change::Avatar { .. } => true,
            Change::Joined(user) => user.avatar.is_some(),
            Change::Left(id) => state.user(*id).is_some_and(|u| u.avatar.is_some()),
            _ => false,
        }
    }
    pub(super) fn bookmark_only(&self, mark: &Bookmark) -> bool {
        mark.avatar
            .as_ref()
            .is_some_and(|hash| self.needed.get(hash) == Some(&false))
    }
    fn needs_fetch(&self, hash: &str) -> bool {
        !self.images.contains_key(hash)
            && !self.uploading.values().any(|key| key == hash)
            && !self.pending.contains(hash)
    }

    fn finish_picture(&mut self, hash: String, online: bool, result: Result<Picture>) -> bool {
        if !self.pending.remove(&hash) {
            return false;
        }
        let Some(&needed_online) = self.needed.get(&hash) else {
            return false;
        };
        let Ok(pic) = result else {
            // A cache-only lookup can finish after the server becomes available.
            self.dirty |= !online && needed_online;
            return false;
        };
        self.has_animation |= pic.animated();
        self.images.insert(hash, pic);
        true
    }

    fn retain_needed(&mut self, mut discard: impl FnMut(&Picture)) {
        self.has_animation = false;
        self.images.retain(|hash, img| {
            if self.needed.contains_key(hash) {
                self.has_animation |= img.animated();
                true
            } else {
                discard(img);
                false
            }
        });
    }

    pub(super) fn close(&mut self, w: &mut Window) {
        self.generation = self.generation.wrapping_add(1);
        if let Some(source) = self.editor.source.take() {
            let _ = w.drop_image(source.preview.image);
        }
        self.editor = Editor::default();
    }
    pub(super) fn animate(&mut self, w: &Window) {
        if !self.has_animation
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
    fn refresh_avatar_index(&mut self, w: &mut Window) {
        let a = &mut self.avatars;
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
        a.retain_needed(|img| {
            let _ = w.drop_image(img.image.clone());
            if let Some(tree) = &img.tree {
                let _ = w.drop_image(tree.clone());
            }
        });
    }
    fn fetch_avatars(&mut self, cx: &mut Ctx) {
        let a = &mut self.avatars;
        for (hash, &online) in &a.needed {
            if !a.needs_fetch(hash) {
                continue;
            }
            a.pending.insert(hash.clone());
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
    pub(super) fn poll_avatars(&mut self, w: &mut Window, cx: &mut Ctx) -> bool {
        // Resolve changes from the previous event batch before accepting late pictures.
        if self.avatars.dirty {
            self.refresh_avatar_index(w);
        }
        let mut changed = self.avatars.paused.is_some() && !self.window_hidden;
        while let Ok(message) = self.avatars.rx.try_recv() {
            let a = &mut self.avatars;
            match message {
                Loaded::Picture(hash, online, result) => {
                    if !a.finish_picture(hash, online, result) {
                        continue;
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
                Loaded::Uploading(token, hash) => {
                    a.uploading.insert(token, hash);
                    continue;
                }
                Loaded::Saved(token, result) => {
                    a.dirty |= a.uploading.remove(&token).is_some();
                    if token != a.generation {
                        continue;
                    }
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
            changed = true;
        }
        if std::mem::take(&mut self.avatars.dirty) {
            self.fetch_avatars(cx);
        }
        changed
    }

    pub(super) fn choose_avatar(&mut self, cx: &mut Ctx) {
        if self.avatars.editor.busy {
            return;
        }
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("选择头像").into()),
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
                    if let Some((data, size, animated)) = source {
                        let bytes =
                            media::export(&data, crop, size, animated, id != avatar::SERVER)?;
                        upload(cache_dir(), channel, id, bytes, &tx, token).await?;
                    } else {
                        transfer(channel, Request::Remove(id), Vec::new()).await?;
                    }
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
    use super::{
        Avatars, Loaded, Preferences, Request, Result, avatar, beside, fetch, fingerprint, fs, net,
        upload,
    };

    fn picture(frames: usize) -> Result<super::Picture> {
        let mut bytes = Vec::new();
        {
            let mut gif = image::codecs::gif::GifEncoder::new(&mut bytes);
            for _ in 0..frames {
                gif.encode_frame(image::Frame::new(image::RgbaImage::new(8, 8)))?;
            }
        }
        Ok(super::media::decode(&bytes, false)?.0)
    }

    #[test]
    fn animation_tracks_loaded_and_evicted_pictures() {
        let mut a = Avatars::new();
        for (key, frames) in [("still", 1), ("gif", 2)] {
            a.needed.insert(key.into(), true);
            a.pending.insert(key.into());
            assert!(a.finish_picture(key.into(), true, picture(frames)));
            assert_eq!(a.has_animation, frames > 1);
        }
        a.retain_needed(|_| panic!("both pictures are still needed"));
        assert!(a.has_animation);
        a.needed.remove("gif");
        a.retain_needed(|p| assert!(p.animated()));
        assert!(!a.has_animation);
        assert_eq!(a.images.len(), 1);
    }

    #[test]
    fn stale_and_failed_pictures_skip_repaint_but_allow_online_retry() {
        let mut a = Avatars::new();
        a.dirty = false;
        a.pending.insert("gone".into());
        assert!(!a.finish_picture("gone".into(), true, picture(2)));
        assert!(!a.has_animation && a.images.is_empty());
        a.needed.insert("online".into(), true);
        for online in [false, true] {
            a.pending.insert("online".into());
            assert!(!a.finish_picture("online".into(), online, Err(anyhow::anyhow!("missing"))));
            assert!(a.pending.is_empty());
            assert_eq!(std::mem::take(&mut a.dirty), !online);
        }
        assert!(a.needs_fetch("online"));
    }

    #[test]
    fn online_avatar_does_not_depend_on_bookmark() {
        let mut avatars = Avatars::new();
        let mut prefs = Preferences::default();
        prefs
            .save_bookmark(None, "Test".into(), "example.com", None, false, None)
            .unwrap();
        let mark = &mut prefs.bookmarks[0];
        assert!(!avatars.bookmark_only(mark));
        let hash = "b".repeat(64);
        mark.avatar = Some(hash.clone());
        avatars.needed.insert(hash.clone(), false);
        assert!(avatars.bookmark_only(mark));
        avatars.needed.insert(hash, true);
        assert!(!avatars.bookmark_only(mark));
    }

    #[tokio::test]
    async fn upload_racing_server_notification_uses_cached_pixels() -> Result<()> {
        let dir = beside(&format!("upload-test-{}", rand::random::<u64>()));
        let mut file = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(24, 24).write_to(&mut file, image::ImageFormat::Png)?;
        let bytes = file.into_inner();
        let hash = fingerprint(&bytes);
        let mut avatars = Avatars::new();
        let (channel, mut rx) = tokio::sync::mpsc::channel::<net::Transfer>(1);
        let events = avatars.tx.clone();
        let (result, ()) = tokio::join!(
            upload(dir.clone(), channel.clone(), 7, bytes, &events, 1),
            async {
                let transfer = rx.recv().await.unwrap();
                assert!(matches!(transfer.request, Request::Put(7)));
                let Loaded::Uploading(token, key) = avatars.rx.try_recv().unwrap() else {
                    panic!()
                };
                avatars.uploading.insert(token, key);
                assert!(!avatars.needs_fetch(&hash));
                let _ = transfer.reply.send(Ok(transfer.body));
            }
        );
        result?;
        avatars.uploading.remove(&1);
        assert!(avatars.needs_fetch(&hash));
        drop(rx);
        let pic = fetch(dir.clone(), hash.clone(), Some(channel)).await?;
        assert_eq!(pic.image.frame_count(), 1);
        fs::remove_file(dir.join(format!("{hash}.avatar")))?;
        fs::remove_dir(dir)?;
        Ok(())
    }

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
