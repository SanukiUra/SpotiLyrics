//! The ephemeral, anonymous client session is never serialized with song data.
//! An application API key can be supplied for the partner API instead.
use super::*;
use crate::{Syllable, timed};
use std::time::{SystemTime, UNIX_EPOCH};
const API: &str = "https://api.musixmatch.com/ws/1.1/";
const CLIENT: &str = "https://apic.musixmatch.com/ws/1.1/";
#[derive(Clone)]
pub(in crate::online) enum Session {
    Public(String),
    Partner(String),
}
fn stamp() -> String {
    format!(
        "{:032x}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos()
    )
}
fn body(mut data: Value) -> Response<Value> {
    if data["message"]["header"]["status_code"] != 200 {
        let status = int(&data["message"]["header"]["status_code"]);
        return Err(format!("Musixmatch 服务状态 {status}"));
    }
    Ok(data["message"]["body"].take())
}
impl Http {
    fn anonymous(&self, method: &str) -> RequestBuilder {
        self.client
            .get(format!("{CLIENT}{method}"))
            .query(&[("app_id", "android-player-v1.0"), ("t", &stamp())])
    }
    fn musix_api(
        &self,
        method: &str,
        params: &[(&str, &str)],
        session: &Session,
    ) -> Response<Value> {
        let req = match session {
            Session::Partner(key) => self
                .client
                .get(format!("{API}{method}"))
                .query(&[("apikey", key)]),
            Session::Public(token) => self.anonymous(method).query(&[("usertoken", token)]),
        };
        body(self.json(req.query(params))?)
    }
    pub(super) fn musix_search(&self, q: &Query) -> Response<Vec<Candidate>> {
        let session = if let Ok(key) = std::env::var("MUSIXMATCH_API_KEY")
            && !key.is_empty()
        {
            Session::Partner(key)
        } else {
            let init = body(
                self.json(
                    self.anonymous("token.get")
                        .query(&[("user_language", "en")]),
                )?,
            )?;
            let token = init["user_token"]
                .as_str()
                .filter(|s| !s.is_empty())
                .ok_or("Musixmatch 暂未提供访客服务")?;
            Session::Public(token.to_owned())
        };
        let artist = q.artists.join(" ");
        let data = self.musix_api(
            "track.search",
            &[
                ("page_size", "10"),
                ("page", "1"),
                ("s_track_rating", "desc"),
                ("q_track", q.title.as_str()),
                ("q_artist", &artist),
            ],
            &session,
        )?;
        Ok(array(&data["track_list"])
            .iter()
            .map(|item| {
                let t = &item["track"];
                hit(
                    string(&t["track_id"]),
                    string(&t["track_name"]),
                    artists(&string(&t["artist_name"])),
                    string(&t["album_name"]),
                    int(&t["track_length"]).saturating_mul(1000),
                    Location::Musix(session.clone()),
                )
            })
            .collect())
    }
    pub(super) fn musix_lyrics(&self, id: &str, session: &Session) -> Response<Sheet> {
        let mut sheet = match session {
            Session::Partner(_) => {
                let sub = self.musix_api(
                    "track.subtitle.get",
                    &[("track_id", id), ("subtitle_format", "lrc")],
                    session,
                )?;
                standard::timed(
                    sub["subtitle"]["subtitle_body"]
                        .as_str()
                        .ok_or("Musixmatch 无可用字幕")?,
                    None,
                    0,
                )?
            }
            Session::Public(_) => {
                let data = self.musix_api(
                    "macro.subtitles.get",
                    &[
                        ("namespace", "lyrics_richsynched"),
                        ("optional_calls", "track.richsync"),
                        ("subtitle_format", "lrc"),
                        ("track_id", id),
                        ("f_subtitle_length_max_deviation", "40"),
                    ],
                    session,
                )?;
                let calls = &data["macro_calls"];
                let matched = &calls["matcher.track.get"]["message"]["body"]["track"]["track_id"];
                if !matched.is_null() && string(matched) != id {
                    return Err("Musixmatch 返回曲目不一致".into());
                }
                let rich =
                    &calls["track.richsync.get"]["message"]["body"]["richsync"]["richsync_body"];
                if let Some(sheet) = rich.as_str().and_then(richsync) {
                    sheet
                } else {
                    let subs =
                        array(&calls["track.subtitles.get"]["message"]["body"]["subtitle_list"]);
                    let text = subs
                        .first()
                        .and_then(|b| b["subtitle"]["subtitle_body"].as_str())
                        .ok_or("Musixmatch 未提供可同步的歌词")?;
                    standard::timed(text, None, 0)?
                }
            }
        };
        if let Ok(data) = self.musix_api(
            "crowd.track.translations.get",
            &[
                ("track_id", id),
                ("selected_language", "zh"),
                ("translation_fields_set", "minimal"),
                ("comment_format", "text"),
                ("part", "user"),
            ],
            session,
        ) {
            let translations = array(&data["translations_list"]);
            for line in &mut sheet.rows {
                if let Some(t) = translations.iter().map(|v| &v["translation"]).find(|v| {
                    v["matched_line"] == line.text.trim()
                        || v["subtitle_matched_line"] == line.text.trim()
                }) {
                    line.trans = string(&t["description"]);
                }
            }
        }
        Ok(sheet)
    }
}
fn richsync(s: &str) -> Option<Sheet> {
    let data: Value = serde_json::from_str(s).ok()?;
    let millis = |t: &Value| {
        t.as_f64()
            .filter(|t| (0.0..=4_294_967.0).contains(t))
            .map(|v| (v * 1000.) as i64)
    };
    let mut rows = vec![];
    for line in data.as_array()? {
        let base = millis(&line["ts"])?;
        let end = millis(&line["te"])?;
        let words = array(&line["l"]);
        let mut syllables = Vec::with_capacity(words.len());
        for (i, word) in words.iter().enumerate() {
            let start = base + millis(&word["o"])?;
            let end = words
                .get(i + 1)
                .and_then(|w| millis(&w["o"]))
                .map_or(end, |v| base + v);
            syllables.push(Syllable {
                text: string(&word["c"]),
                start,
                end,
            });
        }
        if !syllables.is_empty() {
            rows.push(timed(syllables, false).ok()?);
        }
    }
    (!rows.is_empty()).then_some(Sheet {
        rows,
        ..Default::default()
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn absolute_rich_intervals() {
        let sheet =
            richsync(r#"[{"ts":5.0,"te":7.5,"l":[{"o":0,"c":"風"},{"o":0.5,"c":"海"}]}]"#).unwrap();
        assert_eq!(
            sheet.rows[0].timing,
            [[0, 1, 5000, 5500, 0], [1, 1, 5500, 7500, 0]]
        );
    }
}
