//! Compare clocks only after catalog-local alias and edition checks. Only
//! song durations cross provider boundaries. Artist IDs are provider-local.
use super::{
    Candidate, Grade, Query, Source,
    score::{self, Identity},
};

const NEAR: u64 = 3_500;
const CATALOG_SPREAD: u64 = 2_000;

#[derive(Clone, Copy)]
struct Vote {
    source: Source,
    duration: u64,
    album: bool,
}

#[derive(Default)]
pub(super) struct Clocks {
    aligned: bool,
    votes: Vec<Vote>,
}

impl Clocks {
    // A trustworthy recording close to the session's reported time has
    // priority over any number of copies of a different edit.
    pub fn observe(&mut self, q: &Query, hits: &[Candidate]) {
        if q.duration == 0 || self.aligned {
            return;
        }
        for hit in hits {
            if hit.duration == 0 || !score::plausible_drift(q.duration, hit.duration) {
                continue;
            }
            let Ok(id) = Identity::compare(q, hit) else {
                continue;
            };
            if !id.strong {
                continue;
            }
            if q.duration.abs_diff(hit.duration) < NEAR && hit.grade >= Grade::PrettyHigh {
                self.aligned = true;
                return;
            }
            self.votes.push(Vote {
                source: hit.source,
                duration: hit.duration,
                album: id.same_album(),
            });
        }
    }

    pub fn settled(&self, q: &Query) -> bool {
        q.duration == 0 || self.aligned
    }

    pub fn reference(&self, q: &Query) -> Option<u64> {
        if self.aligned {
            return Some(q.duration);
        }
        // Only count distinct catalogs within one bounded interval. Don't
        // chain small gaps into a much wider cluster or count compilations twice.
        let mut best = (1, 0);
        let mut range: Option<(u64, u64)> = None;
        for first in &self.votes {
            let mut sources = 0u32;
            let mut albums = 0u32;
            let mut end = first.duration;
            for v in &self.votes {
                if v.duration < first.duration || v.duration - first.duration > CATALOG_SPREAD {
                    continue;
                }
                sources |= 1 << v.source as u8;
                if v.album {
                    albums |= 1 << v.source as u8;
                }
                end = end.max(v.duration);
            }
            let score = (sources.count_ones(), albums.count_ones());
            if score.0 < 2 || score < best {
                continue;
            }
            let mid = first.duration.midpoint(end);
            if score > best {
                best = score;
                range = Some((mid, mid));
            } else if let Some((lo, hi)) = range {
                range = Some((mid.min(lo), mid.max(hi)));
            }
        }
        let (lo, hi) = range?;
        (hi - lo < NEAR).then(|| lo.midpoint(hi))
    }
}

pub(super) fn reconcile(q: &Query, hits: &mut [Candidate], reference: Option<u64>) {
    let Some(clock) = reference else { return };
    for hit in hits.iter_mut().filter(|c| c.duration > 0) {
        if clock.abs_diff(hit.duration) >= NEAR {
            // Keep other editions in the picker, outside automatic selection.
            hit.grade = hit.grade.min(Grade::VeryLow);
        } else if clock != q.duration
            && score::plausible_drift(q.duration, hit.duration)
            && let Ok(id) = Identity::compare(q, hit)
            && id.strong
        {
            // Catalog agreement cannot manufacture a perfect session clock.
            hit.grade = hit.grade.max(id.grade(0, hit.duration).min(Grade::High));
        }
    }
    hits.sort_by_cached_key(|c| score::order(q, c));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::online::providers::Location;

    fn query() -> Query {
        Query {
            title: "Song".into(),
            artists: vec!["Artist".into()],
            duration: 159_478,
            ..Default::default()
        }
    }

    fn hit(source: Source, duration: u64) -> Candidate {
        let q = query();
        let mut c = Candidate {
            source,
            id: format!("{duration}"),
            title: q.title.clone(),
            artists: q.artists.clone(),
            album: String::new(),
            album_artists: vec![],
            duration,
            grade: Grade::NoMatch,
            titles: vec![],
            credits: vec![],
            location: Location::Netease,
        };
        c.grade = score::rank(&q, &c);
        c
    }

    fn agreed(q: &Query, items: &[Candidate]) -> Option<u64> {
        let mut clocks = Clocks::default();
        for c in items {
            clocks.observe(q, std::slice::from_ref(c));
        }
        clocks.reference(q)
    }

    #[test]
    fn independent_catalogs_can_confirm_a_duration_even_without_an_album() {
        let q = query();
        let mut hits = [
            hit(Source::QQMusic, 169_000),
            hit(Source::QQMusic, 170_000),
            hit(Source::Netease, 170_411),
        ];
        assert!(hits.iter().all(|h| h.grade < Grade::Low));
        assert_eq!(agreed(&q, &hits[..2]), None);
        let reference = agreed(&q, &hits);
        assert!(reference.is_some());
        hits.reverse();
        assert_eq!(reference, agreed(&q, &hits));
        reconcile(&q, &mut hits, reference);
        assert!(hits.iter().all(|h| h.grade >= Grade::PrettyHigh));
        assert_eq!(q.duration, 159_478);
    }

    #[test]
    fn prefer_the_players_recording_over_another_popular_edition() {
        let q = query();
        let mut hits = [
            hit(Source::QQMusic, 169_000),
            hit(Source::Netease, 170_000),
            hit(Source::Lrclib, 159_000),
        ];
        let reference = agreed(&q, &hits);
        assert_eq!(reference, Some(q.duration));
        reconcile(&q, &mut hits, reference);
        assert_eq!(hits[0].source, Source::Lrclib);
        assert!(hits[1..].iter().all(|h| h.grade < Grade::Low));
    }

    #[test]
    fn reject_split_votes_unrelated_credits_previews_and_other_editions() {
        let q = query();
        let mut hits = [
            hit(Source::QQMusic, 169_000),
            hit(Source::Netease, 169_100),
            hit(Source::Lrclib, 150_000),
            hit(Source::Musixmatch, 150_080),
        ];
        assert_eq!(agreed(&q, &hits), None);
        hits.reverse();
        assert_eq!(agreed(&q, &hits), None);
        let mut hits = [
            hit(Source::QQMusic, 169_000),
            hit(Source::Netease, 169_000),
            hit(Source::Lrclib, 169_000),
            hit(Source::Kugou, 30_000),
            hit(Source::Musixmatch, 30_000),
        ];
        hits[1].title.push_str(" (Live)");
        hits[2].artists[0] = "Other".into();
        assert_eq!(agreed(&q, &hits), None);
        assert_eq!(agreed(&Query { duration: 0, ..q }, &hits), None);
    }
}
