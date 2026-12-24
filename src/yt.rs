//! Talks to YouTube Music's own web API: search, "songs like this one", and the
//! audio link for a song. No sign-in and no API key.
//!
//! This is unofficial. If songs stop playing one day, the client details in
//! `resolve` are the first thing to update (ytm-rs and yt-dlp track them).

use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

const WEB_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/146.0.0.0 Safari/537.36";
const PLAYER_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";
/// Limits a search to songs (no albums, artists or videos).
const ONLY_SONGS: &str = "EgWKAQIIAWoKEAkQBRAKEAMQBA==";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Song {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub secs: u32,
    pub thumb: String,
}

#[derive(Clone, Debug)]
pub struct Audio {
    /// The song in pieces of about 7 seconds: each one's start (in seconds) and link.
    pub pieces: Vec<(f64, String)>,
    /// How much louder than YouTube's normal level the song is, in dB.
    pub loud_db: f32,
}

fn agent() -> &'static Agent {
    static A: OnceLock<Agent> = OnceLock::new();
    A.get_or_init(|| {
        Agent::config_builder()
            .tls_config(TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build())
            .timeout_connect(Some(Duration::from_secs(8)))
            .timeout_global(Some(Duration::from_secs(20)))
            .build()
            .into()
    })
}

/// An anonymous session id YouTube hands out with each search; the player call wants one.
fn visitor() -> &'static Mutex<String> {
    static V: OnceLock<Mutex<String>> = OnceLock::new();
    V.get_or_init(Default::default)
}

fn music(endpoint: &str, mut body: Value) -> Result<Value> {
    let mut client = json!({"clientName": "WEB_REMIX", "clientVersion": "1.20261201.01.00", "hl": "en"});
    let known = visitor().lock().unwrap().clone();
    if !known.is_empty() {
        client["visitorData"] = json!(known);
    }
    body["context"] = json!({"client": client});
    let v: Value = agent()
        .post(format!("https://music.youtube.com/youtubei/v1/{endpoint}?prettyPrint=false"))
        .header("User-Agent", WEB_UA)
        .header("Origin", "https://music.youtube.com")
        .send_json(&body)?
        .body_mut()
        .with_config()
        .limit(20 * 1024 * 1024)
        .read_json()?;
    if let Some(id) = v["responseContext"]["visitorData"].as_str() {
        *visitor().lock().unwrap() = id.to_owned();
    }
    Ok(v)
}

pub fn search(query: &str) -> Result<Vec<Song>> {
    let v = music("search", json!({"query": query, "params": ONLY_SONGS}))?;
    let mut rows = Vec::new();
    find(&v, "musicResponsiveListItemRenderer", &mut rows);
    Ok(rows.into_iter().filter_map(search_row).collect())
}

/// Songs that go well after `id`, the song itself first.
pub fn radio(id: &str) -> Result<Vec<Song>> {
    let v = music("next", json!({"videoId": id, "playlistId": format!("RDAMVM{id}"), "isAudioOnly": true, "enablePersistentPlaylistPanel": true}))?;
    let mut rows = Vec::new();
    find(&v, "playlistPanelVideoRenderer", &mut rows);
    Ok(rows.into_iter().filter_map(radio_row).collect())
}

/// Collects every object stored under `key`, in order.
fn find<'a>(v: &'a Value, key: &str, out: &mut Vec<&'a Value>) {
    match v {
        Value::Object(m) => {
            if let Some(hit) = m.get(key) {
                out.push(hit);
            } else if let Some(pair) = m.get("playlistPanelVideoWrapperRenderer") {
                // A song listed with its music video: take the first, not both.
                find(&pair["primaryRenderer"], key, out);
            } else {
                m.values().for_each(|v| find(v, key, out));
            }
        }
        Value::Array(a) => a.iter().for_each(|v| find(v, key, out)),
        _ => {}
    }
}

fn runs(v: &Value) -> String {
    v["runs"].as_array().into_iter().flatten().filter_map(|r| r["text"].as_str()).collect()
}

fn seconds(s: &str) -> Option<u32> {
    s.contains(':').then_some(())?;
    s.split(':').try_fold(0u32, |t, part| Some(t * 60 + part.trim().parse::<u32>().ok()?))
}

fn thumb(v: &Value) -> String {
    v["thumbnails"].as_array().and_then(|a| a.last()).and_then(|t| t["url"].as_str()).unwrap_or_default().to_owned()
}

fn search_row(r: &Value) -> Option<Song> {
    let col = |i: usize| runs(&r["flexColumns"][i]["musicResponsiveListItemFlexColumnRenderer"]["text"]);
    let about = col(1);
    let parts: Vec<&str> = about.split(" • ").collect();
    Some(Song {
        id: r["playlistItemData"]["videoId"].as_str()?.to_owned(),
        title: col(0),
        artist: parts.iter().find(|p| **p != "Song").unwrap_or(&"").to_string(),
        secs: parts.iter().rev().find_map(|p| seconds(p)).unwrap_or(0),
        thumb: thumb(&r["thumbnail"]["musicThumbnailRenderer"]["thumbnail"]),
    })
}

fn radio_row(r: &Value) -> Option<Song> {
    Some(Song {
        id: r["videoId"].as_str()?.to_owned(),
        title: runs(&r["title"]),
        artist: runs(&r["longBylineText"]).split(" • ").next().unwrap_or_default().to_owned(),
        secs: seconds(&runs(&r["lengthText"])).unwrap_or(0),
        thumb: thumb(&r["thumbnail"]),
    })
}

/// The song's audio link. Links expire after a few hours, so ask right before playing.
pub fn resolve(id: &str) -> Result<Audio> {
    let mut who = visitor().lock().unwrap().clone();
    if who.is_empty() {
        music("search", json!({"query": "music", "params": ONLY_SONGS}))?;
        who = visitor().lock().unwrap().clone();
    }
    let body = json!({
        "context": {"client": {
            "clientName": "VISIONOS", "clientVersion": "1.02", "deviceMake": "Apple", "deviceModel": "RealityDevice17,1",
            "userAgent": PLAYER_UA, "osName": "visionOS", "osVersion": "26.5.23O471", "hl": "en", "visitorData": who,
        }},
        "videoId": id, "contentCheckOk": true, "racyCheckOk": true,
    });
    let v: Value = agent()
        .post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false")
        .header("User-Agent", PLAYER_UA)
        .header("X-YouTube-Client-Name", "101")
        .header("X-YouTube-Client-Version", "1.02")
        .header("X-Goog-Visitor-Id", &who)
        .header("Origin", "https://www.youtube.com")
        .send_json(&body)?
        .body_mut()
        .read_json()?;
    let status = &v["playabilityStatus"];
    if status["status"] != "OK" {
        bail!("{}", status["reason"].as_str().unwrap_or("This song isn't available"));
    }
    // The song also comes as one file, but YouTube stops some sessions after its first
    // megabyte. The pieces play to the end for everyone.
    let list = v["streamingData"]["hlsManifestUrl"].as_str().context("This song can't be streamed")?;
    let tracks = String::from_utf8(fetch(list)?)?;
    let track = audio_track(&tracks).context("This song has no audio we can play")?;
    let pieces = pieces(&String::from_utf8(fetch(track)?)?);
    if pieces.is_empty() {
        bail!("This song has no audio we can play");
    }
    let formats = v["streamingData"]["adaptiveFormats"].as_array().map(Vec::as_slice).unwrap_or_default();
    let loud_db = formats.iter().find(|f| f["itag"] == 140).and_then(|f| f["loudnessDb"].as_f64()).unwrap_or(0.0) as f32;
    Ok(Audio { pieces, loud_db })
}

/// The link of the 130 kbps AAC track (234), in the song's own language when it has dubs.
fn audio_track(list: &str) -> Option<&str> {
    let all = || list.lines().filter(|l| l.starts_with("#EXT-X-MEDIA:") && l.contains("TYPE=AUDIO") && l.contains("/itag/234/"));
    all().find(|l| l.contains("DEFAULT=YES")).or_else(|| all().next())?.split_once("URI=\"")?.1.split('"').next()
}

fn pieces(list: &str) -> Vec<(f64, String)> {
    let (mut at, mut long, mut out) = (0.0, 0.0, Vec::new());
    for line in list.lines().map(str::trim) {
        if let Some(l) = line.strip_prefix("#EXTINF:") {
            long = l.split(',').next().and_then(|n| n.trim().parse().ok()).unwrap_or(0.0);
        } else if !line.is_empty() && !line.starts_with('#') {
            out.push((at, line.to_owned()));
            at += long;
        }
    }
    out
}

/// What an audio link holds.
pub fn fetch(url: &str) -> Result<Vec<u8>> {
    Ok(agent().get(url).header("User-Agent", PLAYER_UA).call()?.body_mut().read_to_vec()?)
}

/// A small image file (album art).
pub fn image(url: &str) -> Result<Vec<u8>> {
    Ok(agent().get(url).header("User-Agent", WEB_UA).call()?.body_mut().read_to_vec()?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_times() {
        assert_eq!(seconds("3:56"), Some(236));
        assert_eq!(seconds("1:02:03"), Some(3723));
        assert_eq!(seconds("Doo-Wops"), None);
        assert_eq!(seconds("24K: Magic"), None);
    }

    #[test]
    fn reads_playlists() {
        let l = "#EXTM3U\n#EXT-X-MEDIA:URI=\"https://a/itag/233/x\",TYPE=AUDIO,DEFAULT=YES\n#EXT-X-MEDIA:URI=\"https://a/itag/234/dub\",TYPE=AUDIO,DEFAULT=NO\n#EXT-X-MEDIA:URI=\"https://a/itag/234/own\",TYPE=AUDIO,DEFAULT=YES\n";
        assert_eq!(audio_track(l), Some("https://a/itag/234/own"));
        let p = pieces("#EXTM3U\n#EXTINF:7.0,\nhttps://a/1\n#EXTINF:6.5,\nhttps://a/2\n#EXTINF:2,\nhttps://a/3\n#EXT-X-ENDLIST\n");
        assert_eq!(p, [(0.0, "https://a/1".into()), (7.0, "https://a/2".into()), (13.5, "https://a/3".into())]);
    }

    #[test]
    fn finds_popular_and_local_songs() {
        for (q, artist) in [("taylor swift opalite", "Taylor Swift"), ("ben&ben kathang isip", "Ben&Ben"), ("米津玄師 lemon", "Kenshi Yonezu")] {
            let r = search(q).unwrap();
            println!("{q}: {} results, first {:?}", r.len(), r.first());
            assert!(r.len() >= 5, "{q}: {} results", r.len());
            assert!(r.iter().take(3).any(|s| s.artist.contains(artist)), "{q}: {:?}", &r[..3]);
            assert!(r.iter().all(|s| s.secs > 0 && !s.title.is_empty() && s.thumb.starts_with("https://")));
        }
    }

    #[test]
    fn radio_starts_with_the_song() {
        let r = radio("GnUW4AF1LZo").unwrap();
        println!("{} songs: {:?}", r.len(), r.iter().take(6).map(|s| format!("{} - {} ({}s)", s.title, s.artist, s.secs)).collect::<Vec<_>>());
        assert!(r.len() > 10);
        assert_eq!(r[0].id, "GnUW4AF1LZo");
        assert!(r.iter().all(|s| s.secs > 0 && !s.artist.is_empty()));
    }

    #[test]
    fn says_why_a_missing_song_wont_play() {
        let e = resolve("aaaaaaaaaaa").unwrap_err().to_string();
        println!("missing song: {e}");
        assert!(!e.is_empty());
    }
}
