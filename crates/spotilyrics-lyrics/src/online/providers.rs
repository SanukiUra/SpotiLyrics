use super::{Cancel, Candidate, Credit, Grade, Query, Response, Source, standard};
use crate::{MAX_BYTES, files};
use reqwest::blocking::{Client, RequestBuilder};
use serde_json::{Value, json};
use spotilyrics_core::Sheet;
use std::{
    io::Read,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};
mod musix;
const QQ: &str = "https://u6.y.qq.com/cgi-bin/musicu.fcg";
const REFER: &str = "https://c.y.qq.com/";
const NETEASE: &str = "https://music.163.com/";
const LRCLIB: &str = "https://lrclib.net/api/search";
const KG: &str = "https://lyrics.kugou.com/";
// Search and artist lookup share the same provider quota. A rate-limited
// JSON reply can have HTTP status 200 and no result array.
static NETEASE_SEARCH: Cooldown = Cooldown(Mutex::new(None));
pub(super) fn search_throttled() -> bool {
    NETEASE_SEARCH.check(Instant::now()).is_err()
}
const LIMITED: &str = "网易云音乐请求频繁，请稍后重试";
struct Cooldown(Mutex<Option<Instant>>);
impl Cooldown {
    fn check(&self, now: Instant) -> Response<()> {
        if self.0.lock().unwrap().is_some_and(|until| now < until) {
            Err(LIMITED.into())
        } else {
            Ok(())
        }
    }
    fn validate(&self, data: &Value, now: Instant) -> Response<()> {
        match int(&data["code"]) {
            200 => Ok(()),
            405 | 429 => {
                *self.0.lock().unwrap() = Some(now + Duration::from_secs(60));
                Err(LIMITED.into())
            }
            code => Err(format!("网易云音乐服务状态 {code}")),
        }
    }
}
static CLIENT: LazyLock<Result<Client, String>> = LazyLock::new(|| {
    Client::builder()
        .timeout(Duration::from_secs(8))
        .connect_timeout(Duration::from_secs(7))
        .user_agent(concat!(
            "SpotiLyrics/",
            env!("CARGO_PKG_VERSION"),
            " (local desktop lyrics)"
        ))
        .redirect(reqwest::redirect::Policy::limited(4))
        .build()
        .map_err(|e| e.to_string())
});

#[derive(Clone)]
pub(super) enum Location {
    QQ(String),
    Netease,
    Kugou(String),
    Lrclib(String),
    Musix(musix::Session),
}
pub(super) struct Http {
    client: Client,
    cancel: Cancel,
    until: Instant,
}
fn array(x: &Value) -> &[Value] {
    x.as_array().map_or(&[], Vec::as_slice)
}
fn take_list(data: &mut Value, path: &str) -> Response<Vec<Value>> {
    match data.pointer_mut(path) {
        Some(Value::Array(values)) => Ok(std::mem::take(values)),
        Some(Value::Null) | None => Ok(vec![]),
        _ => Err("音乐搜索响应格式错误".into()),
    }
}
fn string(x: &Value) -> String {
    match x {
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        _ => String::new(),
    }
}
fn int(x: &Value) -> u64 {
    x.as_u64()
        .or_else(|| x.as_str()?.parse().ok())
        .unwrap_or_default()
}
fn names(x: &Value) -> Vec<String> {
    array(x)
        .iter()
        .filter_map(|item| item["name"].as_str().map(str::to_string))
        .collect()
}
fn plain(s: &str) -> String {
    s.replace("<em>", "")
        .replace("</em>", "")
        .replace("&amp;", "&")
        .trim()
        .to_string()
}
fn alternatives(item: &Value, keys: &[&str]) -> Vec<String> {
    let mut result = vec![];
    for &k in keys {
        let values = &item[k];
        for s in std::iter::once(values)
            .chain(array(values))
            .filter_map(Value::as_str)
            .take(12)
        {
            if s.len() > 1024 {
                continue;
            }
            let value = plain(s);
            if !value.is_empty() && !result.contains(&value) {
                result.push(value);
            }
        }
    }
    result
}
fn credit(item: &Value) -> Credit {
    let name = plain(item["name"].as_str().unwrap_or_default());
    let mut aliases = alternatives(item, &["alias", "alia", "transNames", "trans", "title"]);
    aliases.retain(|s| s != &name);
    Credit {
        id: string(&item["id"]),
        name,
        aliases,
    }
}
fn song(t: &Value, qq: bool) -> Candidate {
    let mut c = if qq {
        let title = t["title"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| t["name"].as_str())
            .unwrap_or_default();
        hit(
            string(&t["id"]),
            plain(title),
            vec![],
            plain(t["album"]["title"].as_str().unwrap_or_default()),
            int(&t["interval"]).saturating_mul(1000),
            Location::QQ(string(&t["mid"])),
        )
    } else {
        hit(
            string(&t["id"]),
            string(&t["name"]),
            vec![],
            string(&t["album"]["name"]),
            int(&t["duration"]),
            Location::Netease,
        )
    };
    c.album_artists = names(&t["album"]["artists"]);
    c.titles = alternatives(
        t,
        &[
            "name",
            "alias",
            "alia",
            "transNames",
            "tns",
            "subtitle",
            "title_main",
        ],
    );
    c.titles.retain(|s| s != &c.title);
    c.credits = array(&t[if qq { "singer" } else { "artists" }])
        .iter()
        .take(64)
        .map(credit)
        .filter(|a| !a.name.is_empty())
        .collect();
    c.artists = c.credits.iter().map(|a| a.name.clone()).collect();
    c
}
fn qq_songs(items: &[Value]) -> Vec<Candidate> {
    // Preserve top-level results even when the first song has many editions.
    let grouped = items
        .iter()
        .flat_map(|t| array(&t["grp"]).iter().chain(array(&t["group"])));
    items
        .iter()
        .chain(grouped)
        .take(120)
        .map(|v| song(v, true))
        .collect()
}
fn artists(s: &str) -> Vec<String> {
    s.split(['、', '/', ';', '&', '，'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}
fn hit(
    id: String,
    title: String,
    artists: Vec<String>,
    album: String,
    duration: u64,
    location: Location,
) -> Candidate {
    let source = match location {
        Location::QQ(_) => Source::QQMusic,
        Location::Netease => Source::Netease,
        Location::Kugou(_) => Source::Kugou,
        Location::Lrclib(_) => Source::Lrclib,
        Location::Musix(_) => Source::Musixmatch,
    };
    Candidate {
        source,
        id,
        title,
        artists,
        album,
        album_artists: vec![],
        duration,
        grade: Grade::NoMatch,
        titles: vec![],
        credits: vec![],
        location,
    }
}
impl Http {
    pub fn new(cancel: Cancel) -> Response<Self> {
        Ok(Self {
            client: CLIENT.clone()?,
            cancel,
            until: Instant::now() + Duration::from_secs(8),
        })
    }
    // Never include request URLs in diagnostics. They can contain user queries
    // or provider access data. Limit decompressed body sizes before parsing.
    fn bytes(&self, req: RequestBuilder, limit: usize) -> Response<Vec<u8>> {
        self.cancel.check()?;
        let delay = self
            .until
            .checked_duration_since(Instant::now())
            .ok_or("请求超时")?;
        let response = req.timeout(delay).send().map_err(|e| {
            if e.is_timeout() {
                "请求超时"
            } else if e.is_connect() {
                "连接失败"
            } else {
                "请求失败"
            }
        })?;
        if !response.status().is_success() {
            return Err(format!("HTTP {}", response.status().as_u16()));
        }
        if response.content_length().is_some_and(|n| n > limit as u64) {
            return Err("响应过大".into());
        }
        let mut b = Vec::new();
        response
            .take(limit as u64 + 1)
            .read_to_end(&mut b)
            .map_err(|_| "读取响应失败")?;
        self.cancel.check()?;
        if b.len() > limit {
            return Err("响应过大".into());
        }
        Ok(b)
    }
    fn json(&self, req: RequestBuilder) -> Response<Value> {
        let b = self.bytes(req, MAX_BYTES * 2)?;
        serde_json::from_slice(&b).map_err(|_| "响应不是 JSON".into())
    }
    pub fn cover(&self, url: &str) -> Response<Vec<u8>> {
        let uri = url::Url::parse(url).map_err(|_| "封面地址无效")?;
        if !matches!(uri.scheme(), "http" | "https")
            || !uri.username().is_empty()
            || uri.password().is_some()
        {
            return Err("不支持的封面地址".into());
        }
        self.bytes(self.client.get(uri), 10 * 1024 * 1024)
    }
    pub fn search(&self, q: &Query, p: Source) -> Response<Vec<Candidate>> {
        let mut items = match p {
            Source::QQMusic => qq_songs(&self.qq_results(&q.keywords(), false)?),
            Source::Netease => self
                .netease_results(&q.keywords(), false)?
                .iter()
                .map(|v| song(v, false))
                .collect(),
            Source::Kugou => self.kugou_search(q)?,
            Source::Lrclib => self.lrc_search(q)?,
            Source::Musixmatch => self.musix_search(q)?,
        };
        items.retain(|v| !v.id.is_empty() && !v.title.trim().is_empty());
        // QQ groups can include the exact recording after many other editions.
        // Trim the manual list only after grading.
        items.truncate(120);
        Ok(items)
    }
    pub(super) fn performers(&self, name: &str, source: Source) -> Response<Vec<Credit>> {
        let artists = match source {
            Source::Netease => self
                .netease_results(name, true)?
                .iter()
                .map(credit)
                .collect(),
            Source::QQMusic => self
                .qq_results(name, true)?
                .iter()
                .map(|t| {
                    let full = plain(t["singerName"].as_str().unwrap_or_default());
                    Credit {
                        id: string(&t["singerID"]),
                        name: full.split(" (").next().unwrap_or_default().to_owned(),
                        aliases: vec![full],
                    }
                })
                .collect(),
            _ => vec![],
        };
        Ok(artists)
    }
    pub fn fetch(&self, hit: &Candidate) -> Response<Sheet> {
        match &hit.location {
            Location::QQ(mid) => self.qq_timed(&hit.id).or_else(|e| {
                self.qq_lines(mid)
                    .map_err(|second| format!("{e} · {second}"))
            }),
            Location::Netease => self.netease(&hit.id),
            Location::Kugou(key) => self.kugou(&hit.id, key),
            Location::Lrclib(text) => standard::timed(text, None, 0),
            Location::Musix(session) => self.musix_lyrics(&hit.id, session),
        }
    }
    fn qq_results(&self, keywords: &str, artists: bool) -> Response<Vec<Value>> {
        match self.qq_page(keywords, artists, true) {
            Ok(items) if !items.is_empty() => Ok(items),
            _ => self.qq_page(keywords, artists, false),
        }
    }
    fn qq_page(&self, keywords: &str, artists: bool, mobile: bool) -> Response<Vec<Value>> {
        let search_type = u8::from(artists);
        let module = "music.search.SearchCgiService";
        let mut req = self
            .client
            .post(QQ)
            .header("Content-Type", "application/x-www-form-urlencoded");
        let (key, data) = if mobile {
            let key = "music.search.SearchCgiService.DoSearchForQQMusicMobile";
            req = req.header("User-Agent", "QQMusic 20080508(android)");
            (
                key,
                json!({"comm":{"ct":"11","v":"20080508","tmeLoginType":"0","tmeLoginMethod":"0"},
                (key):{"module":module,"method":"DoSearchForQQMusicMobile","param":{
                  "query":keywords,"highlight":1,"searchid":"","sub_searchid":0,"search_type":search_type,
                  "nqc_flag":0,"sin":0,"ein":30,"page_num":1,"num_per_page":20,"cat":2,"grp":1,
                  "remoteplace":"","from":"","multi_zhida":1,"sem":0,"related_data":"","ambi_data":""
                }}}),
            )
        } else {
            req = req.header("Referer", REFER);
            (
                "req_1",
                json!({"req_1":{"module":module,"method":"DoSearchForQQMusicDesktop","param":{
                   "num_per_page":"20","page_num":"1","query":keywords,"search_type":search_type
                }}}),
            )
        };
        let mut data = self.json(req.body(data.to_string()))?;
        let list = match (mobile, artists) {
            (true, true) => "singer",
            (true, false) => "item_song",
            (false, true) => "singer/list",
            (false, false) => "song/list",
        };
        take_list(&mut data, &format!("/{key}/data/body/{list}"))
    }
    fn qq_timed(&self, id: &str) -> Response<Sheet> {
        let bytes = self.bytes(
            self.client
                .post("https://c.y.qq.com/qqmusic/fcgi-bin/lyric_download.fcg")
                .header("Referer", REFER)
                .form(&[
                    ("version", "15"),
                    ("miniversion", "82"),
                    ("lrctype", "4"),
                    ("musicid", id),
                ]),
            MAX_BYTES * 2,
        )?;
        // The outer command envelope contains invalid XML (a bare
        // miniversion attribute). Only the lyric element is an XML document.
        let source = String::from_utf8_lossy(&bytes);
        let start = source.find("<lyric ").ok_or("没有 QRC 数据")?;
        let end = source
            .rfind("</lyric>")
            .filter(|&n| n > start)
            .ok_or("没有 QRC 数据")?
            + 8;
        let xml = roxmltree::Document::parse(&source[start..end]).map_err(|_| "QRC 数据损坏")?;
        let block = |name| {
            xml.descendants()
                .find(|n| n.has_tag_name(name))
                .and_then(|n| n.text())
                .and_then(|s| files::qrc(s).ok())
        };
        let text = block("content").ok_or("没有 QRC 时间轴")?;
        standard::timed(&text, block("contentts").as_deref(), 200)
    }
    fn qq_lines(&self, mid: &str) -> Response<Sheet> {
        let data = self.json(
            self.client
                .get("https://c.y.qq.com/lyric/fcgi-bin/fcg_query_lyric_new.fcg")
                .header("Referer", REFER)
                .query(&[
                    ("songmid", mid),
                    ("format", "json"),
                    ("platform", "yqq"),
                    ("g_tk", "5381"),
                    ("outCharset", "utf8"),
                    ("nobase64", "1"),
                ]),
        )?;
        let block = |key: &str| {
            data[key].as_str().and_then(|s| {
                if s.trim().starts_with('[') {
                    Some(s.to_owned())
                } else {
                    String::from_utf8(files::from_base64(s).ok()?).ok()
                }
            })
        };
        standard::timed(
            &block("lyric").ok_or("QQ 音乐无歌词")?,
            block("trans").as_deref(),
            200,
        )
    }
    fn netease_results(&self, keywords: &str, artists: bool) -> Response<Vec<Value>> {
        NETEASE_SEARCH.check(Instant::now())?;
        let mut data = self.json(
            self.client
                .get(format!("{NETEASE}api/search/get/web"))
                .header("Referer", NETEASE)
                .query(&[
                    ("s", keywords),
                    ("type", if artists { "100" } else { "1" }),
                    ("offset", "0"),
                    ("total", "true"),
                    ("limit", "20"),
                ]),
        )?;
        NETEASE_SEARCH.validate(&data, Instant::now())?;
        take_list(
            &mut data,
            if artists {
                "/result/artists"
            } else {
                "/result/songs"
            },
        )
    }
    fn netease(&self, id: &str) -> Response<Sheet> {
        let data = self.json(
            self.client
                .get(format!("{NETEASE}api/song/lyric/v1"))
                .header("Referer", NETEASE)
                .query(&[
                    ("id", id),
                    ("lv", "-1"),
                    ("kv", "-1"),
                    ("tv", "-1"),
                    ("yv", "-1"),
                    ("ytv", "-1"),
                    ("rv", "-1"),
                ]),
        )?;
        let block = |k: &str| data[k]["lyric"].as_str().filter(|t| !t.trim().is_empty());
        let (raw, tr) = if let Some(s) = block("yrc") {
            (s, block("ytlrc").or_else(|| block("tlyric")))
        } else {
            (block("lrc").ok_or("网易云无歌词")?, block("tlyric"))
        };
        let mut sheet = standard::timed(raw, tr, 100)?;
        for line in raw.lines().take(6).filter(|s| s.starts_with('{')) {
            if let Ok(obj) = serde_json::from_str::<Value>(line) {
                let text: String = array(&obj["c"])
                    .iter()
                    .filter_map(|t| t["tx"].as_str())
                    .collect();
                if let Some(writer) = standard::writer(&text) {
                    sheet.writer = writer;
                    break;
                }
            }
        }
        Ok(sheet)
    }
    fn kugou_search(&self, q: &Query) -> Response<Vec<Candidate>> {
        let mut req = self.client.get(format!("{KG}search")).query(&[
            ("ver", "1"),
            ("man", "yes"),
            ("client", "pc"),
            ("keyword", &q.keywords()),
            ("hash", ""),
        ]);
        if q.duration > 0 {
            req = req.query(&[("duration", q.duration)]);
        }
        let data = self.json(req)?;
        Ok(array(&data["candidates"])
            .iter()
            .filter_map(|t| {
                let key = t["accesskey"].as_str()?;
                Some(hit(
                    string(&t["id"]),
                    string(&t["song"]),
                    artists(&string(&t["singer"])),
                    String::new(),
                    int(&t["duration"]),
                    Location::Kugou(key.to_owned()),
                ))
            })
            .collect())
    }
    fn kugou(&self, id: &str, key: &str) -> Response<Sheet> {
        let data = self.json(self.client.get(format!("{KG}download")).query(&[
            ("ver", "1"),
            ("client", "pc"),
            ("id", id),
            ("accesskey", key),
            ("fmt", "krc"),
            ("charset", "utf8"),
        ]))?;
        let raw = files::from_base64(data["content"].as_str().ok_or("未收到酷狗歌词")?)
            .map_err(|_| "KRC 编码无效")?;
        let text = files::krc(&raw).map_err(|_| "KRC 读取失败")?;
        standard::timed(&text, None, 0)
    }
    fn lrc_search(&self, q: &Query) -> Response<Vec<Candidate>> {
        let mut req = self.client.get(LRCLIB).query(&[("track_name", &q.title)]);
        if let Some(first) = q.artists.first().filter(|s| !s.is_empty()) {
            req = req.query(&[("artist_name", first)])
        }
        let data = self.json(req)?;
        Ok(array(&data)
            .iter()
            .filter_map(|t| {
                let synced = t["syncedLyrics"].as_str().filter(|s| !s.is_empty())?;
                Some(hit(
                    string(&t["id"]),
                    string(&t["trackName"]),
                    artists(&string(&t["artistName"])),
                    string(&t["albumName"]),
                    (t["duration"].as_f64().unwrap_or_default() * 1000.).round() as u64,
                    Location::Lrclib(synced.to_string()),
                ))
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::online::score::rank;

    fn query(artist: &str, title: &str) -> Query {
        Query {
            title: title.into(),
            artists: vec![artist.into()],
            ..Query::default()
        }
    }

    #[test]
    fn service_throttle_cannot_trigger_alias_searches_or_masquerade_as_no_results() {
        let quota = Cooldown(Mutex::new(None));
        let now = Instant::now();
        assert!(
            quota
                .validate(&json!({"code":200, "result":{}}), now)
                .is_ok()
        );
        assert!(
            quota
                .validate(&json!({"code":405, "msg":"ignored"}), now)
                .is_err()
        );
        assert_eq!(
            quota.check(now + Duration::from_secs(59)).unwrap_err(),
            LIMITED
        );
        assert!(quota.check(now + Duration::from_secs(60)).is_ok());
    }

    #[test]
    fn provider_aliases_do_not_overwrite_display_names() {
        let item = song(
            &json!({
                "id": 17, "name": "Into The New World", "transNames": ["再次重逢的世界"],
                "artists": [{"name": "少女时代", "alias": ["Girls' Generation"], "trans": "소녀시대"}]
            }),
            false,
        );
        for artist in ["少女時代", "Girls’ Generation", "소녀시대"] {
            assert_eq!(
                rank(&query(artist, "再次重逢的世界"), &item),
                Grade::Perfect
            );
        }
        assert_eq!(item.title, "Into The New World");
        assert_eq!(item.artists, ["少女时代"]);
        assert!(rank(&query("Someone Else", "再次重逢的世界"), &item) < Grade::Low);
        let visible = serde_json::to_value(item).unwrap();
        assert!(visible.get("titles").is_none() && visible.get("credits").is_none());
    }

    #[test]
    fn qq_groups_retain_alternate_recordings_and_strip_highlight_markup() {
        let artist = json!([{"name": "少女时代", "title":"<em>少女时代</em>"}]);
        let items = qq_songs(&[json!({
            "id":1, "title":"<em>Into the New World</em> (Live)", "singer":artist,
            "grp":[{"id":2, "title":"重逢的世界 (Into The New World)", "singer":artist,
                    "album":{"title":"<em>Debut</em> &amp; More"}}]
        })]);
        let q = query("少女時代", "Into the new world");
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].title, "Into the New World (Live)");
        assert_eq!(items[1].album, "Debut & More");
        assert_eq!(rank(&q, &items[0]), Grade::NoMatch);
        assert_eq!(rank(&q, &items[1]), Grade::Perfect);
    }

    #[test]
    fn corroborate_local_artist_ids_and_reject_unrelated_results() {
        use super::super::search::confirm;
        let q = query("Turtles", "Come On");
        let directory = [
            credit(&json!({"name":"The Turtles", "id":11})),
            credit(&json!({"name":"乌龟组合", "id":12, "alias":["Turtles"]})),
        ];
        let make = |name: &str, id| {
            song(
                &json!({
                    "name":"Come On", "artists":[{"name":name, "id":id}]
                }),
                false,
            )
        };
        let mut hits = [
            make("The Turtles", 11),
            make("乌龟组合", 12),
            make("乌龟组合", 13),
        ];
        confirm(&q, &mut hits, &directory);
        assert!(hits[0].grade < Grade::Low);
        assert_eq!(hits[1].grade, Grade::Perfect);
        assert!(hits[2].grade < Grade::Low);
        let q = query("ZUTOMAYO", "あいつら全員同窓会");
        let artist = json!({"name":"ずっと真夜中でいいのに。","id":101});
        let make = |title: &str, id| {
            song(
                &json!({
                    "title":title, "singer":[{"name":artist["name"], "id":id}]
                }),
                true,
            )
        };
        let mut hits = [
            make(&q.title, 101),
            make(&q.title, 102),
            make("あいつら全員同窓会 (Live)", 101),
        ];
        confirm(&q, &mut hits, &[credit(&artist)]);
        assert_eq!(hits[0].grade, Grade::Perfect);
        assert!(hits[1].grade < Grade::Low);
        assert_eq!(hits[2].grade, Grade::NoMatch);
        let mut accented = [song(
            &json!({"name":"Song","artists":[{"name":"Beyoncé","id":1}]}),
            false,
        )];
        let directory = [credit(&json!({"name":"Beyoncé", "id":1}))];
        confirm(&query("Another Artist", "Song"), &mut accented, &directory);
        assert!(accented[0].grade < Grade::Low);
    }

    #[test]
    fn bilingual_album_requires_both_artist_names_and_the_same_recording() {
        let mut q = query("DaijimanBrotherBand", "それが大事");
        q.duration = 322850;
        let native = "大事MANブラザーズバンド";
        let album = format!("ゴールデン★ベスト {native} (GOLDEN BEST Daijiman Brothers Band)");
        let make = |album: &str, duration| {
            song(
                &json!({
                    "title":"それが大事 (Sorega Daiji)", "singer":[{"name":native}],
                    "album":{"title":album}, "interval":duration
                }),
                true,
            )
        };
        let mut hits = [
            make(&album, 324),
            make("GOLDEN BEST Daijiman Brothers Band", 324),
            make(&album.replace("Daijiman", "Other"), 324),
            make(&album, 251),
        ];
        super::super::search::confirm(&q, &mut hits, &[]);
        assert_eq!(hits[0].grade, Grade::Perfect);
        assert!(hits[1..].iter().all(|h| h.grade < Grade::Low));
    }

    #[test]
    fn catalog_order_survives_rounding_and_respects_album_matches() {
        let mut q = query("Artist", "Song");
        q.duration = 254_533;
        let make = |album: &str, duration| {
            song(
                &json!({
                    "title":"Song", "singer":[{"name":"Artist"}],
                    "album":{"title":album}, "interval":duration
                }),
                true,
            )
        };
        let single = make("Single", 254);
        let collection = make("Collection", 255);
        let key = super::super::score::order;
        assert_eq!(key(&q, &single), key(&q, &collection));
        assert!(key(&q, &single) < key(&q, &make("Longer", 257)));
        q.album = "Collection".into();
        assert!(key(&q, &collection) < key(&q, &single));
    }

    #[test]
    fn album_and_performer_identify_a_recording_with_a_short_session_clock() {
        let mut q = query("Charlie Puth", "We Don't Talk Anymore (feat. Selena Gomez)");
        q.album = "Nine Track Mind".into();
        q.duration = 207_707;
        let original = song(
            &json!({
                "title":"We Don't Talk Anymore",
                "singer":[{"name":"Charlie Puth"},{"name":"Selena Gomez"}],
                "album":{"title":"Nine Track Mind"}, "interval":217
            }),
            true,
        );
        assert!(rank(&q, &original) >= Grade::PrettyHigh);
        for t in [
            "We Don't Talk Anymore (Live)",
            "We Don't Talk Anymore (Remix)",
            "Attention",
        ] {
            let mut other = original.clone();
            other.title = t.into();
            assert!(rank(&q, &other) < Grade::Low);
        }
        let mut other = original.clone();
        other.artists[0] = "Cover Artist".into();
        other.credits.clear();
        assert!(rank(&q, &other) < Grade::Low);
        other = original.clone();
        other.duration = 30_000;
        assert!(rank(&q, &other) < Grade::Low);
        other.duration = 271_000;
        assert!(rank(&q, &other) < Grade::Low);
        q.artists = vec!["Charlie Puth feat. Selena Gomez".into()];
        assert!(rank(&q, &original) >= Grade::PrettyHigh);
        q.artists = vec!["Charlie Puth".into(), "Selena Gomez".into()];
        assert!(rank(&q, &original) >= Grade::PrettyHigh);
        other.duration = 217_000;
        other.artists[0] = "Cover Artist".into();
        other.credits.clear();
        assert!(
            rank(&q, &other) < Grade::Low,
            "the guest alone is not the lead"
        );
        assert_eq!(q.duration, 207_707);
    }

    #[test]
    fn inferred_artist_credit_is_independent_of_the_playback_clock() {
        let mut q = query("BOL4", "You(=I)");
        q.album = "Full Album RED PLANET".into();
        let artist = json!({"name":"脸红的思春期","id":101});
        let entry = song(
            &json!({
                "title":"You (=I)", "singer":[artist],
                "album":{"title":"Full Album RED PLANET"}, "interval":169
            }),
            true,
        );
        let directory = [credit(&artist)];
        for duration in [159_478, 162_499, 162_500, 165_500, 165_501, 169_478, 0] {
            q.duration = duration;
            let mut hits = [entry.clone(), entry.clone(), entry.clone()];
            hits[1].credits[0].id = "202".into();
            hits[2].title = "You (=I) (0.8x)".into();
            super::super::search::confirm(&q, &mut hits, &directory);
            assert!(
                hits[0].grade >= Grade::PrettyHigh,
                "{duration} {:?}",
                hits[0].grade
            );
            assert!(hits[1..].iter().all(|h| h.grade < Grade::Low));
            assert_eq!(hits[0].artists, ["脸红的思春期"]);
        }
    }

    #[test]
    fn speed_edits_and_symbolic_titles_are_distinct_recordings_even_without_a_clock() {
        let mut q = query("脸红的思春期", "You(=I)");
        let make = |title: &str| {
            song(
                &json!({"title":title,"name":"You(=I)","singer":[{"name":"脸红的思春期"}]}),
                true,
            )
        };
        assert_eq!(rank(&q, &make("You (=I)")), Grade::Perfect);
        for title in [
            "You (=I) (0.8x)",
            "You (=I) - 1.25×",
            "You (=I) (0.9 倍速)",
            "You (=I) [Sped Up]",
            "You (=I) (Slowed + Reverb)",
            "You",
            "You (=U)",
        ] {
            assert_eq!(rank(&q, &make(title)), Grade::NoMatch, "{title}");
        }
        q.title = "You (=I) (0.8x)".into();
        assert_eq!(rank(&q, &make("You(=I) (0.8x)")), Grade::Perfect);
        assert_eq!(rank(&q, &make("You(=I) (1.2x)")), Grade::NoMatch);
        assert_eq!(rank(&q, &make("You(=I)")), Grade::NoMatch);
    }

    #[test]
    fn title_normalization_preserves_recording_identity() {
        let mut q = query("少女時代", "ＧＥＥ");
        q.duration = 202_300;
        let make = |title: &str, duration| {
            song(
                &json!({
                    "id":1, "name":"Gee", "title":title, "interval":duration, "singer":[{"name":"少女时代"}]
                }),
                true,
            )
        };
        assert_eq!(rank(&q, &make("Gee", 202)), Grade::Perfect);
        assert_eq!(rank(&q, &make("Gee", 167)), Grade::NoMatch);
        for tag in [
            "Without Main Vocal",
            "Live",
            "Acoustic",
            "カラオケ",
            "Remix",
            "翻唱",
            "伴奏",
            "Japanese Ver.",
            "2022 ver.",
            "Re-recorded",
        ] {
            assert_eq!(
                rank(&q, &make(&format!("Gee ({tag})"), 202)),
                Grade::NoMatch
            );
        }
        q.title = "Gee - Live".into();
        assert!(rank(&q, &make("Gee (Live)", 202)) >= Grade::PrettyHigh);
        assert_eq!(rank(&q, &make("Gee", 202)), Grade::NoMatch);
        let jp = song(
            &json!({"title":"あいつら全員同窓会 (那些家伙们的校友会)",
            "singer":[{"name":"ずっと真夜中でいいのに。"}]}),
            true,
        );
        assert_eq!(
            rank(&query("ずっと真夜中でいいのに", "あいつら全員同窓会"), &jp),
            Grade::Perfect
        );
    }
}
