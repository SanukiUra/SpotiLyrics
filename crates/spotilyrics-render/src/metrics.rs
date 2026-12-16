//! Logical point layout, based on LyricsResponsiveMetrics and the three
//! Apply*LyricsLayout methods in LyricsPage. Insets belong to the host.
use super::Rect;
use spotilyrics_anim::{Layout, layout};

#[derive(Debug, Clone, Copy)]
pub struct Geometry {
    pub mode: Layout,
    pub large_type: bool,
    pub cover: Rect,
    pub meta: Rect,
    pub lyrics: Rect,
    pub bar: Rect,
    pub buttons_y: f32,
    pub title_size: f32,
    pub control_unit: f32,
}
impl Geometry {
    /// Apply mobile safe areas *after* resolving orientation against the
    /// full window. A status bar and taskbar can otherwise turn a tablet
    /// into a phone, changing the number of words per line.
    pub fn player(size: (u32, u32), dpi: f32, tablet: bool, clean: bool, insets: [f32; 2]) -> Self {
        let [status, nav] = insets;
        let top = if clean {
            (status - 30.).max(0.)
        } else {
            56. + status
        };
        let bottom = if clean { 0. } else { 54. + nav };
        let mut g = Self::new(size, dpi, tablet, top, bottom, true);
        let safe_end = size.1 as f32 - nav * dpi;
        if !clean && !cfg!(target_os = "android") && g.mode != Layout::Portrait {
            g.compact_player(size.0 as f32, top * dpi, safe_end);
        }
        if clean {
            // LyricsPage.ApplyPortraitLyricsLayout: title grid is 75 points
            // tall with a 35-point top margin and a centered 67-point image.
            if g.mode == Layout::Portrait {
                g.cover.y = top * dpi + 39. * g.control_unit;
                g.cover.x = 30. * g.control_unit;
                g.meta.y = g.cover.y + 6. * g.control_unit;
                g.lyrics.h = (size.1 as f32 - g.lyrics.y).max(1.);
                g.lyrics.x = 32. * g.control_unit;
                g.lyrics.w = (size.0 as f32 - 2. * g.lyrics.x).max(1.);
            } else if g.mode == Layout::TabletLandscape {
                g.meta.y += 6. * g.control_unit;
            }
        }
        if g.mode == Layout::Portrait && !clean {
            g.bar.y -= nav * dpi;
            g.buttons_y -= nav * dpi;
        } else if g.mode != Layout::Portrait {
            let shift = (g.buttons_y + 28. * g.control_unit - safe_end).max(0.);
            // Keep controls reachable on a tablet with a persistent taskbar.
            g.buttons_y -= shift;
            let overflow = (g.bar.y + 45. * g.control_unit - g.buttons_y).max(0.);
            if overflow > 0. {
                let reduce = overflow.min((g.cover.h - 32. * dpi).max(0.));
                g.cover.x += reduce * 0.5;
                g.cover.w -= reduce;
                g.cover.h -= reduce;
                g.meta.y -= reduce;
                g.bar.y -= reduce;
            }
        }
        g
    }
    /// A single centered column from the cover through the transport controls.
    /// Keep the mobile lyric column and the hit target heights independent of
    /// the tighter spacing, including on a wide, vertically short desktop.
    fn compact_player(&mut self, width: f32, top: f32, bottom: f32) {
        let u = self.control_unit;
        let available = bottom - top;
        let side = self
            .cover
            .w
            .min(width * 0.316)
            .min(448. * u)
            .min((available - 186. * u).max(60. * u));
        let center = (width * 0.24)
            .min(self.lyrics.x - 36. * u - side * 0.5)
            .max(24. * u + side * 0.5);
        let controls = self.bar.w.min(side.max(240. * u));
        let left = center - controls * 0.5;
        let spare = (available - side - 166. * u).max(0.);
        let y = top + (spare * 0.5 - 14. * u).max(0.);
        self.cover = Rect::new(center - side * 0.5, y, side, side);
        self.meta = Rect::new(left, y + side + 18. * u, controls, 46. * u);
        self.bar = Rect::new(left, y + side + 77. * u, controls, u);
        self.buttons_y = self.bar.y + 63. * u;
        self.title_size = 19. * u;
    }
    pub fn new(
        size: (u32, u32),
        dpi: f32,
        tablet: bool,
        top_inset: f32,
        bottom_inset: f32,
        landscape: bool,
    ) -> Self {
        let dpi = dpi.max(0.25);
        let (w, h) = (size.0 as f32 / dpi, size.1 as f32 / dpi);
        let mut mode = layout(w.into(), h.into(), tablet, landscape);
        if !tablet && mode != Layout::Portrait {
            mode = Layout::PhoneLandscape;
        }
        // A desktop frame can be resized much shorter than a native tablet.
        // Keep controls accessible by using the phone layout in that case.
        if mode == Layout::TabletLandscape && h - top_inset < 520. {
            mode = Layout::PhoneLandscape;
        }
        let unit = dpi * (w / 360.).min((h - top_inset) / 480.).clamp(0.45, 1.);
        let mul = |x: f32| x * unit / dpi;
        let rect = |x: f32, y: f32, r: f32, b: f32| {
            Rect::new(x * dpi, y * dpi, r.max(1.) * dpi, b.max(1.) * dpi)
        };
        let top = top_inset.min(h * 0.20);
        let bottom = h - bottom_inset.max(0.);
        let large_type = tablet && w >= 650.;
        let (cover, meta, lyrics, bar, buttons_y, title_size) = match mode {
            Layout::Portrait => {
                let margin = mul(34.);
                let header = top + mul(12.);
                let cover = rect(margin, header, mul(67.), mul(67.));
                let inner = w - 2. * margin;
                let meta = rect(
                    margin + mul(76.),
                    header + mul(6.),
                    inner - mul(76.),
                    mul(55.),
                );
                let bar_y = h - mul(126.);
                let lyrics_y = top + mul(106.);
                let lyrics = rect(
                    margin,
                    lyrics_y,
                    inner,
                    bar_y - lyrics_y - (h - bottom) - mul(12.),
                );
                (
                    cover,
                    meta,
                    lyrics,
                    rect(margin, bar_y, inner, 0.),
                    bar_y + mul(66.),
                    17.,
                )
            }
            Layout::TabletLandscape => {
                let tall = h >= 800.;
                let (pad, end) = if tall { (24., 24.) } else { (12., 21.) };
                let height = (h - top - pad - end).max(0.);
                let margin = (w * 0.05).clamp(40., 72.);
                let inner = (w - 2. * margin).max(240.);
                let gap = (inner * 0.05).max(32.);
                let space = if tall {
                    (20. + (h - 820.) * 0.025).clamp(20., 26.)
                } else {
                    12.
                };
                let used = 56. + 44. + 72. + space * 3.;
                let side = (inner * 0.422)
                    .min((height - used).max(220.))
                    .min((inner - gap - 160.).max(280.))
                    .max(280.);
                let spare = (height - used - side).max(0.) * 0.5;
                let ratio = w / h.max(1.);
                let offset = if tall {
                    0.
                } else {
                    (4. + (1.45 - ratio) * 234. - (h - 800.) * 0.058).clamp(0., 40.)
                        - 20. * (1. - ((ratio - 1.36) / 0.16).clamp(0., 1.))
                };
                let y = top + pad + (spare + offset).max(0.);
                let cover = rect(margin, y, side, side);
                let meta = rect(margin, y + side + space, side, 56.);
                let bar_y = y + side + 2. * space + 56.;
                let bar = rect(margin, bar_y + 7., side, 0.);
                let lyric_x = margin + (side + gap).max(inner * 0.47);
                // The native row has a margin of its own inside the lyrics column.
                // It also leaves space for the enlarged glyphs during emphasis.
                let inset = 32.;
                let lyrics = rect(
                    lyric_x + inset,
                    top,
                    w - lyric_x - margin - 2. * inset,
                    bottom - top,
                );
                (cover, meta, lyrics, bar, bar_y + 44. + space + 36., 20.)
            }
            Layout::PhoneLandscape => {
                let left_panel = (w * 0.36).max(260.).min(w * 0.5);
                let pad = (w * 0.025).clamp(20., 36.);
                let right = ((w * 0.065).clamp(52., 96.) - pad).max(20.);
                let width = (left_panel - 32. - right).max(80.);
                let height = h - top;
                let side = width.min((height - mul(10. + 72. + 114.)).max(38.));
                let spare = (height - side - mul(10. + 72. + 104.)).max(0.) * 0.5;
                let y = top + spare + spare.min(4.) + mul(5.);
                let cover = rect(32. + (width - side) / 2., y, side, side);
                let meta = rect(32., y + side + mul(10.), width, mul(56.));
                let bar_y = y + side + mul(77.);
                let lyrics = rect(
                    left_panel + pad,
                    top,
                    w - left_panel - pad * 2.,
                    bottom - top,
                );
                (
                    cover,
                    meta,
                    lyrics,
                    rect(32., bar_y, width, 0.),
                    bar_y + mul(58.),
                    18.,
                )
            }
        };
        Self {
            mode,
            large_type,
            cover,
            meta,
            lyrics,
            bar,
            buttons_y: buttons_y * dpi,
            title_size: title_size * unit,
            control_unit: unit,
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn desktop_player_is_compact_and_preserves_the_lyrics_width() {
        for (w, h) in [
            (1024, 600),
            (1100, 730),
            (1120, 720),
            (1366, 768),
            (1920, 1080),
        ] {
            let native = Geometry::new((w, h), 1., true, 56., 54., true);
            let g = Geometry::player((w, h), 1., true, false, [0.; 2]);
            assert_eq!(g.lyrics.w, native.lyrics.w);
            assert!(g.cover.w <= native.cover.w);
            assert!(g.cover.x + g.cover.w < g.lyrics.x);
            assert!(g.cover.y + g.cover.h < g.meta.y);
            assert!(g.meta.y + g.meta.h < g.bar.y);
            assert!(g.buttons_y + 25. < h as f32);
            assert!((g.cover.x + g.cover.w * 0.5 - g.bar.x - g.bar.w * 0.5).abs() < 0.01);
        }
    }
    #[test]
    fn system_bars_never_change_layout_class() {
        let g = Geometry::player((1120, 720), 1., true, true, [24., 56.]);
        assert_eq!(g.mode, Layout::TabletLandscape);
        assert!((g.lyrics.x - 563.776).abs() < 0.01);
        assert!(g.buttons_y + 25. <= 664.);
        let g = Geometry::player((1080, 2160), 2.5, false, true, [24., 48.]);
        assert_eq!(g.mode, Layout::Portrait);
        assert_eq!(g.cover.y, 97.5);
        assert_eq!(g.lyrics.x, 80.);
        assert_eq!(g.lyrics.y + g.lyrics.h, 2160.);
    }
    #[test]
    fn compact_breakpoints_are_in_logical_points() {
        for (w, h, portrait, bold) in [
            (440, 780, true, false),
            (649, 760, true, false),
            (650, 990, true, true),
            (1023, 720, true, true),
            (1024, 720, false, true),
            (1366, 1024, false, true),
        ] {
            let g = Geometry::new((w * 2, h * 2), 2., true, 56., 54., true);
            assert_eq!(g.mode == Layout::Portrait, portrait);
            assert_eq!(g.large_type, bold);
            assert!(g.buttons_y < h as f32 * 2.);
            assert!(g.lyrics.w > 0. && g.lyrics.h > 0.);
            assert!(g.lyrics.x + g.lyrics.w <= w as f32 * 2.);
            assert!(g.meta.y + g.meta.h < g.bar.y);
        }
    }
    #[test]
    fn follows_native_tablet_grid() {
        let g = Geometry::new((1200, 900), 1., true, 0., 0., true);
        assert_eq!(g.cover.x, 60.);
        assert!((g.cover.w - 455.76).abs() < 0.01);
        assert!((g.lyrics.x - 601.76).abs() < 0.01);
        assert_eq!(g.meta.h, 56.);
    }
}
