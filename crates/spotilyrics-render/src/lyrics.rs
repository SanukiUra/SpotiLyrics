//! Shared mobile lyrics layout. Playback time drives the mask, the monotonic
//! presentation time drives interruption-safe layout and line transitions.
use super::{Label, Paint, Rect, Role, Scene, Sweep, Typography};
use spotilyrics_anim::{
    Dots, Spring, blur_progress, blur_radius, breathing_ms, follow, words::PreparedSheet,
};
use spotilyrics_core::{Row, Sheet};
// Android RenderEffect takes a Skia radius in physical pixels. Core Image
// receives a radius in points after the page applies its 0.23 scale.
fn blur_sigma(radius: f32, dpi: f32, android: bool) -> f32 {
    if radius <= 0. {
        0.
    } else if android {
        radius * 0.577_35 + 0.5
    } else {
        radius * dpi * 0.23
    }
}
#[derive(Clone, Copy, Debug)]
pub struct LyricsStyle {
    pub unit: f32,
    pub font_scale: f32,
    pub blur_scale: f32,
    pub tablet: bool,
    pub translations: bool,
    pub advanced: bool,
    pub syllables: bool,
    pub anchor: Option<f32>,
    pub traditional: bool,
}
impl Default for LyricsStyle {
    fn default() -> Self {
        Self {
            unit: 1.,
            font_scale: 1.,
            blur_scale: 1.,
            tablet: false,
            translations: true,
            advanced: true,
            syllables: true,
            anchor: None,
            traditional: false,
        }
    }
}
impl LyricsStyle {
    fn sizes(self) -> [f32; 3] {
        // UseIOSNativeLyricsView is an alias for NativeLyricsViewActive
        // in MainLyricsLine and includes the Android native renderer.
        let sizes = if self.tablet {
            [48., 27., 32.]
        } else {
            [34., 19., 22.]
        };
        sizes.map(|s| s * self.unit * self.font_scale)
    }
}
#[derive(Clone, Copy, Default)]
struct Measured {
    top: f32,
    height: f32,
    primary: f32,
    translation: f32,
    backing: f32,
    width: f32,
    at: i64,
    end: i64,
    interlude: Option<Interlude>,
    gap: f64,
}
/// An interlude occupies its own position *before* the upcoming row, even
/// during the half second in which the breathing indicator is invisible.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
enum Focus {
    #[default]
    Before,
    Line(usize),
    Interlude(usize),
}
impl Focus {
    fn index(self) -> usize {
        match self {
            Self::Before => 0,
            Self::Line(i) | Self::Interlude(i) => i,
        }
    }
    fn blur_level(self, row: usize) -> usize {
        let i = self.index();
        match self {
            Self::Interlude(_) if row < i => i - row,
            Self::Interlude(_) => row - i + 1,
            _ if row < i => i - row + 1,
            _ => row - i,
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Transition {
    previous: Focus,
    current: Focus,
    changed: f64,
    gap: f64,
    target: f32,
    lift: f32,
    advanced: bool,
}
impl Transition {
    fn elapsed(self, time: f64) -> f64 {
        (time - self.changed) * 1000.
    }
    fn presentation(self, i: usize, from: f32, time: f64) -> f32 {
        let t = self.elapsed(time);
        let (delay, lift) = match self.current {
            Focus::Interlude(next) => (1 + i.saturating_sub(next), i < next),
            _ => (i.abs_diff(self.current.index()), false),
        };
        let p = follow(t, delay.min(9), self.gap, self.advanced) as f32;
        let mut position = from + (self.target - from) * p;
        if lift {
            let progress = if self.advanced {
                p
            } else {
                1. - (1. - (t / 500.).clamp(0., 1.) as f32).powi(3)
            };
            position -= self.lift * progress;
        }
        position
    }
}
#[derive(Clone, Copy)]
struct Browse {
    offset: f32,
    release_at: f64,
}
impl Browse {
    fn mix(self, time: f64) -> f32 {
        let t = (time - self.release_at).max(0.);
        (1. - spotilyrics_anim::critical(t, 0.58)) as f32
    }
}
#[derive(Default)]
pub struct LyricsView {
    layout: Vec<Measured>,
    key: Option<LayoutKey>,
    transition: Transition,
    from: Vec<f32>,
    last_ms: Option<i64>,
    browse: Option<Browse>,
    scroll_bounds: (f32, f32),
    last_offset: f32,
    writer: String,
}
#[derive(PartialEq)]
struct LayoutKey {
    width: f32,
    height: f32,
    sizes: [f32; 3],
    translations: bool,
    advanced: bool,
    syllables: bool,
    lines: usize,
    traditional: bool,
    anchor: Option<f32>,
}
#[derive(Clone)]
pub struct LineHit {
    pub rect: Rect,
    pub seek_ms: u64,
    pub labels: std::ops::Range<usize>,
}
#[derive(Clone, Copy)]
pub struct Viewport {
    pub area: Rect,
    pub ms: i64,
    pub style: LyricsStyle,
}
fn bounds(row: &Row) -> (i64, i64) {
    row.backing_row.as_ref().map_or((row.start, row.end), |b| {
        (b.start.min(row.start), b.end.max(row.end))
    })
}
#[derive(Clone, Copy, Debug)]
pub struct Interlude {
    start: i64,
    next: i64,
    pub switch: i64,
    advanced: bool,
}
impl Interlude {
    /// Shared by the full view and the floating host. The backing vocal
    /// may continue past the last word or start before the next lead.
    pub fn before(sheet: &Sheet, index: usize, advanced: bool, syllables: bool) -> Option<Self> {
        let row = sheet.rows.get(index)?;
        let prev = index.checked_sub(1).map(|i| &sheet.rows[i]);
        let start = prev.map_or(0, |r| bounds(r).1);
        let next = bounds(row).0;
        if (prev.is_some() && start <= 0) || next.saturating_sub(start) <= 5000 {
            return None;
        }
        Some(Self {
            start,
            next,
            switch: switch_time(row, prev, 0.2, advanced, syllables),
            advanced,
        })
    }
    pub fn contains(self, ms: i64) -> bool {
        self.start <= ms && ms < self.switch
    }
    pub fn dots(self, ms: i64) -> Option<Dots> {
        breathing_ms(self.start, self.next, self.switch, ms, self.advanced)
            .filter(|d| d.opacity > 0.)
    }
}

/// The entire 52 × 13 group scales around a fixed center. In particular,
/// the spacing and the dot diameters must breathe in unison.
pub fn paint_dots(scene: &mut Scene<'_>, center: (f32, f32), unit: f32, dots: Dots, color: u32) {
    let scale = unit * dots.scale as f32;
    let side = 13. * scale;
    for (i, light) in dots.lights.iter().enumerate() {
        let x = center.0 + (i as f32 - 1.) * 19.5 * scale;
        scene.tinted(
            Rect::new(x - side * 0.5, center.1 - side * 0.5, side, side),
            Paint::White,
            side * 0.5,
            (dots.opacity * light) as f32,
            color,
        );
    }
}
fn switch_time(
    row: &Row,
    previous: Option<&Row>,
    gap: f64,
    advanced: bool,
    syllables: bool,
) -> i64 {
    let (start, _) = bounds(row);
    if !syllables || row.timing.is_empty() {
        return start;
    }
    if !advanced {
        return (start - 650).max(0);
    }
    if let Some(prev) = previous
        && start - bounds(prev).1 < -323
    {
        return start - 250;
    }
    // Non-iOS path in PrepareLyricsForAppleMusicNativeTimeline and
    // GetAppleMusicLineChangeAdvanceMilliseconds. The +250 timeline offset
    // is also applied to the playhead, so the two offset terms cancel.
    let advance = (Spring::line(gap).settle_ms() as i64 - 100).max(1);
    (start - advance).max(0)
}
impl LyricsView {
    pub fn reset(&mut self) {
        *self = Self::default()
    }
    pub fn seek(&mut self) {
        self.last_ms = None;
        self.browse = None;
    }
    pub fn browsing(&self) -> bool {
        self.browse.is_some()
    }
    /// Presentation-time work still due while the playback clock is stopped.
    /// A stationary browse needs exactly one wakeup to begin its return.
    pub fn next_update(&self, time: f64) -> Option<std::time::Duration> {
        self.last_ms?;
        let t = self.transition;
        let follow_ms = if t.advanced {
            Spring::line(t.gap).settle_ms() + 9 * 50
        } else {
            580 + 9 * 42
        };
        if t.elapsed(time) < follow_ms.max(Spring::VOCALS_IN.settle_ms()) as f64 {
            return Some(std::time::Duration::ZERO);
        }
        self.browse
            .map(|b| std::time::Duration::from_secs_f64((b.release_at - time).max(0.)))
    }
    pub fn follow(&mut self, time: f64) {
        if let Some(browse) = &mut self.browse {
            browse.release_at = browse.release_at.min(time);
        }
    }
    /// The browse offset is in document coordinates. A new active line
    /// during the reading interval cannot pull the page out of the user's hand.
    pub fn scroll(&mut self, dy: f32, time: f64) {
        if self.layout.is_empty() || !dy.is_finite() || dy == 0. {
            return;
        }
        let start = self
            .browse
            .filter(|b| time <= b.release_at)
            .map_or(self.last_offset, |b| b.offset);
        let (low, high) = self.scroll_bounds;
        self.browse = Some(Browse {
            offset: (start + dy).clamp(low, high),
            release_at: time + 3.5,
        });
    }
    fn measure(&mut self, fonts: &mut Typography, sheet: &Sheet, v: Viewport) {
        let s = v.style;
        let [main, tr, bg] = s.sizes();
        let key = LayoutKey {
            width: v.area.w,
            height: v.area.h,
            sizes: s.sizes(),
            translations: s.translations,
            advanced: s.advanced,
            syllables: s.syllables,
            lines: sheet.rows.len(),
            traditional: s.traditional,
            anchor: s.anchor,
        };
        if self.key.as_ref() == Some(&key) {
            return;
        }
        self.key = Some(key);
        self.layout.clear();
        let mut y = 0.;
        let u = s.unit * s.font_scale;
        for (i, line) in sheet.rows.iter().enumerate() {
            let prev = i.checked_sub(1).map(|j| &sheet.rows[j]);
            let (start, end) = bounds(line);
            let gap = prev.map_or(0.2, |prev| {
                let end = bounds(prev).1;
                if end <= 0 || start - end > 5000 {
                    0.2
                } else {
                    (start - end).max(0) as f64 / 1000.
                }
            });
            let at = switch_time(line, prev, gap, s.advanced, s.syllables)
                .max(self.layout.last().map_or(0, |p| p.at));
            let duet = line.right
                || prev.is_some_and(|p| p.right)
                || sheet.rows.get(i + 1).is_some_and(|p| p.right);
            let width = (v.area.w - if duet { 40. * s.unit } else { 0. }).max(1.);
            let primary = fonts.height(&line.text, Role::Lyric, main, width);
            let translation = if s.translations && !line.trans.is_empty() {
                // Preserve the translation label's extra leading. Android's
                // native compact and large layouts use 1.15 and 1.25 line
                // height respectively. Center the ink within that leading.
                let extra = if !cfg!(target_os = "android") {
                    0.
                } else if s.tablet {
                    0.25
                } else {
                    0.15
                };
                fonts.height(&line.trans, Role::Translation, tr, width) + tr * extra
            } else {
                0.
            };
            let backing = if !line.backing.is_empty() {
                fonts.height(&line.backing, Role::Backing, bg, width)
            } else {
                0.
            };
            let height = primary
                + 10. * u
                + if translation > 0. {
                    translation + 10. * u
                } else {
                    4. * main / 34.
                }
                + if backing > 0. { backing + 15. * u } else { 0. };
            self.layout.push(Measured {
                top: y,
                height,
                primary,
                translation,
                backing,
                width,
                at,
                end,
                interlude: Interlude::before(sheet, i, s.advanced, s.syllables),
                gap,
            });
            y += height + 15. * main / 34.;
        }
        self.writer.clear();
        if !sheet.writer.trim().is_empty() {
            self.writer.push_str(if s.traditional {
                "創作者："
            } else {
                "创作者："
            });
            self.writer.push_str(sheet.writer.trim());
            let height = fonts.height(&self.writer, Role::Translation, 21. * u, v.area.w);
            let last = self.layout.last().copied().unwrap_or_default();
            self.layout.push(Measured {
                top: y,
                height: height + 10. * u,
                primary: height,
                width: v.area.w,
                at: if last.end > last.at {
                    last.end
                } else {
                    i64::MAX
                },
                gap: 0.2,
                ..Default::default()
            });
        }
        let center = v.area.y + 0.45 * v.area.h;
        let end = self.layout.last().map_or(0., |row| row.top + row.height);
        self.scroll_bounds = (center - end, center);
        self.browse = None;
        self.from.resize(self.layout.len(), 0.);
        self.last_ms = None;
    }
    pub fn paint<'a>(
        &mut self,
        scene: &mut Scene<'a>,
        fonts: &mut Typography,
        sheet: &'a PreparedSheet,
        v: Viewport,
    ) -> Vec<LineHit> {
        if sheet.rows.is_empty() {
            return vec![];
        }
        self.measure(fonts, sheet, v);
        let Viewport {
            area: a,
            ms,
            style: s,
        } = v;
        let time = scene.time;
        let next = self.layout.partition_point(|r| r.at <= ms);
        let focus = if self
            .layout
            .get(next)
            .and_then(|m| m.interlude)
            .is_some_and(|gap| gap.contains(ms))
        {
            Focus::Interlude(next)
        } else {
            next.checked_sub(1).map_or(Focus::Before, Focus::Line)
        };
        let index = focus.index();
        let row = self.layout[index];
        let u = s.unit * s.font_scale;
        let lift = 66. * u;
        let dot_top = s
            .anchor
            .map_or(a.y + 82. * s.unit, |center| center - 6.5 * u)
            .clamp(a.y, a.y + (a.h - 13. * u).max(0.));
        let mut target = if matches!(focus, Focus::Interlude(_)) {
            // Reserve the full line *before* the first dot becomes visible.
            // Older rows are separately lifted by DotHeight in presentation().
            dot_top + lift - 15. * s.unit - row.top
        } else {
            let anchor = s
                .anchor
                .map_or(67. * s.unit, |center| center - a.y - row.height * 0.5);
            a.y + anchor.clamp(0., (a.h - row.height).max(0.)) - row.top
        };
        // When a wrapped verse exceeds the entire viewport follow the shaped
        // baseline of the singing cluster. Keep a stable font size throughout.
        if focus == Focus::Line(index)
            && row.height > a.h
            && let Some(line) = sheet.rows.get(index)
            && let Some(syllable) = line.timing.iter().rev().find(|t| t[2] <= ms)
            && let Some(byte) = spotilyrics_core::byte_at_utf16(&line.text, syllable[0] as usize)
        {
            let paragraph = fonts.shape(&line.text, Role::Lyric, s.sizes()[0], Some(row.width));
            if let Some(g) = paragraph.glyphs.iter().find(|g| g.end > byte) {
                target -= (g.baseline - a.h * 0.56).clamp(0., row.height - a.h);
            }
        }
        let snap = self.last_ms.is_none_or(|t| ms < t - 180 || ms > t + 900);
        self.last_ms = Some(ms);
        if snap || focus != self.transition.current || target != self.transition.target {
            let prev = self.transition;
            for (i, from) in self.from.iter_mut().enumerate() {
                *from = if snap {
                    target
                } else {
                    prev.presentation(i, *from, time)
                };
            }
            self.transition = Transition {
                previous: if snap || prev.current == focus {
                    focus
                } else {
                    prev.current
                },
                current: focus,
                lift,
                changed: if snap { time - 4. } else { time },
                gap: row.gap,
                target,
                advanced: s.advanced,
            };
        }
        let elapsed = self.transition.elapsed(time);
        let previous = self.transition.previous;
        let reading = self.browse.map_or(0., |b| b.mix(time));
        if reading <= 0. {
            self.browse = None;
        }
        // The breathing timeline ends one pulling delay after the next
        // line's visual switch. Keep its tail, unless we seek or browse.
        let dots_before = match (focus, previous) {
            (Focus::Interlude(i), _) => Some(i),
            (Focus::Line(i), Focus::Interlude(j)) if i == j => Some(i),
            _ => None,
        };
        if reading == 0.
            && let Some(i) = dots_before
            && let Some(dots) = self.layout[i].interlude.and_then(|gap| gap.dots(ms))
        {
            let center_y = dot_top + 6.5 * u;
            let unit = u.min(a.w / (52. * 1.13));
            let radius = 6.5 * unit * dots.scale as f32;
            let margin = 26. * unit;
            let center_x = if sheet.rows[i].right {
                a.x + a.w - margin
            } else {
                a.x + margin
            };
            // Playback clocks can jump or run faster than wall time. Do not
            // expose the dots until the actual two bounding rows clear them.
            let top =
                |j: usize| self.layout[j].top + self.transition.presentation(j, self.from[j], time);
            let upper = i
                .checked_sub(1)
                .map_or(a.y, |j| top(j) + self.layout[j].height);
            if upper.max(a.y) <= center_y - radius && top(i).min(a.y + a.h) >= center_y + radius {
                paint_dots(scene, (center_x, center_y), unit, dots, 0xffffff);
            }
        }
        let [primary, translation, backing] = s.sizes();
        let mut hits = Vec::new();
        let q = blur_progress(elapsed) as f32;
        let plus = scene.material.plus_lighter;
        let gradient = [
            50. * s.unit,
            if s.anchor.is_none() { 200. } else { 100. } * s.unit,
        ];
        // MainLyricsLine uses a separate Android branch for these opacities.
        let android = cfg!(target_os = "android");
        let inactive_translation = if android {
            if plus { 0.23 } else { 0.3 }
        } else {
            0.2
        };
        let idle = if plus && !android {
            0.175
        } else {
            inactive_translation
        };
        let pending = if plus { 0.3 } else { 0.42 };
        let singing = if plus && android { 0.6 } else { 0.7 };
        let lerp = |a: f32, b: f32, k: f32| a + (b - a) * k;
        for (i, geom) in self.layout.iter().enumerate() {
            let live = self.transition.presentation(i, self.from[i], time);
            let shift = self.browse.map_or(live, |b| lerp(live, b.offset, reading));
            if i == index {
                self.last_offset = shift;
            }
            let y = geom.top + shift;
            if y + geom.height + 32. * u < a.y || y - 32. * u > a.y + a.h {
                continue;
            }

            let on = focus == Focus::Line(i);
            let prev = previous == Focus::Line(i) && !on;
            let keep = prev && geom.end > ms;
            let fade = (elapsed / 150.).clamp(0., 1.) as f32;
            let state = if on && focus == previous {
                1.
            } else if on {
                fade
            } else if prev {
                1. - fade
            } else {
                0.
            };
            let radius = lerp(
                blur_radius(previous.blur_level(i)) as f32,
                blur_radius(focus.blur_level(i)) as f32,
                q,
            );
            // Browsing controls position and legibility only. Playback time
            // still owns the vocal, translation and credit highlights.
            let sigma = if keep {
                0.
            } else {
                blur_sigma(radius * s.blur_scale, s.unit, android) * (1. - reading)
            };
            let Some(line) = sheet.rows.get(i) else {
                let mut writer = Label::new(
                    self.writer.clone(),
                    Rect::new(a.x, y + 5. * u, a.w, geom.primary),
                    21. * u,
                    lerp(if android && plus { 0.23 } else { 0.3 }, 1., state),
                )
                .role(Role::Translation);
                writer.unit = s.unit;
                writer.clip = Some(a);
                writer.fade = gradient;
                writer.blur = if self.layout[i - 1].end <= 0 {
                    0.
                } else {
                    sigma
                };
                writer.scale = lerp(0.98, 1., state);
                scene.labels.push(writer);
                continue;
            };
            let x = if line.right {
                a.x + a.w - geom.width
            } else {
                a.x
            };
            let hit = Rect::new(x, y, geom.width, geom.height);
            let first = scene.labels.len();
            let mut top = y + 5. * u;
            let push = |label: &mut Label<'_>| {
                let bleed = 25. * s.unit;
                label.clip = Some(Rect::new(a.x - bleed, a.y, a.w + 2. * bleed, a.h));
                label.unit = s.unit;
                label.fade = gradient;
                label.right = line.right;
                label.blur = sigma;
            };
            let mut main = Label::new(
                &line.text,
                Rect::new(x, top, geom.width, geom.primary),
                primary,
                lerp(idle, 1., state),
            )
            .role(Role::Lyric);
            // The Android timed-word host centers the label in its
            // padded native content view independently of the translation.
            if android {
                main.rect.y += primary / 16.;
            }
            push(&mut main);
            main.scale = lerp(0.98, 1., state);
            if (on || keep || prev && elapsed < 300.) && s.syllables && !line.timing.is_empty() {
                main.sweep = Sweep::at(line, ms);
                if main.sweep.is_some() {
                    main.alpha = lerp(idle, pending, state);
                    main.highlight = if on || keep {
                        1.
                    } else {
                        lerp(1., idle, (elapsed / 300.) as f32)
                    };
                    main.poses = sheet.poses(i, ms, (!on && !keep).then_some(elapsed));
                }
            }
            scene.labels.push(main);
            top += geom.primary;
            if geom.backing > 0. {
                let reveal = if on {
                    Spring::VOCALS_IN.progress(elapsed / 1000.)
                } else if prev {
                    1. - Spring::VOCALS_OUT.progress(elapsed / 1000.)
                } else {
                    0.
                } as f32;
                top += 15. * u;
                let mut bg = Label::new(
                    &line.backing,
                    Rect::new(x, top + 7. * u * (1. - reveal), geom.width, geom.backing),
                    backing,
                    if plus { 0.175 } else { 95. / 255. },
                )
                .role(Role::Backing);
                push(&mut bg);
                bg.scale = 0.9 + 0.1 * reveal;
                bg.highlight = if plus { 0.319375 } else { 0.66 };
                if let Some(b) = line.backing_row.as_deref()
                    && on
                    && s.syllables
                {
                    bg.sweep = Sweep::at(b, ms);
                    bg.poses = sheet.backing_poses(i, ms);
                } else if on {
                    bg.alpha = bg.highlight
                }
                scene.labels.push(bg);
                top += geom.backing;
            }
            if geom.translation > 0. {
                top += 7. * u;
                let mut tr = Label::new(
                    &line.trans,
                    Rect::new(x, top, geom.width, geom.translation),
                    translation,
                    lerp(inactive_translation, singing, state),
                )
                .role(Role::Translation);
                push(&mut tr);
                tr.scale = lerp(0.98, 1., state);
                scene.labels.push(tr)
            }
            hits.push(LineHit {
                rect: hit,
                seek_ms: line.start.max(0) as u64,
                labels: first..scene.labels.len(),
            });
        }
        hits
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paused_browsing_sleeps_then_runs_the_return_spring() {
        use std::time::Duration;
        let mut view = LyricsView::default();
        assert_eq!(view.next_update(0.), None);
        view.last_ms = Some(1000);
        assert_eq!(view.next_update(0.1), Some(Duration::ZERO));
        assert_eq!(view.next_update(3.), None);
        view.browse = Some(Browse {
            offset: 80.,
            release_at: 6.5,
        });
        assert_eq!(view.next_update(3.), Some(Duration::from_millis(3500)));
        assert_eq!(view.next_update(6.51), Some(Duration::ZERO));
        view.follow(4.);
        assert_eq!(view.next_update(4.), Some(Duration::ZERO));
    }
    fn bridge() -> Sheet {
        Sheet {
            rows: vec![
                Row {
                    text: "上一行歌词，和声在最后一个字之后才结束".into(),
                    trans: "The backing vocal ends after the last word".into(),
                    backing: "和声".into(),
                    backing_row: Some(Box::new(Row {
                        start: 1800,
                        end: 3000,
                        ..Default::default()
                    })),
                    start: 1000,
                    end: 2600,
                    timing: vec![[0, 1, 1000, 1600, 0]],
                    ..Default::default()
                },
                Row {
                    text: "下一句".into(),
                    start: 11000,
                    end: 13000,
                    timing: vec![[0, 1, 11000, 2000, 0]],
                    trans: "Next line".into(),
                    right: true,
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
    }
    #[test]
    fn intro_and_gap_require_more_than_five_seconds_of_silence() {
        let mut s = bridge();
        let gap = Interlude::before(&s, 1, true, true).unwrap();
        assert!(!gap.contains(2999));
        assert!(gap.contains(3000));
        assert!(gap.dots(3600).is_none());
        assert!(gap.dots(3601).is_some());
        assert!(gap.switch < 11000);
        assert!(!gap.contains(gap.switch));
        assert_eq!(Interlude::before(&s, 1, true, false).unwrap().switch, 11000);
        s.rows[1].start = 8000;
        assert!(Interlude::before(&s, 1, true, true).is_none());
        s.rows[1].start += 1;
        assert!(Interlude::before(&s, 1, true, true).is_some());
        s.rows.remove(0);
        assert!(Interlude::before(&s, 0, true, true).unwrap().contains(0));
        s.rows[0].start = 5000;
        assert!(Interlude::before(&s, 0, true, true).is_none());
    }
    #[test]
    fn interlude_has_its_own_space_through_entry_exit_browsing_and_seek() {
        let sheet = PreparedSheet::from(bridge());
        let mut fonts = Typography::default();
        for tablet in [false, true] {
            for advanced in [false, true] {
                for translations in [true, false] {
                    for font_scale in [0.65, 1., 1.5] {
                        let area = Rect::new(30., 40., if tablet { 520. } else { 321. }, 535.);
                        let style = LyricsStyle {
                            tablet,
                            advanced,
                            translations,
                            font_scale,
                            anchor: tablet.then_some(290.),
                            ..Default::default()
                        };
                        let mut view = LyricsView::default();
                        let mut render = |view: &mut LyricsView, ms, time| {
                            let mut scene = Scene {
                                time,
                                ..Default::default()
                            };
                            let hits = view.paint(
                                &mut scene,
                                &mut fonts,
                                &sheet,
                                Viewport { area, ms, style },
                            );
                            if !scene.shapes.is_empty() {
                                assert_eq!(scene.shapes.len(), 3);
                                let dot = scene.shapes[1].rect;
                                assert!(
                                    (dot.x + dot.w * 0.5 - (area.x + area.w - 26. * font_scale))
                                        .abs()
                                        < 0.01
                                );
                                for hit in &hits {
                                    assert!(
                                        hit.rect.y + hit.rect.h <= dot.y
                                            || hit.rect.y >= dot.y + dot.h,
                                        "{ms}ms {style:?} dot {dot:?} vs row {:?}",
                                        hit.rect
                                    );
                                }
                            }
                            (scene, hits)
                        };
                        let old_y = render(&mut view, 2500, 2.5).1[0].rect.y;
                        let switch = view.layout[1].at;
                        for ms in (2520..=11700).step_by(16) {
                            let (scene, hits) = render(&mut view, ms, ms as f64 / 1000.);
                            if ms < 3600 || ms > switch + 55 {
                                assert!(scene.shapes.is_empty());
                            }
                            if (3550..switch).contains(&ms) {
                                assert_eq!(view.transition.current, Focus::Interlude(1));
                                assert!(hits[0].rect.y < old_y - 1.);
                                assert!(
                                    scene
                                        .labels
                                        .iter()
                                        .all(|l| l.blur > 0. && l.alpha < 0.4 && l.sweep.is_none())
                                );
                            }
                            if (3650..switch).contains(&ms) {
                                assert_eq!(scene.shapes.len(), 3);
                            }
                        }
                        assert_eq!(view.transition.current, Focus::Line(1));
                        view.seek();
                        let (a, hits) = render(&mut view, 5300, 12.);
                        let (b, later) = render(&mut view, 5300, 13.);
                        assert_eq!(a.shapes.len(), 3);
                        assert_eq!(a.shapes[0].rect.w, b.shapes[0].rect.w);
                        assert_eq!(hits[0].rect.y, later[0].rect.y);
                        view.scroll(115., 13.1);
                        let (browsing, _) = render(&mut view, 5300, 13.2);
                        assert!(browsing.shapes.is_empty());
                        assert!(browsing.labels.iter().all(|l| l.blur == 0.));
                        assert_eq!(render(&mut view, 5300, 17.8).0.shapes.len(), 3);
                    }
                }
            }
        }
    }
    #[test]
    fn skia_and_core_image_use_different_blur_units() {
        assert_eq!(blur_sigma(0., 2.5, true), 0.);
        assert!((blur_sigma(7., 1., true) - 4.54145).abs() < 0.0001);
        assert_eq!(blur_sigma(7., 1., true), blur_sigma(7., 2.5, true));
        assert!((blur_sigma(7., 2., false) - 3.22).abs() < 0.0001);
    }
    #[test]
    fn browsing_keeps_playback_colors_and_word_progress_even_across_lines() {
        let sheet = PreparedSheet::from(Sheet {
            rows: (0..3)
                .map(|i| {
                    let start = i * 2000;
                    Row {
                        text: format!("Verse {i}"),
                        trans: format!("Translation {i}"),
                        start,
                        end: start + 2000,
                        timing: vec![[0, 5, start, start + 1800, 0]],
                        ..Default::default()
                    }
                })
                .collect(),
            writer: "Writer".into(),
            ..Default::default()
        });
        let mut fonts = Typography::default();
        for plus in [false, true] {
            let mut view = LyricsView::default();
            let mut frame = |view: &mut LyricsView, time, ms| {
                let mut scene = Scene {
                    time,
                    ..Default::default()
                };
                scene.material.plus_lighter = plus;
                view.paint(
                    &mut scene,
                    &mut fonts,
                    &sheet,
                    Viewport {
                        area: Rect::new(0., 0., 500., 820.),
                        ms,
                        style: LyricsStyle {
                            anchor: Some(350.),
                            ..Default::default()
                        },
                    },
                );
                scene
            };
            let initial = frame(&mut view, 0., 700);
            view.scroll(-50., 0.1);
            let paused = frame(&mut view, 0.2, 700);
            assert_ne!(paused.labels[0].rect.y, initial.labels[0].rect.y);
            assert_eq!(paused.labels.len(), 7);
            for (a, b) in paused.labels.iter().zip(&initial.labels) {
                assert_eq!(
                    (a.alpha, a.highlight, a.sweep),
                    (b.alpha, b.highlight, b.sweep)
                );
                assert_eq!(a.blur, 0.);
            }
            view.scroll(25., 0.3);
            for (time, ms, i) in [(0.6, 1100, 0), (1.9, 2400, 1), (2.3, 2800, 1)] {
                let scene = frame(&mut view, time, ms);
                assert!(view.browsing());
                let active = &scene.labels[2 * i];
                assert_eq!(active.sweep, Sweep::at(&sheet.rows[i], ms));
                assert!(active.alpha < active.highlight);
                assert!(
                    scene.labels[4..]
                        .iter()
                        .all(|l| l.alpha < 0.4 && l.sweep.is_none())
                );
            }
        }
    }
    #[test]
    fn browse_releases_from_exact_position_even_if_song_advances() {
        let mut fonts = Typography::default();
        let sheet = PreparedSheet::from(Sheet {
            rows: (0..16)
                .map(|i| Row {
                    text: format!("Line {i}"),
                    start: i * 2000,
                    end: i * 2000 + 1950,
                    ..Default::default()
                })
                .collect(),
            writer: "Test".into(),
            ..Default::default()
        });
        let mut view = LyricsView::default();
        let mut frame = |view: &mut LyricsView, time, ms| {
            let mut scene = Scene {
                time,
                ..Default::default()
            };
            view.paint(
                &mut scene,
                &mut fonts,
                &sheet,
                Viewport {
                    area: Rect::new(12., 40., 350., 420.),
                    ms,
                    style: LyricsStyle::default(),
                },
            );
            scene
        };
        frame(&mut view, 0., 0);
        view.scroll(-110., 0.1);
        let a = frame(&mut view, 0.2, 100);
        let before = view.last_offset;
        assert!(view.browsing());
        assert!(a.labels.iter().all(|l| l.blur == 0.));
        frame(&mut view, 3.59, 6300);
        assert!((view.last_offset - before).abs() < 0.01);
        frame(&mut view, 3.7, 6400);
        assert!(view.last_offset < before);
        let b = frame(&mut view, 4.6, 7000);
        assert!(!view.browsing());
        assert!(b.labels.iter().any(|l| l.blur > 0.));
        let last = frame(&mut view, 35., 33000);
        assert!(
            last.labels
                .iter()
                .any(|l| l.content == "创作者：Test" && l.alpha > 0.99)
        );
        view.scroll(1e6, 35.1);
        view.seek();
        assert!(!view.browsing());
    }
}
