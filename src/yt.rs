//! Talks to YouTube Music's own web API: search and its suggestions, artists and their albums,
//! playlists, "songs like this one", and the audio link for a song. No sign-in and no API key.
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
const ONLY_ARTISTS: &str = "EgWKAQIgAWoKEAkQBRAKEAMQBA==";

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Song {
    pub id: String,
    pub title: String,
    pub artist: String,
    /// How long it is, or 0 if that isn't known yet.
    pub secs: u32,
    pub thumb: String,
    /// The artist's page.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub by: String,
}

/// An artist or an album, as it's listed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Card {
    /// Its page.
    pub id: String,
    pub name: String,
    /// How many listeners the artist has, or the album's year.
    pub about: String,
    pub thumb: String,
}

/// What the page of an artist, an album or a playlist says.
#[derive(Clone, Debug, Default)]
pub struct Shelf {
    pub card: Card,
    /// The whole album, an artist's most popular songs, or the start of a playlist.
    pub songs: Vec<Song>,
    /// Where all of the songs are, if these are only some.
    pub all: Option<String>,
    pub albums: Vec<Card>,
    pub singles: Vec<Card>,
}

/// What YouTube Music suggests while something is typed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Hints {
    /// Searches, with what was typed first.
    pub words: Vec<String>,
    pub artists: Vec<Card>,
    pub songs: Vec<Song>,
    pub albums: Vec<Card>,
}

/// What a link leads to.
#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    Song(String),
    Playlist(String),
    Album(String),
    Artist(String),
    /// Something else, or another site.
    Other,
}

#[derive(Clone, Debug)]
pub struct Audio {
    /// The song in pieces of about 7 seconds: each one's start (in seconds) and link.
    pub pieces: Vec<(f64, String)>,
    /// How long it all is.
    pub secs: f64,
    /// How much louder than YouTube's normal level the song is, in dB.
    pub loud_db: f32,
}

pub fn agent() -> &'static Agent {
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
    Ok(all(&v, ROW).into_iter().filter_map(search_row).collect())
}

/// Artists for a search, the best match first.
pub fn artists(query: &str) -> Result<Vec<Card>> {
    let v = music("search", json!({"query": query, "params": ONLY_ARTISTS}))?;
    Ok(all(&v, ROW).into_iter().filter_map(artist_row).collect())
}

pub fn artist(id: &str) -> Result<Shelf> {
    artist_page(&music("browse", json!({"browseId": id}))?).context("This artist has no page")
}

pub fn album(id: &str) -> Result<Shelf> {
    album_page(&music("browse", json!({"browseId": id}))?).context("This album isn't available")
}

pub fn playlist(id: &str) -> Result<Shelf> {
    let v = music("browse", json!({"browseId": format!("VL{id}")}))?;
    // An album can be shared as a playlist, but that one doesn't say its name.
    if id.starts_with("OLAK")
        && let Some(page) = all(&v, "browseId").into_iter().filter_map(Value::as_str).find(|p| p.starts_with("MPRE"))
    {
        return album(page);
    }
    list_page(id, &v).context("This playlist is private or gone")
}

/// One song, by its id.
pub fn song(id: &str) -> Result<Song> {
    let v = music("next", json!({"videoId": id, "isAudioOnly": true}))?;
    all(&v, "playlistPanelVideoRenderer").into_iter().find_map(radio_row).context("This song can't be found")
}

/// Suggestions for what has been typed so far.
pub fn hints(typed: &str) -> Result<Hints> {
    Ok(some_hints(typed, &music("music/get_search_suggestions", json!({"input": typed}))?))
}

/// The songs of a long list. They come a hundred at a time, and only so many times.
pub fn songs(list: &str, times: usize) -> Result<Vec<Song>> {
    let mut v = music("browse", json!({"browseId": list}))?;
    let mut out: Vec<Song> = vec![];
    for _ in 0..times {
        out.extend(all(&v, ROW).into_iter().filter_map(list_row));
        let more = all(&v, "continuationItemRenderer").first().and_then(|c| c["continuationEndpoint"]["continuationCommand"]["token"].as_str()).map(str::to_owned);
        let Some(token) = more else { break };
        // (What's here already is better than nothing.)
        match music("browse", json!({"continuation": token})) {
            Ok(next) => v = next,
            Err(_) => break,
        }
    }
    Ok(out)
}

/// Songs that go well after `id`, the song itself first.
pub fn radio(id: &str) -> Result<Vec<Song>> {
    let v = music("next", json!({"videoId": id, "playlistId": format!("RDAMVM{id}"), "isAudioOnly": true, "enablePersistentPlaylistPanel": true}))?;
    Ok(all(&v, "playlistPanelVideoRenderer").into_iter().filter_map(radio_row).collect())
}

/// How most lists call their lines.
const ROW: &str = "musicResponsiveListItemRenderer";

fn all<'a>(v: &'a Value, key: &str) -> Vec<&'a Value> {
    let mut out = Vec::new();
    find(v, key, &mut out);
    out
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

/// The text in a column of a line.
fn column(r: &Value, i: usize) -> &Value {
    &r["flexColumns"][i]["musicResponsiveListItemFlexColumnRenderer"]["text"]
}

/// The page a text or a line leads to, if it's an artist's.
fn artist_link(v: &Value) -> Option<&str> {
    v["navigationEndpoint"]["browseEndpoint"]["browseId"].as_str().filter(|id| id.starts_with("UC"))
}

/// The page of the first artist named in a text.
fn by(v: &Value) -> String {
    v["runs"].as_array().into_iter().flatten().find_map(artist_link).unwrap_or_default().to_owned()
}

fn row_thumb(r: &Value) -> String {
    thumb(&r["thumbnail"]["musicThumbnailRenderer"]["thumbnail"])
}

fn search_row(r: &Value) -> Option<Song> {
    let about = runs(column(r, 1));
    let parts: Vec<&str> = about.split(" • ").collect();
    Some(Song {
        id: r["playlistItemData"]["videoId"].as_str()?.to_owned(),
        title: runs(column(r, 0)),
        artist: parts.iter().find(|p| **p != "Song").unwrap_or(&"").to_string(),
        secs: parts.iter().rev().find_map(|p| seconds(p)).unwrap_or(0),
        thumb: row_thumb(r),
        by: by(column(r, 1)),
    })
}

fn artist_row(r: &Value) -> Option<Card> {
    let about = runs(column(r, 1));
    let about = about.split_once(" • ").map_or("", |p| p.1);
    Some(Card { id: artist_link(r)?.to_owned(), name: runs(column(r, 0)), about: listeners(about), thumb: row_thumb(r) })
}

/// "8.17M monthly audience" in plainer words.
fn listeners(text: &str) -> String {
    let n = text.split(' ').next().unwrap_or_default();
    if text.contains("monthly") { format!("{n} listeners a month") } else { text.to_owned() }
}

/// A song of an artist, an album or a playlist.
fn list_row(r: &Value) -> Option<Song> {
    Some(Song {
        id: r["playlistItemData"]["videoId"].as_str()?.to_owned(),
        title: runs(column(r, 0)),
        artist: runs(column(r, 1)),
        secs: seconds(&runs(&r["fixedColumns"][0]["musicResponsiveListItemFixedColumnRenderer"]["text"])).unwrap_or(0),
        thumb: row_thumb(r),
        by: by(column(r, 1)),
    })
}

/// An album on an artist's page.
fn album_card(r: &Value) -> Option<Card> {
    let id = r["navigationEndpoint"]["browseEndpoint"]["browseId"].as_str().filter(|id| id.starts_with("MPRE"))?;
    // ("Single • 2026" and "EP • 2025", but only "2024" for an album.)
    Some(Card { id: id.to_owned(), name: runs(&r["title"]), about: runs(&r["subtitle"]), thumb: thumb(&r["thumbnailRenderer"]["musicThumbnailRenderer"]["thumbnail"]) })
}

fn artist_page(v: &Value) -> Option<Shelf> {
    let head = v["header"].as_object()?.values().find(|h| h["title"].is_object())?;
    let mut s = Shelf { card: Card { name: runs(&head["title"]), about: listeners(&runs(&head["monthlyListenerCount"])), ..Card::default() }, ..Shelf::default() };
    s.card.thumb = thumb(&head["thumbnail"]["musicThumbnailRenderer"]["thumbnail"]);
    for shelf in all(v, "musicShelfRenderer") {
        let songs: Vec<Song> = all(shelf, ROW).into_iter().filter_map(list_row).collect();
        if s.songs.is_empty() && !songs.is_empty() {
            s.songs = songs;
            s.all = shelf["bottomEndpoint"]["browseEndpoint"]["browseId"].as_str().map(str::to_owned);
        }
    }
    for shelf in all(v, "musicCarouselShelfRenderer") {
        let cards = all(shelf, "musicTwoRowItemRenderer").into_iter().filter_map(album_card);
        match runs(all(&shelf["header"], "title").first().copied().unwrap_or(&Value::Null)).as_str() {
            "Albums" => s.albums.extend(cards),
            t if t.starts_with("Singles") => s.singles.extend(cards),
            _ => {}
        }
    }
    (!s.songs.is_empty() || !s.albums.is_empty() || !s.singles.is_empty()).then_some(s)
}

fn album_page(v: &Value) -> Option<Shelf> {
    let head = *all(v, "musicResponsiveHeaderRenderer").first()?;
    let (artist, page, cover) = (runs(&head["straplineTextOne"]), by(&head["straplineTextOne"]), row_thumb(head));
    // The album's own songs don't say what's the same for all of them.
    let songs = all(v, ROW).into_iter().filter_map(list_row).map(|mut s| {
        if s.artist.is_empty() {
            (s.artist, s.by) = (artist.clone(), page.clone());
        }
        if s.thumb.is_empty() {
            s.thumb = cover.clone();
        }
        s
    });
    let s = Shelf { card: Card { id: String::new(), name: runs(&head["title"]), about: artist.clone(), thumb: cover.clone() }, songs: songs.collect(), ..Shelf::default() };
    (!s.songs.is_empty()).then_some(s)
}

fn list_page(id: &str, v: &Value) -> Option<Shelf> {
    let name = all(v, "musicResponsiveHeaderRenderer").first().map(|h| runs(&h["title"])).filter(|n| !n.is_empty()).unwrap_or("Playlist".into());
    let mut s = Shelf { card: Card { name, ..Card::default() }, songs: all(v, ROW).into_iter().filter_map(list_row).collect(), ..Shelf::default() };
    s.all = (!all(v, "continuationItemRenderer").is_empty()).then(|| format!("VL{id}"));
    only_once(&mut s.songs);
    (!s.songs.is_empty()).then_some(s)
}

/// Leaves out songs that are in a list more than once.
pub fn only_once(songs: &mut Vec<Song>) {
    let mut seen = std::collections::HashSet::new();
    songs.retain(|s| seen.insert(s.id.clone()));
}

fn some_hints(typed: &str, v: &Value) -> Hints {
    let mut h = Hints { words: vec![typed.to_owned()], ..Hints::default() };
    for words in all(v, "searchSuggestionRenderer").into_iter().map(|s| runs(&s["suggestion"])) {
        if h.words.len() < 4 && !words.is_empty() && !h.words.iter().any(|w| w.to_lowercase() == words.to_lowercase()) {
            h.words.push(words);
        }
    }
    for r in all(v, ROW) {
        let about = runs(column(r, 1));
        let page = r["navigationEndpoint"]["browseEndpoint"]["browseId"].as_str().unwrap_or_default();
        let card = |about| Card { id: page.to_owned(), name: runs(column(r, 0)), about, thumb: row_thumb(r) };
        if page.starts_with("UC") && h.artists.len() < 2 {
            h.artists.push(card(listeners(&about)));
        } else if page.starts_with("MPRE") && h.albums.is_empty() {
            h.albums.push(card(about));
        } else if about.starts_with("Song • ") && h.songs.len() < 3 {
            h.songs.extend(search_row(r));
        }
    }
    h
}

/// Whether this could be a song's id.
pub fn is_id(id: &str) -> bool {
    id.len() == 11 && letters(&id)
}

/// Only letters and numbers, and what else ids have.
fn letters(id: &&str) -> bool {
    id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Whether this is the address of a cover, at one of the places where YouTube Music has them.
pub fn is_cover(url: &str) -> bool {
    let host = url.strip_prefix("https://").and_then(|u| u.split(['/', '?', '#', '\\']).next()).unwrap_or_default();
    [".googleusercontent.com", ".ytimg.com", ".ggpht.com"].iter().any(|end| host.ends_with(end)) && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
}

/// What a link in this text leads to. None if there's no link in it.
pub fn link(text: &str) -> Option<Link> {
    // (Apps like to put words in front of the links they share.)
    let links: Vec<Link> = text.split_whitespace().filter_map(one_link).collect();
    links.iter().find(|l| **l != Link::Other).or(links.first()).cloned()
}

fn one_link(word: &str) -> Option<Link> {
    let lower = word.to_ascii_lowercase();
    let bare = ["https://", "http://"].into_iter().find(|s| lower.starts_with(s)).map(|s| &word[s.len()..]);
    let (host, rest) = bare.unwrap_or(word).split_once('/').unwrap_or((bare.unwrap_or(word), ""));
    let host = host.to_ascii_lowercase();
    let host = host.trim_start_matches("www.").trim_start_matches("m.");
    if !["music.youtube.com", "youtube.com", "youtu.be"].contains(&host) {
        return (bare.is_some() || lower.starts_with("www.")).then_some(Link::Other);
    }
    let song = |id: Option<&str>| id.filter(|id| is_id(id)).map(|id| Link::Song(id.into()));
    let rest = rest.split('#').next().unwrap_or_default();
    let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
    let value = |name: &str| query.split('&').filter_map(|p| p.split_once('=')).find(|p| p.0 == name).map(|p| p.1);
    let list = |id: Option<&str>| id.map(|id| id.strip_prefix("VL").unwrap_or(id)).filter(letters).filter(|id| id.len() > 1).map(|id| Link::Playlist(id.into()));
    let mut parts = path.split('/').filter(|p| !p.is_empty());
    let (first, second) = (parts.next().unwrap_or_default(), parts.next().filter(letters));
    let found = match (host, first) {
        ("youtu.be", id) => song(Some(id)),
        (_, "watch") => song(value("v")).or_else(|| list(value("list"))),
        (_, "playlist") => list(value("list")),
        (_, "shorts" | "embed" | "live" | "v") => song(second),
        (_, "browse" | "channel") => match second {
            Some(id) if id.starts_with("MPRE") => Some(Link::Album(id.into())),
            Some(id) if id.starts_with("UC") => Some(Link::Artist(id.into())),
            Some(id) if id.starts_with("VL") => list(second),
            _ => None,
        },
        _ => None,
    };
    Some(found.unwrap_or(Link::Other))
}

fn radio_row(r: &Value) -> Option<Song> {
    Some(Song {
        id: r["videoId"].as_str()?.to_owned(),
        title: runs(&r["title"]),
        artist: runs(&r["longBylineText"]).split(" • ").next().unwrap_or_default().to_owned(),
        secs: seconds(&runs(&r["lengthText"])).unwrap_or(0),
        thumb: thumb(&r["thumbnail"]),
        by: by(&r["longBylineText"]),
    })
}

/// Only letters and digits, and those without accents.
fn plain(word: &str) -> String {
    let fold = |c: char| match c {
        'à'..='å' => 'a',
        'ç' => 'c',
        'è'..='ë' => 'e',
        'ì'..='ï' => 'i',
        'ñ' => 'n',
        'ò'..='ö' | 'ø' => 'o',
        'ù'..='ü' => 'u',
        'ý' | 'ÿ' => 'y',
        c => c,
    };
    word.to_lowercase().chars().map(fold).filter(|c| c.is_alphanumeric()).collect()
}

/// How many letters are wrong, missing or too many.
fn typos(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut line: Vec<usize> = (0..=b.len()).collect();
    for (i, x) in a.chars().enumerate() {
        let mut before = std::mem::replace(&mut line[0], i + 1);
        for (j, y) in b.iter().enumerate() {
            let here = line[j + 1];
            line[j + 1] = (before + (x != *y) as usize).min(here + 1).min(line[j] + 1);
            before = here;
        }
    }
    line[b.len()]
}

/// The user typed this artist's name, or its first words, perhaps with a small mistake.
fn means(query: &str, name: &str) -> bool {
    let [q, n] = [query, name].map(|s| s.split_whitespace().map(plain).filter(|w| !w.is_empty()).collect::<Vec<_>>());
    if q.len() > n.len() && q.starts_with(&n) {
        // The name and something else, however short: that's a song of theirs.
        return false;
    }
    let (one, two) = (q.concat(), n.concat());
    let long = one.chars().count();
    !one.is_empty() && (one == two || long >= 3 && n.starts_with(&q) || typos(&one, &two) <= match long { 0..5 => 0, 5..9 => 1, _ => 2 })
}

/// Which of the artists found are worth showing: the one whose name was typed, if any, and a
/// few others. For words like "love" YouTube finds a lot of artists who have little to do with it.
pub fn worthy(query: &str, found: Vec<Card>) -> (Option<Card>, Vec<Card>) {
    let sure = found.len() <= 8;
    let known = |c: &Card| c.about.split(' ').next().is_some_and(|n| n.ends_with(['K', 'M', 'B']));
    let mut some: Vec<Card> = found.into_iter().filter(|c| known(c) || plain(&c.name) == plain(query)).collect();
    let first = some.iter().position(|c| known(c) && means(query, &c.name)).map(|i| some.remove(i));
    if first.is_none() && !sure {
        some.retain(|c| plain(&c.name) == plain(query));
    }
    some.truncate(4);
    (first, some)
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
    let (pieces, secs) = pieces(&String::from_utf8(fetch(track)?)?);
    if pieces.is_empty() {
        bail!("This song has no audio we can play");
    }
    let formats = v["streamingData"]["adaptiveFormats"].as_array().map(Vec::as_slice).unwrap_or_default();
    let loud_db = formats.iter().find(|f| f["itag"] == 140).and_then(|f| f["loudnessDb"].as_f64()).unwrap_or(0.0) as f32;
    Ok(Audio { pieces, secs, loud_db })
}

/// The link of the 130 kbps AAC track (234), in the song's own language when it has dubs.
fn audio_track(list: &str) -> Option<&str> {
    let all = || list.lines().filter(|l| l.starts_with("#EXT-X-MEDIA:") && l.contains("TYPE=AUDIO") && l.contains("/itag/234/"));
    all().find(|l| l.contains("DEFAULT=YES")).or_else(|| all().next())?.split_once("URI=\"")?.1.split('"').next()
}

/// Where each piece starts and its link, and where the last one ends.
fn pieces(list: &str) -> (Vec<(f64, String)>, f64) {
    let (mut at, mut long, mut out) = (0.0, 0.0, Vec::new());
    for line in list.lines().map(str::trim) {
        if let Some(l) = line.strip_prefix("#EXTINF:") {
            long = l.split(',').next().and_then(|n| n.trim().parse().ok()).unwrap_or(0.0);
        } else if !line.is_empty() && !line.starts_with('#') {
            out.push((at, line.to_owned()));
            at += long;
        }
    }
    (out, at)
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
        assert_eq!(p, (vec![(0.0, "https://a/1".into()), (7.0, "https://a/2".into()), (13.5, "https://a/3".into())], 15.5));
    }

    #[test]
    fn knows_when_an_artist_is_meant() {
        for (q, name) in [("ben&ben", "Ben&Ben"), ("ben & ben", "Ben&Ben"), ("moira", "Moira Dela Torre"), ("eraserhead", "Eraserheads"), ("taylor swfit", "Taylor Swift"), ("beyonce", "Beyoncé"), ("rose", "ROSÉ"), ("iu", "IU"), ("米津玄師", "米津玄師")] {
            assert!(means(q, name), "{q}: {name}");
        }
        for (q, name) in [("a", "A Gon Shot"), ("opalite", "Taylor Swift"), ("taylor swift opalite", "Taylor Swift"), ("up dharma down oo", "Up Dharma Down"), ("love", "Lovejoy"), ("queen", "Josiah Queen"), ("", "IU"), ("?", "!")] {
            assert!(!means(q, name), "{q}: {name}");
        }
    }

    #[test]
    fn shows_only_artists_worth_it() {
        let card = |name: &str, about: &str| Card { id: format!("UC{name}"), name: name.into(), about: about.into(), thumb: String::new() };
        let names = |q: &str, found: &[(&str, &str)]| {
            let (first, more) = worthy(q, found.iter().map(|(n, a)| card(n, a)).collect());
            (first.map_or(String::new(), |c| c.name), more.into_iter().map(|c| c.name).collect::<Vec<_>>().join(", "))
        };
        let some = |a: &str, b: &str| (a.to_owned(), b.to_owned());
        assert_eq!(names("queen", &[("Queen", "153M listeners a month"), ("Josiah Queen", "6.59M listeners a month"), ("Queen Octavyah", "46 subscribers")]), some("Queen", "Josiah Queen"));
        assert_eq!(names("love", &[("Montá Love", "1 subscriber"), ("neurorest.love", ""), ("Love In Seoul Music", "3 subscribers")]), some("", ""));
        let crowd: Vec<_> = (0..12).map(|_| ("Laufey", "73.2M listeners a month")).collect();
        assert_eq!(names("love", &crowd), some("", ""));
        // A song's name finds its artist, who then comes after the songs.
        assert_eq!(names("opalite", &[("Taylor Swift", "507M listeners a month")]), some("", "Taylor Swift"));
        // Someone small, but it's exactly what was typed.
        assert_eq!(names("tito vic", &[("Tito Vic", "12 subscribers"), ("Tito", "3 subscribers")]), some("", "Tito Vic"));
        assert_eq!(listeners("8.17M monthly audience"), "8.17M listeners a month");
        assert_eq!(listeners("61.7K subscribers"), "61.7K subscribers");
    }

    #[test]
    fn finds_artists_and_their_albums() {
        let found = worthy("ben&ben", artists("ben&ben").unwrap()).0.unwrap();
        println!("{found:?}");
        let page = artist(&found.id).unwrap();
        println!("{:?}: {} songs, {} albums, {} singles", page.card, page.songs.len(), page.albums.len(), page.singles.len());
        assert!(page.card.name == "Ben&Ben" && page.songs.len() >= 3 && !page.albums.is_empty() && !page.singles.is_empty());
        let every = songs(page.all.as_ref().unwrap(), 5).unwrap();
        println!("{} songs in all, first {:?}", every.len(), every[0]);
        assert!(every.len() > 50 && every.iter().all(|s| s.secs > 0 && !s.artist.is_empty() && s.thumb.starts_with("https://")));
        assert!(page.songs.iter().all(|s| every.iter().any(|e| e.id == s.id)));
        let one = album(&page.albums[0].id).unwrap();
        println!("{:?}: {:?}", one.card, one.songs.first());
        assert!(one.songs.len() > 2 && one.songs.iter().all(|s| s.secs > 0 && !s.artist.is_empty() && !s.by.is_empty() && s.thumb.starts_with("https://")));
    }

    #[test]
    fn long_lists_come_whole() {
        let page = artist("UCPC0L1d253x-KuMNwa05TpA").unwrap();
        let every = songs(page.all.as_ref().unwrap(), 5).unwrap();
        println!("{}: {} songs", page.card.name, every.len());
        assert!(every.len() > 120);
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
    fn knows_where_a_link_leads() {
        let song = Some(Link::Song("dQw4w9WgXcQ".into()));
        for text in [
            "https://music.youtube.com/watch?v=dQw4w9WgXcQ&si=abc",
            "https://www.youtube.com/watch?v=dQw4w9WgXcQ&list=RDdQw4w9WgXcQ",
            "https://www.youtube.com/watch?app=desktop&v=dQw4w9WgXcQ#t=10",
            "youtu.be/dQw4w9WgXcQ?si=abc",
            "HTTPS://YouTu.be/dQw4w9WgXcQ",
            "https://m.youtube.com/shorts/dQw4w9WgXcQ",
            "Listen to this: https://youtu.be/dQw4w9WgXcQ",
        ] {
            assert_eq!(link(text), song, "{text}");
        }
        assert_eq!(link("https://music.youtube.com/playlist?list=PLU_O2trV7&si=x"), Some(Link::Playlist("PLU_O2trV7".into())));
        assert_eq!(link("https://www.youtube.com/watch?list=PLU_O2trV7"), Some(Link::Playlist("PLU_O2trV7".into())));
        assert_eq!(link("music.youtube.com/browse/VLPLU_O2trV7"), Some(Link::Playlist("PLU_O2trV7".into())));
        assert_eq!(link("https://music.youtube.com/browse/MPREb_L64BnYDQpHZ"), Some(Link::Album("MPREb_L64BnYDQpHZ".into())));
        assert_eq!(link("https://music.youtube.com/channel/UCPC0L1d253x-KuMNwa05TpA?si=1"), Some(Link::Artist("UCPC0L1d253x-KuMNwa05TpA".into())));
        for text in ["https://open.spotify.com/track/1", "https://music.youtube.com/", "https://youtu.be/short", "https://music.youtube.com/watch?v=a\"b&list=", "www.example.com", "https://youtube.com/playlist?list=é"] {
            assert_eq!(link(text), Some(Link::Other), "{text}");
        }
        for text in ["", "taylor swift", "ben&ben", "ac/dc", "what is youtube", "24/7", "é/ü"] {
            assert_eq!(link(text), None, "{text}");
        }
    }

    #[test]
    fn suggests_while_typing() {
        let h = hints("taylor swi").unwrap();
        println!("{:?}\n{:?}\n{:?}\n{:?}", h.words, h.artists, h.songs, h.albums);
        assert_eq!(h.words[0], "taylor swi");
        assert!(h.words.len() == 4 && h.words[1..].iter().all(|w| w.starts_with("taylor swift")));
        assert!(h.artists[0].name == "Taylor Swift" && h.artists[0].id.starts_with("UC") && h.artists[0].about.ends_with("listeners a month"));
        assert!(!h.songs.is_empty() && h.songs.iter().all(|s| !s.title.is_empty() && s.artist.contains("Taylor Swift") && !s.id.is_empty() && s.by.starts_with("UC")));
        assert_eq!(hints("zxqwvkjhgfdpoiu").unwrap().words, ["zxqwvkjhgfdpoiu"]);
    }

    #[test]
    fn opens_links() {
        let s = song("dQw4w9WgXcQ").unwrap();
        println!("{s:?}");
        assert!(s.artist == "Rick Astley" && s.secs > 200 && s.by.starts_with("UC"));
        let p = playlist("PLU_O2trV7TDCISxt7rHHlTKcAHyZ-DESd").unwrap();
        println!("{}: {} songs, {:?}", p.card.name, p.songs.len(), p.songs[0]);
        assert!(p.card.name.contains("Taylor Swift") && p.songs.len() > 30 && p.all.is_none() && p.songs.iter().all(|s| s.secs > 0 && !s.artist.is_empty()));
        // An album's playlist becomes the album.
        let a = playlist("OLAK5uy_kyjvGDu41nh_NOcgID4K3IXC2TINVzoys").unwrap();
        println!("{}: {} songs", a.card.name, a.songs.len());
        assert!(a.card.name.contains("Showgirl") && a.songs.len() > 10);
        assert!(playlist("PLdoesnotexist123456789012345678").unwrap_err().to_string().contains("private"));
        assert!(song("aaaaaaaaaaa").is_err());
    }

    #[test]
    fn opens_long_playlists() {
        let p = playlist("PLpxuOeEi0yCQtge9JUBOH--_yqg-jUm4h").unwrap();
        let more = songs(p.all.as_ref().unwrap(), 20).unwrap();
        println!("{}: {} songs, then {}", p.card.name, p.songs.len(), more.len());
        assert!(p.songs.len() > 50 && more.len() > 400);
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
