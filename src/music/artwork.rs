//! Decode a cover once. Keep small, ready-to-draw records for recent tracks.
use super::{album_color, lyric_finder, smtc::Snapshot};
use gpui_kit::{Image, ImageFormat, RenderImage};
use image::Frame;
use std::{
    collections::VecDeque,
    sync::{Arc, LazyLock},
    time::Duration,
};

/// The shared artwork client. Building it can fail (a missing TLS backend, for
/// instance); artwork then simply never loads, which is better than taking the
/// window down over a cover image.
static HTTP: LazyLock<Option<reqwest::Client>> = LazyLock::new(|| match reqwest::Client::builder()
    .user_agent("Mozilla/5.0 CAPS")
    .timeout(Duration::from_secs(15))
    .build()
{
    Ok(client) => Some(client),
    Err(err) => {
        log::error!("artwork: could not build the HTTP client: {err}");
        None
    }
});
static DOWNLOADS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(6);

// A visible record never waits behind the queue's thumbnail downloads.
const FALLBACK_DELAY: Duration = Duration::from_millis(100);
const RECENT_RECORDS: usize = 24;
const SIDE: u32 = 120;

#[derive(Clone, PartialEq, Eq)]
pub enum CoverKey {
    Local(String),
    System {
        source: String,
        title: String,
        artist: String,
        album: String,
        duration: Option<u64>,
    },
}

impl CoverKey {
    pub fn system(track: &Snapshot) -> Self {
        Self::System {
            source: track.source.clone(),
            title: track.title.clone(),
            artist: track.artist.clone(),
            album: track.album.clone(),
            duration: track.duration,
        }
    }
}

#[derive(Default)]
pub struct RecordCache(VecDeque<(CoverKey, Arc<Record>)>);

impl RecordCache {
    pub fn get(&mut self, key: &CoverKey) -> Option<Arc<Record>> {
        let index = self.0.iter().position(|(k, _)| k == key)?;
        let entry = self.0.remove(index)?;
        let record = entry.1.clone();
        self.0.push_front(entry);
        Some(record)
    }

    pub fn insert(&mut self, key: CoverKey, record: Arc<Record>) {
        self.0.retain(|(k, _)| *k != key);
        self.0.push_front((key, record));
        self.0.truncate(RECENT_RECORDS);
    }
}

pub async fn load_system(track: Snapshot, cached: Option<Arc<Record>>) -> Option<Arc<Record>> {
    if let Some(bytes) = track.cover {
        let native = tokio::task::spawn_blocking(move || {
            use std::hash::{DefaultHasher, Hash, Hasher};
            let mut hash = DefaultHasher::new();
            bytes.hash(&mut hash);
            let fingerprint = hash.finish();
            if let Some(record) = cached.as_ref()
                && record.fingerprint == Some(fingerprint)
            {
                return cached;
            }
            Record::decode(&bytes, Some((&track.source, fingerprint))).or(cached)
        })
        .await
        .ok()
        .flatten();
        if native.is_some() {
            return native;
        }
    } else {
        if cached.is_some() {
            return cached;
        }
        // Most players publish their thumbnail just after the title.
        tokio::time::sleep(FALLBACK_DELAY).await;
    }
    let url =
        lyric_finder::find_cover_url(&track.title, &track.artist, &track.album, track.duration)
            .await?;
    load_record(url, None).await
}

pub async fn load_record(url: String, cached: Option<Arc<Image>>) -> Option<Arc<Record>> {
    if let Some(thumb) = cached {
        return tokio::task::spawn_blocking(move || Record::decode(thumb.bytes(), None))
            .await
            .ok()?;
    }
    let bytes = read_bytes(&url).await?;
    tokio::task::spawn_blocking(move || Record::decode(&bytes, None))
        .await
        .ok()?
}

// List rows still share the compact thumbnail format used by GPUI's img().
pub async fn load(url: &str) -> Option<Arc<Image>> {
    let _permit = DOWNLOADS.acquire().await.ok()?;
    let bytes = read_bytes(url).await?;
    tokio::task::spawn_blocking(move || {
        let image = image::load_from_memory(&bytes).ok()?.thumbnail(180, 180);
        let mut png = std::io::Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png).ok()?;
        Some(Arc::new(Image::from_bytes(
            ImageFormat::Png,
            png.into_inner(),
        )))
    })
    .await
    .ok()?
}

async fn read_bytes(url: &str) -> Option<Vec<u8>> {
    if url.is_empty() {
        return None;
    }
    let bytes = if let Some(path) = url.strip_prefix("file:///") {
        let decoded = urlencoding::decode(path).ok()?;
        // Local metadata paths are already filesystem paths, including Windows
        // extended-length paths. Only file:// URI escaping needs decoding.
        tokio::fs::read(decoded.as_ref()).await.ok()?
    } else if std::path::Path::new(url).is_file() {
        tokio::fs::read(url).await.ok()?
    } else {
        let url = if url.starts_with("//") {
            format!("https:{url}")
        } else {
            url.into()
        };
        let mut response = HTTP
            .as_ref()?
            .get(url)
            .send()
            .await
            .ok()?
            .error_for_status()
            .ok()?;
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.ok()? {
            if bytes.len() + chunk.len() > 12 * 1024 * 1024 {
                return None;
            }
            bytes.extend_from_slice(&chunk);
        }
        bytes
    };
    Some(bytes)
}

/// Spotify's Windows thumbnail can contain a centred album square above a
/// separate wordmark. Infer its bounds from the transparent gutters so the
/// same layout works at different resolutions. Plain covers stay untouched.
fn spotify_album_bounds(source: &str, image: &image::DynamicImage) -> Option<(u32, u32, u32)> {
    let app = source.rsplit(['/', '\\']).next()?.to_ascii_lowercase();
    if !matches!(app.as_str(), "spotify.exe" | "spotify")
        && !app.starts_with("spotifyab.spotifymusic_")
    {
        return None;
    }
    let rgba = image.as_rgba8()?;
    let (w, h) = rgba.dimensions();
    if w < 32 || w != h {
        return None;
    }
    let visible = |x: u32, y: u32| rgba[(x, y)].0[3] != 0;
    let left = (0..w).find(|&x| visible(x, h / 3))?;
    let right = (0..w).rfind(|&x| visible(x, h / 3))? + 1;
    let side = right - left;
    if left.abs_diff(w - right) > 2 || side < w * 2 / 3 || side > w * 9 / 10 {
        return None;
    }
    let top = (0..h / 8).find(|&y| visible(w / 2, y))?;
    let bottom = top + side;
    // Require a clean gap followed by separate content. A dark or white
    // strip painted into an ordinary album cover is not a separator.
    if bottom >= h
        || !(left..right).any(|x| visible(x, bottom - 1))
        || (0..w).any(|x| visible(x, bottom))
        || !(bottom + 1..h).any(|y| (left..right).any(|x| visible(x, y)))
    {
        return None;
    }
    Some((left, top, side))
}

/// Keep the upright bitmap ready to paint for the lifetime of the cover.
pub struct Record {
    pub image: Arc<RenderImage>,
    pub colors: Option<(u32, u32)>,
    fingerprint: Option<u64>,
}

impl Record {
    fn decode(bytes: &[u8], native: Option<(&str, u64)>) -> Option<Arc<Self>> {
        let image = image::load_from_memory(bytes).ok()?;
        let side = image.width().min(image.height());
        let square = if let Some((left, top, side)) =
            native.and_then(|(source, _)| spotify_album_bounds(source, &image))
        {
            image.crop_imm(left, top, side, side)
        } else if image.width() == image.height() {
            image
        } else {
            image.crop_imm(
                (image.width() - side) / 2,
                (image.height() - side) / 2,
                side,
                side,
            )
        };
        let mut square = square.thumbnail_exact(SIDE, SIDE).into_rgba8();
        let colors = album_color::extract_colors(&square);
        // GPUI paints BGRA. Convert once on the decoding worker.
        for pixel in square.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        Some(Arc::new(Self {
            image: Arc::new(RenderImage::new([Frame::new(square)])),
            colors,
            fingerprint: native.map(|(_, fingerprint)| fingerprint),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn sample() -> Arc<Vec<u8>> {
        let mut bitmap = RgbaImage::from_pixel(SIDE, SIDE, Rgba([10, 70, 90, 255]));
        bitmap[(59, 0)] = Rgba([220, 20, 10, 255]);
        let mut png = std::io::Cursor::new(Vec::new());
        bitmap.write_to(&mut png, image::ImageFormat::Png).unwrap();
        Arc::new(png.into_inner())
    }

    #[tokio::test]
    async fn session_thumbnail_is_reused_and_a_damaged_update_preserves_it() {
        let mut track = Snapshot::test_track("", Some(5.));
        track.cover = Some(sample());
        let record = load_system(track.clone(), None).await.unwrap();
        let replay = load_system(track.clone(), Some(record.clone()))
            .await
            .unwrap();
        assert!(Arc::ptr_eq(&record, &replay));
        track.cover = Some(Arc::new(vec![0, 1, 2]));
        let recovered = load_system(track, Some(record.clone())).await.unwrap();
        assert!(Arc::ptr_eq(&record, &recovered));
    }

    #[test]
    fn record_cache_is_bounded_and_reuses_recent_tracks() {
        let record = Record::decode(&sample(), None).unwrap();
        let mut cache = RecordCache::default();
        for n in 0..RECENT_RECORDS {
            cache.insert(CoverKey::Local(n.to_string()), record.clone());
        }
        let first = CoverKey::Local("0".into());
        assert!(cache.get(&first).is_some());
        cache.insert(CoverKey::Local("new".into()), record);
        assert!(cache.get(&CoverKey::Local("1".into())).is_none());
        assert!(cache.get(&first).is_some());
        assert_eq!(cache.0.len(), RECENT_RECORDS);
    }

    #[test]
    fn spotify_uses_the_whole_album_square_without_the_footer() {
        for (size, side, top) in [(300, 234, 0), (150, 116, 2)] {
            let mut canvas = RgbaImage::new(size, size);
            let left = (size - side) / 2;
            for y in top..top + side {
                for x in left..left + side {
                    canvas[(x, y)] = Rgba([10, 70, 90, 255]);
                }
            }
            for y in top + side + 5..size {
                for x in size / 4..3 * size / 4 {
                    canvas[(x, y)] = Rgba([255, 255, 255, 255]);
                }
            }
            let image = image::DynamicImage::ImageRgba8(canvas);
            for source in [
                "Spotify.exe",
                "SPOTIFY",
                "SpotifyAB.SpotifyMusic_test!Spotify",
            ] {
                assert_eq!(
                    spotify_album_bounds(source, &image),
                    Some((left, top, side))
                );
            }
            assert_eq!(spotify_album_bounds("Other.exe", &image), None);
            let mut png = std::io::Cursor::new(Vec::new());
            image.write_to(&mut png, image::ImageFormat::Png).unwrap();
            let record = Record::decode(png.get_ref(), Some(("Spotify.exe", 42))).unwrap();
            let frame = record.image.as_bytes(0).unwrap();
            // Compare against the same scaling of the unbranded album. Small
            // covers can round a channel down by one when upsampled.
            let album = image.crop_imm(left, top, side, side);
            let expected = album.thumbnail_exact(SIDE, SIDE).into_rgba8();
            assert_eq!(frame.len(), expected.as_raw().len());
            let (pixels, remainder) = frame.as_chunks::<4>();
            assert!(remainder.is_empty());
            for (pixel, bgra) in expected.pixels().zip(pixels) {
                let [r, g, b, a] = pixel.0;
                assert_eq!(*bgra, [b, g, r, a]);
            }
        }
    }

    #[test]
    fn ordinary_spotify_artwork_keeps_all_four_edges() {
        let full = image::load_from_memory(&sample()).unwrap();
        assert_eq!(spotify_album_bounds("Spotify.exe", &full), None);
        let mut padded = RgbaImage::new(100, 100);
        for y in 0..80 {
            for x in 10..90 {
                padded[(x, y)] = Rgba([35, 60, 95, 255]);
            }
        }
        assert_eq!(spotify_album_bounds("Spotify.exe", &padded.into()), None);
    }

    #[test]
    fn static_cover_preserves_orientation_and_uses_one_bgra_frame() {
        let record = Record::decode(&sample(), None).unwrap();
        let frame = record.image.as_bytes(0).unwrap();
        assert_eq!(frame.len(), (SIDE * SIDE * 4) as usize);
        assert_eq!(&frame[59 * 4..60 * 4], &[10, 20, 220, 255]);
        let bottom = ((SIDE - 1) * SIDE + 59) as usize * 4;
        assert_eq!(&frame[bottom..bottom + 4], &[90, 70, 10, 255]);
        assert!(record.image.as_bytes(1).is_none());
    }
}
