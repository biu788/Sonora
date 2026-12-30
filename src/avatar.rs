use super::*;
use image::{AnimationDecoder, ImageDecoder, ImageFormat};
use std::io::Cursor;

pub const MAX_BYTES: usize = 5 * 1024 * 1024;
pub const SIDE: u32 = 256;
pub const SERVER: Id = 0;

#[derive(Debug, Serialize, Deserialize)]
pub enum Request {
    Get(String),
    Put(Id),
    Remove(Id),
}

pub fn valid_hash(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit())
}

// Only the two formats produced by the cropper travel over the network.
// Check the canvas before allocating pixels and validate GIF frames one at a time.
pub fn validate(data: &[u8]) -> Result<()> {
    ensure!(
        !data.is_empty() && data.len() <= MAX_BYTES,
        "头像大小应在 5 MB 以内"
    );
    match image::guess_format(data)? {
        ImageFormat::Gif => {
            let decoder = image::codecs::gif::GifDecoder::new(Cursor::new(data))?;
            ensure!(
                valid_dimensions(decoder.dimensions()),
                "请使用裁剪后的方形头像"
            );
            let mut frames = decoder.into_frames();
            frames.next().context("空白 GIF")??;
            for frame in frames {
                frame?;
            }
        }
        ImageFormat::Png => {
            let decoder = image::codecs::png::PngDecoder::new(Cursor::new(data))?;
            ensure!(
                valid_dimensions(decoder.dimensions()),
                "请使用裁剪后的方形头像"
            );
            ensure!(!decoder.is_apng()?, "动态头像请使用 GIF");
            let mut pixels = vec![0; decoder.total_bytes() as usize];
            decoder.read_image(&mut pixels)?;
        }
        _ => anyhow::bail!("无效的头像格式"),
    }
    Ok(())
}

pub fn valid_dimensions((width, height): (u32, u32)) -> bool {
    width == height && (1..=SIDE).contains(&width)
}

pub fn write_blob(path: &Path, data: &[u8]) -> Result<()> {
    fs::create_dir_all(path.parent().context("无效路径")?)?;
    let tmp = path.with_extension(format!("{}.tmp", rand::random::<u64>()));
    let result = fs::write(&tmp, data).and_then(|_| fs::rename(&tmp, path));
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    Ok(result?)
}

// A separate, low-priority bidirectional stream per operation. The body ends
// at FIN so image data never needs JSON encoding or a control queue slot.
pub async fn transfer(conn: &quinn::Connection, request: Request, data: &[u8]) -> Result<Vec<u8>> {
    let job = async {
        let (mut tx, mut rx) = conn.open_bi().await?;
        tx.set_priority(-10)?;
        send(&mut tx, &request).await?;
        tx.write_all(data).await?;
        tx.finish()?;
        let status: std::result::Result<(), String> = recv(&mut rx, 2048).await?;
        status.map_err(anyhow::Error::msg)?;
        let bytes = rx.read_to_end(MAX_BYTES).await?;
        if let Request::Get(hash) = request {
            ensure!(fingerprint(&bytes) == hash, "头像校验失败");
        }
        Ok(bytes)
    };
    tokio::time::timeout(Duration::from_secs(60), job)
        .await
        .context("头像传输超时")?
}
