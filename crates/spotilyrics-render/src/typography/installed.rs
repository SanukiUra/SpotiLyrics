//! Optional families are identified by the font's metadata, not by asking
//! for the nearest match. Fontconfig, DirectWrite and Core Text all return a
//! substitute for a missing family.
use super::{FontSystem, WEIGHTS, Weight, fontdb, weight_axis};
use unicode_script::{Script, UnicodeScript};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct FontAvailability {
    pub sf_pro: Option<SfPro>,
    pub pingfang: bool,
}

/// Ordered by preference. The Apple UI face is accepted only via Core Text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SfPro {
    Display,
    Standard,
    Text,
    System,
    Rounded,
}
impl SfPro {
    pub fn label(self) -> &'static str {
        match self {
            Self::Display => "SF Pro Display",
            Self::Standard => "SF Pro",
            Self::Text => "SF Pro Text",
            Self::System => "SF Pro（系统）",
            Self::Rounded => "SF Pro Rounded",
        }
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub(super) fn native_name(self) -> &'static std::ffi::CStr {
        match self {
            Self::Display => c"SF Pro Display",
            Self::Standard | Self::System => c"SF Pro",
            Self::Text => c"SF Pro Text",
            Self::Rounded => c"SF Pro Rounded",
        }
    }
}
impl FontAvailability {
    pub fn western_label(self) -> &'static str {
        self.sf_pro.map_or("SF Pro", SfPro::label)
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct FontOptions {
    pub system_western: bool,
    pub system_cjk: bool,
    pub traditional: bool,
}
impl FontOptions {
    pub fn effective(self, available: FontAvailability) -> Self {
        Self {
            system_western: self.system_western || available.sf_pro.is_none(),
            system_cjk: self.system_cjk || !available.pingfang,
            traditional: self.traditional && !self.system_cjk && available.pingfang,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Family {
    Western(SfPro),
    PingFang(&'static str),
}
fn family(name: &str) -> Option<Family> {
    // Both the standard PingFang TTC and the newer PingFang UI VF TTC
    // carry distinct regional family names. Ignore unrelated lookalikes.
    let compact: String = name
        .trim_start_matches('.')
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '-' | '_'))
        .map(|c| c.to_ascii_lowercase())
        .collect();
    // Older static cuts sometimes carry the subfamily or weight in
    // the family name. PostScript names usually carry both.
    let mut key = compact.as_str();
    for suffix in [
        "italic",
        "oblique",
        "regular",
        "semibold",
        "demibold",
        "extrabold",
        "ultralight",
        "extralight",
        "bold",
        "medium",
        "thin",
        "light",
        "black",
        "heavy",
        "variable",
        "vf",
        "標準體",
        "标准体",
        "中黑體",
        "中黑体",
        "中粗體",
        "中粗体",
        "粗體",
        "粗体",
    ] {
        key = key.strip_suffix(suffix).unwrap_or(key);
    }
    match key {
        "sfprodisplay" => return Some(Family::Western(SfPro::Display)),
        "sfpro" => return Some(Family::Western(SfPro::Standard)),
        "sfprotext" => return Some(Family::Western(SfPro::Text)),
        "sfprorounded" => return Some(Family::Western(SfPro::Rounded)),
        _ => {}
    }
    let suffix = ["pingfang", "苹方", "蘋方"]
        .into_iter()
        .find_map(|prefix| key.strip_prefix(prefix))?;
    let region = suffix.trim_start_matches("ui").trim_end_matches("ui");
    let region = match region {
        "简" | "簡" | "简体" | "簡體" | "sc" => "sc",
        "繁" | "繁体" | "繁體" | "tc" => "tc",
        "港" | "香港" | "hk" => "hk",
        "澳" | "澳门" | "澳門" | "mo" => "mo",
        "日" | "ja" | "jp" => "ja",
        "韩" | "韓" | "ko" | "kr" => "ko",
        "" => "",
        _ => return None,
    };
    Some(Family::PingFang(region))
}

pub(super) fn east_asian(cluster: &str) -> bool {
    cluster.chars().next().is_some_and(|c| {
        matches!(
            c.script(),
            Script::Han
                | Script::Hiragana
                | Script::Katakana
                | Script::Hangul
                | Script::Bopomofo
                | Script::Yi
        ) || matches!(c, '\u{3000}'..='\u{303f}' | '\u{30a0}'..='\u{30ff}' |
            '\u{ff01}'..='\u{ffef}' | '\u{fe10}'..='\u{fe1f}' | '\u{fe30}'..='\u{fe4f}')
    })
}

#[derive(Clone, Copy)]
struct Candidate {
    id: fontdb::ID,
    family: Family,
    range: (u16, u16),
    slanted: bool,
}
impl Candidate {
    fn read(db: &fontdb::Database, face: &fontdb::FaceInfo) -> Option<Self> {
        let family = family(&face.post_script_name)
            .or_else(|| face.families.iter().find_map(|(name, _)| family(name)))?;
        let probe = if matches!(family, Family::Western(_)) {
            "Aa"
        } else {
            "中文"
        };
        db.with_face_data(face.id, |bytes, index| {
            let font = swash::FontRef::from_index(bytes, index as usize)?;
            let cmap = font.charmap();
            probe.chars().all(|c| cmap.map(c) != 0).then_some(())
        })??;
        // A number of installed SF Pro Display Bold cuts share OS/2
        // weight 600 with Semibold. Prefer the named Bold cut at 700.
        let weight = if family == Family::Western(SfPro::Display)
            && face
                .post_script_name
                .eq_ignore_ascii_case("SFProDisplay-Bold")
        {
            700
        } else {
            face.weight.0
        };
        let range =
            weight_axis(db, face.id).map_or((weight, weight), |(lo, hi)| (lo as u16, hi as u16));
        Some(Self {
            id: face.id,
            family,
            range,
            slanted: face.style != fontdb::Style::Normal,
        })
    }
    fn distance(self, weight: Weight) -> (bool, u16) {
        (
            self.slanted,
            weight
                .0
                .abs_diff(weight.0.clamp(self.range.0, self.range.1)),
        )
    }
}

type Cuts = [Option<fontdb::ID>; 3];
type RegionalCuts = [Vec<fontdb::ID>; 3];
#[derive(Default)]
pub(super) struct Installed {
    pub sf_pro: Option<SfPro>,
    pub western: Cuts,
    pub simplified: RegionalCuts,
    pub traditional: RegionalCuts,
}
impl Installed {
    pub fn detect(fonts: &FontSystem) -> Self {
        let db = fonts.db();
        let candidates: Vec<_> = db.faces().filter_map(|f| Candidate::read(db, f)).collect();
        // Select one family for all weights. Avoid an italic-only install
        // displacing an upright Text or variable family.
        let sf_pro = candidates
            .iter()
            .filter_map(|c| match c.family {
                Family::Western(sf) => Some((c.slanted, sf)),
                Family::PingFang(_) => None,
            })
            .min()
            .map(|(_, sf)| sf);
        let western = WEIGHTS.map(|w| {
            candidates
                .iter()
                .filter(|c| Some(c.family) == sf_pro.map(Family::Western))
                .min_by_key(|c| c.distance(w))
                .map(|c| c.id)
        });
        let eastern = |order: &[&str]| {
            WEIGHTS.map(|w| {
                let mut ranked = Vec::new();
                for c in &candidates {
                    let Family::PingFang(region) = c.family else {
                        continue;
                    };
                    let rank = order
                        .iter()
                        .position(|&r| r == region)
                        .unwrap_or(order.len());
                    ranked.push(((rank, c.distance(w)), region, c.id));
                }
                ranked.sort_by_key(|&(key, _, _)| key);
                // Try a different regional face for an uncovered glyph
                // before asking the system for a different family.
                let mut seen = Vec::new();
                ranked
                    .into_iter()
                    .filter_map(|(_, region, id)| {
                        if seen.contains(&region) {
                            return None;
                        }
                        seen.push(region);
                        Some(id)
                    })
                    .collect()
            })
        };
        Self {
            sf_pro,
            western,
            simplified: eastern(&["sc", "", "tc", "hk"]),
            traditional: eastern(&["tc", "hk", "mo", "", "sc"]),
        }
    }
    pub fn available(&self) -> FontAvailability {
        FontAvailability {
            sf_pro: self.sf_pro,
            pingfang: !self.simplified[0].is_empty(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn named_families_are_not_generic_fallbacks() {
        for alias in [
            "SF Pro Display",
            ".SFProDisplay-Bold",
            "SF Pro Display Thin Italic",
            "SFProDisplay_VF",
        ] {
            assert_eq!(family(alias), Some(Family::Western(SfPro::Display)));
        }
        for (alias, sf) in [
            ("SF Pro", SfPro::Standard),
            (".SFPro-Regular", SfPro::Standard),
            ("SF Pro Text", SfPro::Text),
            ("SFProText-SemiboldItalic", SfPro::Text),
            ("SF Pro Rounded Medium", SfPro::Rounded),
        ] {
            assert_eq!(family(alias), Some(Family::Western(sf)));
        }
        assert_eq!(family("蘋方UI-繁"), Some(Family::PingFang("tc")));
        assert_eq!(family("PingFangHK-Semibold"), Some(Family::PingFang("hk")));
        for alias in ["PingFang SC", ".PingFangUI-SC", "PingFang UI SC"] {
            assert_eq!(family(alias), Some(Family::PingFang("sc")));
        }
        for name in [
            "SF Mono",
            "SF Compact Display",
            ".SFNS-Regular",
            "SF Pro Substitute",
            "PingFang Substitute",
            "sans-serif",
            "Noto Sans CJK SC",
        ] {
            assert_eq!(family(name), None);
        }
        for text in ["中", "한", "あ", "ー", "，", "𠀀"] {
            assert!(east_asian(text));
        }
        for text in ["a", "9", "👋", "Д", "é"] {
            assert!(!east_asian(text));
        }
    }
    #[test]
    fn independent_absence_preserves_saved_choices() {
        for sf_pro in [
            None,
            Some(SfPro::Display),
            Some(SfPro::Text),
            Some(SfPro::System),
        ] {
            for pingfang in [false, true] {
                let found = FontAvailability { sf_pro, pingfang };
                let defaults = FontOptions::default().effective(found);
                assert_eq!(defaults.system_western, sf_pro.is_none());
                assert_eq!(defaults.system_cjk, !pingfang);
                let explicit = FontOptions {
                    system_western: true,
                    system_cjk: true,
                    traditional: false,
                };
                assert_eq!(explicit.effective(found), explicit);
            }
        }
    }
}
