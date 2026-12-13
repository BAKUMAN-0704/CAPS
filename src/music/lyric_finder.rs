use super::{
    lyrics::{LyricLine, parse_lrc},
    track::{SOURCE_KUGOU, SOURCE_NETEASE, SOURCE_QQMUSIC, Track},
};
use crate::providers::{kugou, qqmusic, shitease};
use serde_json::Value;
use std::{cmp::Reverse, sync::LazyLock, time::Duration};
use tokio::time::timeout;

const LRCLIB_URL: &str = "https://lrclib.net/api/get";
const LIMIT: u32 = 10;
const TIMEOUT: Duration = Duration::from_secs(4);
static HTTP: LazyLock<Option<reqwest::Client>> = LazyLock::new(|| {
    reqwest::Client::builder()
        .timeout(TIMEOUT)
        .user_agent(concat!(
            "CAPS v",
            env!("CARGO_PKG_VERSION"),
            " (https://github.com/BAKUMAN-0704/CAPS)"
        ))
        .build()
        .ok()
});

async fn lrclib(title: &str, artist: &str, album: &str, duration: Option<u64>) -> Option<Value> {
    if artist.is_empty() {
        return None;
    }
    let mut url = format!(
        "{LRCLIB_URL}?track_name={}&artist_name={}",
        urlencoding::encode(title),
        urlencoding::encode(artist)
    );
    if !album.is_empty() {
        url.push_str(&format!("&album_name={}", urlencoding::encode(album)));
    }
    if let Some(duration) = duration.filter(|d| (1..=3600).contains(d)) {
        url.push_str(&format!("&duration={duration}"));
    }
    HTTP.as_ref()?
        .get(url)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .await
        .ok()
}

pub async fn find(title: &str, artist: &str, duration: Option<u64>) -> Option<String> {
    let body = lrclib(title, artist, "", duration).await?;
    body.get("syncedLyrics")
        .and_then(Value::as_str)
        .filter(|text| !text.trim().is_empty())
        .or_else(|| {
            body.get("plainLyrics")
                .and_then(Value::as_str)
                .filter(|text| !text.trim().is_empty())
        })
        .map(str::to_string)
}

/// SMTC has track metadata but no catalogue ID. Only accept a timed result
/// for a matching recording. Dropping the future cancels all pending requests.
pub async fn find_synced(
    title: &str,
    artist: &str,
    album: &str,
    duration: Option<u64>,
) -> Vec<LyricLine> {
    let query = Query::new(title, artist, album, duration);
    if !query.can_search() {
        return Vec::new();
    }
    // A failure or plain text from one provider must not cancel a slower hit.
    tokio::select! {
        Some(lines) = query.lrclib_lines() => return lines,
        Ok(Some(lines)) = timeout(TIMEOUT, query.catalogue(SOURCE_NETEASE)) => return lines,
        else => {}
    }
    tokio::select! {
        Ok(Some(lines)) = timeout(TIMEOUT, query.catalogue(SOURCE_QQMUSIC)) => lines,
        Ok(Some(lines)) = timeout(TIMEOUT, query.catalogue(SOURCE_KUGOU)) => lines,
        else => Vec::new()
    }
}

/// Fallback for sessions with no thumbnail. Prefer QQ's album images so
/// this does not duplicate the normal NetEase lyric search on every track.
pub async fn find_cover_url(
    title: &str,
    artist: &str,
    album: &str,
    duration: Option<u64>,
) -> Option<String> {
    let query = Query::new(title, artist, album, duration);
    if !query.can_search() {
        return None;
    }
    // Give QQ a short head start. If it stalls, race the remaining
    // catalogues without spending the whole timeout on the first one.
    let primary = timeout(TIMEOUT, query.cover(SOURCE_QQMUSIC));
    tokio::pin!(primary);
    let pending = tokio::select! {
        result = &mut primary => match result {
            Ok(Some(url)) => return Some(url),
            _ => false,
        },
        _ = tokio::time::sleep(Duration::from_millis(180)) => true,
    };
    tokio::select! {
        Ok(Some(url)) = &mut primary, if pending => Some(url),
        Ok(Some(url)) = timeout(TIMEOUT, query.cover(SOURCE_NETEASE)) => Some(url),
        Ok(Some(url)) = timeout(TIMEOUT, query.cover(SOURCE_KUGOU)) => Some(url),
        else => None
    }
}

fn cover_url(raw: &str) -> Option<String> {
    let raw = raw.trim();
    let url = if raw.starts_with("//") {
        reqwest::Url::parse(&format!("https:{raw}"))
    } else {
        reqwest::Url::parse(raw)
    }
    .ok()?;
    let host = url.host_str()?;
    let trusted = matches!(host, "y.gtimg.cn" | "imge.kugou.com" | "imgessl.kugou.com")
        || host.ends_with(".music.126.net")
        || host.ends_with(".kgimg.com");
    if !trusted
        || !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url.path() == "/"
    {
        return None;
    }
    if let Some(path) = url.as_str().strip_prefix("http://") {
        return Some(format!("https://{path}"));
    }
    Some(url.into())
}

struct Query<'a> {
    title: &'a str,
    artist: &'a str,
    album: &'a str,
    duration: Option<u64>,
}

fn key(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn synced(text: &str) -> Option<Vec<LyricLine>> {
    let lines = parse_lrc(text);
    lines
        .iter()
        .any(|line| !line.text().is_empty())
        .then_some(lines)
}

impl<'a> Query<'a> {
    fn new(title: &'a str, artist: &'a str, album: &'a str, duration: Option<u64>) -> Self {
        let (mut title, mut artist) = (title.trim(), artist.trim());
        if artist.eq_ignore_ascii_case("unknown artist") || artist == "未知歌手" {
            artist = "";
        }
        // Some media sessions expose just one combined caption.
        if artist.is_empty()
            && let Some((singer, song)) = title.split_once(" - ")
        {
            (artist, title) = (singer.trim(), song.trim());
        }
        Self {
            title,
            artist,
            album: album.trim(),
            duration: duration.filter(|d| *d > 0),
        }
    }

    fn can_search(&self) -> bool {
        !key(self.title).is_empty()
            && (!self.artist.is_empty() || !self.album.is_empty() || self.duration.is_some())
    }

    // Keep version words such as "live" and "伴奏". In a tie, prefer a full
    // artist credit, then the same album and the closest running time.
    fn rank(
        &self,
        title: &str,
        artist: &str,
        album: &str,
        duration: Option<u64>,
    ) -> Option<(bool, bool, Reverse<u64>)> {
        if key(title) != key(self.title) {
            return None;
        }
        let delta = self.duration.zip(duration).map(|(a, b)| a.abs_diff(b));
        if delta.is_some_and(|seconds| seconds > 3) {
            return None;
        }
        let same_album = !self.album.is_empty() && key(album) == key(self.album);
        let same_artist = !self.artist.is_empty() && key(artist) == key(self.artist);
        if self.artist.is_empty() {
            if !same_album && !matches!(delta, Some(0..=1)) {
                return None;
            }
        } else if !same_artist {
            let first = |s: &str| {
                key(s
                    .split(['/', ',', '、', '，', '&', ';'])
                    .next()
                    .unwrap_or(""))
            };
            // Some players expose only the lead artist. Never accept two
            // different sets of collaborators just because the lead matches.
            let lead_only = first(self.artist) == key(artist) || first(artist) == key(self.artist);
            if !lead_only || (!same_album && delta.is_none()) {
                return None;
            }
        }
        Some((same_artist, same_album, Reverse(delta.unwrap_or(u64::MAX))))
    }

    async fn lrclib_lines(&self) -> Option<Vec<LyricLine>> {
        let record = lrclib(self.title, self.artist, self.album, self.duration).await?;
        self.rank(
            record["trackName"].as_str()?,
            record["artistName"].as_str()?,
            record["albumName"].as_str().unwrap_or_default(),
            record["duration"].as_f64().map(|d| d.round() as u64),
        )?;
        synced(record["syncedLyrics"].as_str()?)
    }

    fn ranked(&self, tracks: Vec<impl Into<Track>>) -> Vec<Track> {
        let mut matches: Vec<_> = tracks
            .into_iter()
            .take(LIMIT as usize)
            .filter_map(|track| {
                let track = track.into();
                let rank = self.rank(&track.name, &track.artist, &track.album, track.duration)?;
                Some((rank, track))
            })
            .collect();
        matches.sort_by_key(|(rank, _)| Reverse(*rank));
        if self.artist.is_empty()
            && let Some((rank, best)) = matches.first()
            && matches
                .iter()
                .any(|(r, t)| r == rank && key(&t.artist) != key(&best.artist))
        {
            return Vec::new();
        }
        matches.into_iter().map(|(_, track)| track).collect()
    }

    async fn metadata(&self, source: &str) -> Option<Vec<Track>> {
        let words = format!("{} {}", self.title, self.artist);
        Some(match source {
            SOURCE_NETEASE => self.ranked(shitease::search_metadata(&words, LIMIT).await.ok()?),
            SOURCE_QQMUSIC => self.ranked(qqmusic::search_metadata(&words, LIMIT).await.ok()?),
            SOURCE_KUGOU => self.ranked(kugou::search(words, LIMIT).await.ok()?),
            _ => return None,
        })
    }

    async fn cover(&self, source: &str) -> Option<String> {
        let tracks = self.metadata(source).await?;
        let best = tracks.first()?;
        tracks
            .iter()
            .filter(|track| !self.artist.is_empty() || key(&track.artist) == key(&best.artist))
            .find_map(|track| cover_url(&track.cover))
    }

    async fn catalogue(&self, source: &str) -> Option<Vec<LyricLine>> {
        let track = self.metadata(source).await?.into_iter().next()?;
        let text = match source {
            SOURCE_NETEASE => {
                shitease::get_shitease_lyric(track.id, None)
                    .await
                    .ok()?
                    .lyric?
            }
            SOURCE_QQMUSIC => qqmusic::lyric(&track.id).await.ok()?,
            SOURCE_KUGOU => kugou::lyric(&track.id, &track.name, &track.artist, track.duration)
                .await
                .ok()?,
            _ => return None,
        };
        synced(&text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_recording_and_artist_instead_of_trusting_search_order() {
        let q = Query::new("晴天", "周杰伦", "叶惠美", Some(269));
        assert!(q.rank("晴天 (Live)", "周杰伦", "", Some(269)).is_none());
        assert!(q.rank("晴天", "周杰", "", Some(269)).is_none());
        assert!(q.rank("晴天", "周杰伦", "叶惠美", Some(240)).is_none());
        let original = q.rank(" 晴 天 ", "周杰伦", "叶惠美", Some(268)).unwrap();
        let compilation = q.rank("晴天", "周杰伦", "精选集", Some(269)).unwrap();
        assert!(original > compilation);
    }

    #[test]
    fn accepts_combined_captions_and_different_artist_separators() {
        let q = Query::new("A & B - Song (live)", "", "", None);
        assert_eq!((q.artist, q.title), ("A & B", "Song (live)"));
        assert!(q.rank("song（Live）", "A / B", "", None).is_some());
        assert!(q.rank("song", "A / B", "", None).is_none());
        let duet = Query::new("Song", "A & B", "", Some(180));
        assert!(duet.rank("Song", "A", "", Some(180)).is_some());
        assert!(duet.rank("Song", "A / C", "", Some(180)).is_none());
    }

    #[test]
    fn missing_artist_needs_corroboration_and_an_unambiguous_hit() {
        let q = Query::new("Hello", "Unknown artist", "", Some(291));
        assert!(q.rank("Hello", "A", "", None).is_none());
        assert!(q.rank("Hello", "A", "", Some(289)).is_none());
        let track = |artist: &str| -> Track {
            serde_json::from_value(serde_json::json!({
                "id": artist, "name": "Hello", "artist": artist,
                "album": "", "cover": "", "duration": 291
            }))
            .unwrap()
        };
        assert!(q.ranked(vec![track("A"), track("B")]).is_empty());
        assert_eq!(q.ranked(vec![track("A")])[0].artist, "A");
    }

    #[test]
    fn cover_urls_are_https_and_restricted_to_music_image_hosts() {
        for (original, expected) in [
            (
                "http://p1.music.126.net/a.jpg",
                "https://p1.music.126.net/a.jpg",
            ),
            (
                "//imgessl.kugou.com/a.jpg",
                "https://imgessl.kugou.com/a.jpg",
            ),
            ("https://y.gtimg.cn/a.jpg", "https://y.gtimg.cn/a.jpg"),
        ] {
            assert_eq!(cover_url(original).as_deref(), Some(expected));
        }
        for raw in [
            "",
            "file:///a.jpg",
            "ftp://y.gtimg.cn/a.jpg",
            "https://y.gtimg.cn.attacker.example/a.jpg",
            "https://music.126.net.attacker.example/a.jpg",
            "https://user@y.gtimg.cn/a.jpg",
            "https://y.gtimg.cn:8080/a.jpg",
        ] {
            assert!(cover_url(raw).is_none(), "{raw}");
        }
    }

    #[test]
    fn plain_or_blank_lyrics_allow_fallback_to_other_sources() {
        assert!(synced("plain text").is_none());
        assert!(synced("[ti:Title]\n[00:00.0]  ").is_none());
        assert_eq!(synced("[00:00.0]A\n[00:02.0]").unwrap().len(), 2);
    }

    #[tokio::test]
    #[ignore = "requires online lyric providers"]
    async fn lookup_synced_lyrics_by_media_metadata() {
        for (title, artist, album, seconds) in [
            ("晴天", "周杰伦", "叶惠美", 269),
            ("Hello", "Adele", "25", 295),
        ] {
            let lines = find_synced(title, artist, album, Some(seconds)).await;
            println!("{title} / {artist}: {} timed lines", lines.len());
            assert!(!lines.is_empty(), "No synced lyrics for {title}");
        }
    }
}
