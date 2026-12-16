use super::{Cancel, Candidate, Grade, Query, Response, Source, standard};
use crate::{MAX_BYTES, files};
use reqwest::blocking::{Client, RequestBuilder};
use serde_json::{Value, json};
use spotilyrics_core::Sheet;
use std::{
    io::Read,
    sync::LazyLock,
    time::{Duration, Instant},
};
mod musix;
const QQ: &str = "https://u6.y.qq.com/cgi-bin/musicu.fcg";
const REFER: &str = "https://c.y.qq.com/";
const NETEASE: &str = "https://music.163.com/";
const LRCLIB: &str = "https://lrclib.net/api/search";
const KG: &str = "https://lyrics.kugou.com/";
static CLIENT: LazyLock<Result<Client, String>> = LazyLock::new(|| {
    Client::builder()
        .timeout(Duration::from_secs(8))
        .connect_timeout(Duration::from_secs(7))
        .user_agent("SpotiLyrics/0.1 (local desktop lyrics)")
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
            Source::QQMusic => self
                .qq_search(q, true)
                .or_else(|_| self.qq_search(q, false))?,
            Source::Netease => self.netease_search(q)?,
            Source::Kugou => self.kugou_search(q)?,
            Source::Lrclib => self.lrc_search(q)?,
            Source::Musixmatch => self.musix_search(q)?,
        };
        items.retain(|v| !v.id.is_empty() && !v.title.trim().is_empty());
        items.truncate(40);
        Ok(items)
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
    fn qq_search(&self, q: &Query, mobile: bool) -> Response<Vec<Candidate>> {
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
                  "query":q.keywords(),"highlight":1,"searchid":"","sub_searchid":0,"search_type":0,
                  "nqc_flag":0,"sin":0,"ein":30,"page_num":1,"num_per_page":20,"cat":2,"grp":1,
                  "remoteplace":"","from":"","multi_zhida":1,"sem":0,"related_data":"","ambi_data":""
                }}}),
            )
        } else {
            req = req.header("Referer", REFER);
            (
                "req_1",
                json!({"req_1":{"module":module,"method":"DoSearchForQQMusicDesktop","param":{
                   "num_per_page":"20","page_num":"1","query":q.keywords(),"search_type":0
                }}}),
            )
        };
        let data = self.json(req.body(data.to_string()))?;
        let body = &data[key]["data"]["body"];
        let items = if mobile {
            &body["item_song"]
        } else {
            &body["song"]["list"]
        };
        if array(items).is_empty() {
            return Err("QQ 音乐无匹配".into());
        }
        Ok(array(items)
            .iter()
            .map(|t| {
                let title = t["title"]
                    .as_str()
                    .or_else(|| t["name"].as_str())
                    .unwrap_or_default();
                hit(
                    string(&t["id"]),
                    title.to_owned(),
                    names(&t["singer"]),
                    string(&t["album"]["title"]),
                    int(&t["interval"]).saturating_mul(1000),
                    Location::QQ(string(&t["mid"])),
                )
            })
            .collect())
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
    fn netease_search(&self, q: &Query) -> Response<Vec<Candidate>> {
        let data = self.json(
            self.client
                .get(format!("{NETEASE}api/search/get/web"))
                .header("Referer", NETEASE)
                .query(&[
                    ("s", q.keywords().as_str()),
                    ("type", "1"),
                    ("offset", "0"),
                    ("total", "true"),
                    ("limit", "20"),
                ]),
        )?;
        Ok(array(&data["result"]["songs"])
            .iter()
            .map(|t| {
                let mut c = hit(
                    string(&t["id"]),
                    string(&t["name"]),
                    names(&t["artists"]),
                    string(&t["album"]["name"]),
                    int(&t["duration"]),
                    Location::Netease,
                );
                c.album_artists = names(&t["album"]["artists"]);
                c
            })
            .collect())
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
