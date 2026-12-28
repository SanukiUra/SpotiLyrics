//! Synchronized compact lyrics for an always-on-top host surface.
use crate::{prefs::Prefs, ui::Frame};
use spotilyrics_anim::words::PreparedSheet;
use spotilyrics_core::Session;
use spotilyrics_render::{
    Label, Rect, Role, Scene, Sweep,
    lyrics::{Interlude, paint_dots},
};

pub fn logical_height(p: &Prefs) -> f32 {
    (p.overlay_size as f32 * if p.second_line { 2.48 } else { 1.55 } + 24.).ceil()
}

pub fn scene<'a>(
    session: &'a Session,
    sheet: &'a PreparedSheet,
    p: &Prefs,
    frame: Frame,
) -> Scene<'a> {
    let mut scene = Scene {
        time: frame.time,
        transparent: true,
        continuous: session.playing,
        ..Default::default()
    };
    scene.material.plus_lighter = false;
    let u = frame.dpi;
    let (w, h) = (frame.size.0 as f32, frame.size.1 as f32);
    let font = p.overlay_size as f32 * u;
    let ms = p.at(frame.pos);
    let mut active = sheet.active(ms);
    let next = active.map_or(0, |i| i + 1);
    let gap = Interlude::before(sheet, next, p.advanced, p.words);
    let breathing = gap.filter(|gap| gap.contains(ms));
    if gap.is_some_and(|gap| ms >= gap.switch) {
        active = Some(next);
    }
    let row = active.and_then(|i| sheet.rows.get(i));
    let title = row.map_or_else(
        || {
            if session.track.title.is_empty() {
                "等待本机播放器"
            } else {
                session.track.title.as_str()
            }
        },
        |r| r.text.as_str(),
    );
    let second = if p.second_line && breathing.is_some() {
        sheet.rows[next].text.clone()
    } else if p.second_line {
        row.filter(|r| p.translation && !r.trans.is_empty())
            .map(|r| r.trans.clone())
            .or_else(|| {
                sheet
                    .rows
                    .get(active.map_or(0, |i| i + 1))
                    .map(|r| r.text.clone())
            })
            .unwrap_or_else(|| session.track.artists.join(" / "))
    } else {
        String::new()
    };
    let pad = 18. * u;
    let width = (w - pad * 2.).max(1.);
    let first_h = font * 1.52;
    let second_h = if second.is_empty() { 0. } else { font * 0.96 };
    let top = (h - first_h - second_h) * 0.5;
    let style = p.overlay_style(u);
    // Leave room for the outer stroke at each end of a marquee.
    let extra = (style.stroke_width + u).min(pad);
    let clip = Rect::new(pad - extra, 0., width + 2. * extra, h);
    let elapsed = row.map_or(frame.time, |r| (ms - r.start).max(0) as f64 / 1000.);
    if let Some(gap) = breathing {
        if let Some(dots) = gap.dots(ms) {
            paint_dots(
                &mut scene,
                (w * 0.5, top + first_h * 0.5),
                (font / 34.).min(width / 59.),
                dots,
                style.color,
            );
        }
    } else {
        let mut label =
            Label::new(title, Rect::new(pad, top, width, first_h), font, 1.).role(Role::Lyric);
        label.style = style;
        label.clip = Some(clip);
        label.unit = u;
        label.strip = true;
        label.center = true;
        label.marquee = Some(elapsed);
        if let (Some(index), Some(r)) = (active, row.filter(|r| p.words && !r.timing.is_empty())) {
            label.sweep = Sweep::at(r, ms);
            label.alpha = 0.42;
            label.poses = sheet.poses(index, ms, None);
        }
        scene.labels.push(label);
    }
    if !second.is_empty() {
        let mut tr = Label::new(
            second,
            Rect::new(pad, top + first_h, width, second_h),
            font * 0.66,
            0.73,
        )
        .role(Role::Translation);
        tr.style = style;
        tr.clip = Some(clip);
        tr.unit = u;
        tr.strip = true;
        tr.center = true;
        tr.marquee = Some(elapsed);
        scene.labels.push(tr);
    }
    scene
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interlude_does_not_keep_the_previous_line_lit() {
        let sheet = spotilyrics_lyrics::parse(
            "[1]Day(100,950)\n[1]Night(11000,800)",
            Some("[00:00.1]白天"),
        )
        .unwrap()
        .into();
        let session = Session::default();
        let mut prefs = Prefs::default();
        let frame = || Frame {
            pos: 5300,
            time: 5.3,
            dpi: 1.,
            size: (560, 100),
        };
        let s = scene(&session, &sheet, &prefs, frame());
        assert_eq!(s.shapes.len(), 3);
        assert_eq!(s.labels.len(), 1);
        assert_eq!(s.labels[0].content, "Night");
        prefs.second_line = false;
        assert!(scene(&session, &sheet, &prefs, frame()).labels.is_empty());
    }
    #[test]
    fn same_clock_and_fallback() {
        let sheet = spotilyrics_lyrics::parse(
            "[1]Day(100,450)light(550,650)\n[1]Night(1400,700)",
            Some("[00:00.1]白天"),
        )
        .unwrap()
        .into();
        let mut p = Prefs {
            offset: 100,
            overlay_text_color: 0x7eff44,
            overlay_stroke_color: 0x102e30,
            overlay_stroke_width: 16,
            ..Default::default()
        };
        let session = Session::default();
        let draw = |p: &Prefs| {
            scene(
                &session,
                &sheet,
                p,
                Frame {
                    pos: 0,
                    time: 0.,
                    dpi: 1.,
                    size: (560, 100),
                },
            )
        };
        let s = draw(&p);
        assert!(s.transparent);
        assert!(
            s.shapes.is_empty(),
            "the compositor owns the entire background"
        );
        assert!(s.labels[0].sweep.is_some());
        assert_eq!(s.labels[1].content, "白天");
        assert!(s.labels.iter().all(|l| l.style == p.overlay_style(1.)));
        p.translation = false;
        assert_eq!(draw(&p).labels[1].content, "Night");
        p.second_line = false;
        assert_eq!(draw(&p).labels.len(), 1);
    }
}
