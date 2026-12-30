//! Position text by its visible ink. DirectWrite measures Y upwards from
//! the baseline. GPUI paints from the top of the line in logical pixels.
use super::{rgb, row};
use crate::icons::visible_width_ratio;
use gpui::*;
use std::{cell::RefCell, collections::HashMap};

pub(super) const ACTION_ICON: f32 = 17.;
pub(super) const TOOLBAR_WIDTH: f32 = 88.;
const BUTTON_FONT: f32 = 13.;
const COMPACT_FONT: f32 = 12.;

// GPUI's font IDs belong to the UI thread's text system. Cache only logical
// glyph bounds, leaving placement, truncation and DPI snapping to each line.
#[derive(Default)]
struct GlyphBounds(HashMap<(FontId, Pixels, char), Bounds<Pixels>>);

impl GlyphBounds {
    const LIMIT: usize = 4096;

    fn get(
        &mut self,
        key: (FontId, Pixels, char),
        measure: impl FnOnce() -> Option<Bounds<Pixels>>,
    ) -> Option<Bounds<Pixels>> {
        if let Some(&bounds) = self.0.get(&key) {
            return Some(bounds);
        }
        let bounds = measure()?;
        if self.0.len() >= Self::LIMIT {
            self.0.clear();
        }
        self.0.insert(key, bounds);
        Some(bounds)
    }
}

fn line_ink(line: &ShapedLine, w: &Window) -> Bounds<Pixels> {
    thread_local! {
        static GLYPHS: RefCell<GlyphBounds> = RefCell::default();
    }
    // Use the shaped font for each character so fallback fonts and
    // truncated names contribute only the ink that is actually shown.
    let mut ink: Option<Bounds<Pixels>> = None;
    for run in &line.runs {
        for glyph in &run.glyphs {
            let Some(ch) = line.text.get(glyph.index..).and_then(|s| s.chars().next()) else {
                continue;
            };
            if ch.is_whitespace() {
                continue;
            }
            let Some(mut b) = GLYPHS.with_borrow_mut(|cache| {
                cache.get((run.font_id, line.font_size, ch), || {
                    w.text_system()
                        .typographic_bounds(run.font_id, line.font_size, ch)
                        .ok()
                })
            }) else {
                continue;
            };
            if b.size.height <= px(0.) {
                continue;
            }
            b.origin.x += glyph.position.x;
            ink = Some(ink.map_or(b, |bounds| bounds.union(&b)));
        }
    }
    ink.unwrap_or_else(|| {
        Bounds::new(
            point(px(0.), -line.descent),
            size(line.width, line.ascent + line.descent),
        )
    })
}

fn baseline(center: Pixels, ink: &Bounds<Pixels>, scale: f32) -> Pixels {
    ((center + ink.center().y) * scale).round() / scale
}

fn shape(text: SharedString, size: Pixels, w: &Window) -> ShapedLine {
    let run = w.text_style().to_run(text.len());
    w.text_system().shape_line(text, size, &[run], None)
}

fn paint_line(line: &ShapedLine, at: Point<Pixels>, w: &mut Window, cx: &mut App) {
    let origin = point(at.x, at.y - line.ascent);
    let _ = line.paint(origin, line.ascent + line.descent, w, cx);
}

// Windows snaps glyphs to device rows. An odd number of painted rows
// puts their center between two possible origins of an even-sized SVG.
fn ink_alignment(center: Pixels, ink: &Bounds<Pixels>, scale: f32) -> (Pixels, Pixels) {
    let middle = ((ink.top() * scale).round() + (ink.bottom() * scale).round()) / 2.;
    let baseline = (center * scale + middle).round();
    (baseline / scale, (baseline - middle) / scale)
}

struct InlineIcon {
    glyph: &'static str,
    side: Pixels,
    color: u32,
    gap: AbsoluteLength,
}

impl InlineIcon {
    fn paint(&self, left: Pixels, center: Pixels, w: &mut Window, cx: &App) {
        let scale = w.scale_factor();
        let side = (self.side * scale).round() / scale;
        let bounds = Bounds::new(point(left, center - side / 2.), size(side, side));
        paint_icon(self.glyph, self.color, bounds, w, cx);
    }
}

// Measure under the enclosing font style. The canvas can shrink with a flex
// row, in which case only the visible, truncated line determines the baseline.
#[derive(IntoElement)]
struct AlignedText(SharedString, Pixels, Option<InlineIcon>);

// Layout snaps the two canvas edges independently to device pixels. A line
// that fits before snapping can lose up to one physical pixel of advance.
fn needs_ellipsis(width: Pixels, available: Pixels, scale: f32) -> bool {
    (width - available) * scale > px(1.)
}

impl RenderOnce for AlignedText {
    fn render(self, w: &mut Window, _: &mut App) -> impl IntoElement {
        let Self(text, font_size, icon) = self;
        let prefix = icon
            .as_ref()
            .map_or(px(0.), |i| i.side + i.gap.to_pixels(w.rem_size()));
        let line = shape(text, font_size, w);
        let width = prefix + line.width.ceil();
        canvas(
            |_, _, _| (),
            move |bounds, _, w, cx| {
                let available = (bounds.size.width - prefix).max(px(0.));
                let line = if needs_ellipsis(line.width, available, w.scale_factor()) {
                    let style = w.text_style();
                    let mut runs = vec![style.to_run(line.text.len())];
                    let visible = cx
                        .text_system()
                        .line_wrapper(style.font(), font_size)
                        .truncate_line(line.text.clone(), available, "…", &mut runs);
                    w.text_system().shape_line(visible, font_size, &runs, None)
                } else {
                    line
                };
                let ink = line_ink(&line, w);
                let y = if let Some(icon) = icon {
                    let (y, center) = ink_alignment(bounds.center().y, &ink, w.scale_factor());
                    icon.paint(bounds.left(), center, w, cx);
                    y
                } else {
                    baseline(bounds.center().y, &ink, w.scale_factor())
                };
                paint_line(&line, point(bounds.left() + prefix, y), w, cx);
            },
        )
        .w(width)
        .flex_grow()
        .min_w_0()
        .h_full()
    }
}

pub(super) fn aligned_label(text: impl Into<SharedString>, size: f32, color: u32) -> Div {
    row()
        .min_w_0()
        .h(px(size * 1.5).ceil())
        .overflow_hidden()
        .text_color(rgb(color))
        .child(AlignedText(text.into(), px(size), None))
}

pub(super) fn tree_label(
    glyph: &'static str,
    side: Pixels,
    icon_color: u32,
    gap: impl Into<AbsoluteLength>,
    text: impl Into<SharedString>,
    color: u32,
) -> Div {
    icon_label(glyph, side, icon_color, gap, text, 14., color)
        .flex_1()
        .h_full()
}

pub(super) fn icon_label(
    glyph: &'static str,
    side: Pixels,
    icon_color: u32,
    gap: impl Into<AbsoluteLength>,
    text: impl Into<SharedString>,
    font_size: f32,
    color: u32,
) -> Div {
    let icon = InlineIcon {
        glyph,
        side,
        color: icon_color,
        gap: gap.into(),
    };
    row()
        .min_w(side)
        .h(px(font_size * 1.5).ceil().max(side))
        .overflow_hidden()
        .text_color(rgb(color))
        .child(AlignedText(text.into(), px(font_size), Some(icon)))
}

// Equal whole-device-pixel insets keep the SVG on the button centerline
// even when its nominal size and the button height have different parity.
fn action_icon_side(height: Pixels, scale: f32) -> Pixels {
    let height = (height * scale).round();
    let inset = ((height - px(ACTION_ICON) * scale) / 2.).floor();
    (height - inset * 2.) / scale
}

fn paint_icon(
    glyph: &'static str,
    color: u32,
    mut bounds: Bounds<Pixels>,
    w: &mut Window,
    cx: &App,
) {
    // GPUI rounds SVG origins. Preserve the fractional offset from the text's
    // painted center without blurring the glyphs or changing the icon size.
    let scale = w.scale_factor();
    let top = bounds.top();
    bounds.origin.y = (top * scale).round() / scale;
    let transform =
        TransformationMatrix::unit().translate(point(px(0.), top - bounds.top()).scale(scale));
    let _ = w.paint_svg(bounds, glyph.into(), transform, rgb(color).into(), cx);
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ButtonLayout {
    Fit,
    Fixed,
    Stacked,
}

#[derive(Clone, IntoElement)]
pub(super) struct ButtonContent {
    glyph: &'static str,
    text: SharedString,
    pub(super) color: u32,
    pub(super) mode: ButtonLayout,
    // Alternate toolbar states keep the original icon position and baseline.
    anchor: Option<(&'static str, SharedString)>,
}

impl ButtonContent {
    pub(super) fn new(glyph: &'static str, text: impl Into<SharedString>, color: u32) -> Self {
        Self {
            glyph,
            text: text.into(),
            color,
            mode: ButtonLayout::Fit,
            anchor: None,
        }
    }

    pub(super) fn toolbar(mut self, compact: bool) -> Self {
        self.mode = if compact {
            ButtonLayout::Stacked
        } else {
            ButtonLayout::Fixed
        };
        self
    }

    pub(super) fn active_if(
        mut self,
        active: bool,
        glyph: &'static str,
        text: &'static str,
        color: u32,
    ) -> Self {
        if active {
            self.anchor = Some((self.glyph, self.text));
            self.glyph = glyph;
            self.text = text.into();
            self.color = color;
        }
        self
    }

    // Reserve the same amount of horizontal space regardless of DPI rounding.
    fn prefix_width(&self) -> Pixels {
        if self.glyph.is_empty() {
            px(0.)
        } else if self.text.is_empty() {
            px(ACTION_ICON)
        } else {
            px(ACTION_ICON + 7.)
        }
    }

    fn layout(
        &self,
        bounds: Bounds<Pixels>,
        base: Bounds<Pixels>,
        ink: Bounds<Pixels>,
        scale: f32,
    ) -> (Bounds<Pixels>, Point<Pixels>) {
        let center = bounds.center();
        let side = action_icon_side(bounds.size.height, scale);
        let (icon_center, side, x, text_center) = match self.mode {
            ButtonLayout::Fit => (
                point(bounds.left() + px(ACTION_ICON / 2.), center.y),
                side,
                bounds.left() + self.prefix_width(),
                center.y,
            ),
            ButtonLayout::Fixed => {
                let anchor = self.anchor.as_ref().map_or(self.glyph, |(glyph, _)| *glyph);
                let visible = side * visible_width_ratio(anchor);
                let gap = (bounds.size.width - visible - base.size.width) / 3.;
                let icon_x = bounds.left() + gap + visible / 2.;
                let right = icon_x + side * visible_width_ratio(self.glyph) / 2.;
                let x = (right + bounds.right()) / 2. - ink.center().x;
                (point(icon_x, center.y), side, x, center.y)
            }
            ButtonLayout::Stacked => {
                let gap = px(3.);
                let side = px(ACTION_ICON);
                let line_height = px(COMPACT_FONT * 1.5);
                (
                    point(center.x, center.y - (gap + line_height) / 2.),
                    side,
                    center.x - ink.center().x,
                    center.y + (side + gap) / 2.,
                )
            }
        };
        let (y, icon_y) =
            if self.mode == ButtonLayout::Fit && !self.glyph.is_empty() && !self.text.is_empty() {
                ink_alignment(text_center, &ink, scale)
            } else {
                (baseline(text_center, &base, scale), icon_center.y)
            };
        let icon = Bounds::centered_at(point(icon_center.x, icon_y), size(side, side));
        (icon, point(x, y))
    }
}

impl RenderOnce for ButtonContent {
    fn render(self, w: &mut Window, _: &mut App) -> impl IntoElement {
        let font = if self.mode == ButtonLayout::Stacked {
            if crate::i18n::english() {
                10.5
            } else {
                COMPACT_FONT
            }
        } else {
            BUTTON_FONT
        };
        let line = (!self.text.is_empty()).then(|| shape(self.text.clone(), px(font), w));
        let width = self.prefix_width() + line.as_ref().map_or(px(0.), |l| l.width.ceil());
        let mode = self.mode;
        let content = canvas(
            |_, _, _| (),
            move |bounds, _, w, cx| {
                let ink = line.as_ref().map(|l| line_ink(l, w)).unwrap_or_default();
                let base = match (mode, &self.anchor) {
                    (ButtonLayout::Fixed, Some((_, text))) => {
                        line_ink(&shape(text.clone(), px(font), w), w)
                    }
                    _ => ink,
                };
                let (icon, at) = self.layout(bounds, base, ink, w.scale_factor());
                if !self.glyph.is_empty() {
                    paint_icon(self.glyph, self.color, icon, w, cx);
                }
                if let Some(line) = line {
                    paint_line(&line, at, w, cx);
                }
            },
        )
        .h_full();
        match mode {
            ButtonLayout::Fit => content.w(width).flex_shrink_0(),
            ButtonLayout::Fixed | ButtonLayout::Stacked => content.w_full(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ButtonContent, TOOLBAR_WIDTH, action_icon_side, baseline, visible_width_ratio};
    use gpui::{Bounds, FontId, point, px, size};

    #[test]
    fn glyph_bounds_reuse_only_matching_metrics_and_stay_bounded() {
        let mut cache = super::GlyphBounds::default();
        let key = (FontId(1), px(13.), '中');
        let ink = Bounds::new(point(px(1.), px(-2.)), size(px(11.), px(13.)));
        assert_eq!(cache.get(key, || None), None);
        assert_eq!(cache.get(key, || Some(ink)), Some(ink));
        assert_eq!(cache.get(key, || panic!("measured twice")), Some(ink));
        assert_eq!(cache.get((FontId(2), px(13.), '中'), || None), None);
        assert_eq!(cache.get((FontId(1), px(14.), '中'), || None), None);
        assert_eq!(cache.get((FontId(1), px(13.), '文'), || None), None);
        for id in 0..=super::GlyphBounds::LIMIT {
            cache.get((FontId(id), px(12.), 'A'), || Some(ink));
        }
        assert!(cache.0.len() <= super::GlyphBounds::LIMIT);
    }

    #[test]
    fn fractional_dpi_keeps_short_names_intact() {
        for scale in [1., 1.25, 1.5, 1.75, 2.] {
            let width = px(56.1);
            assert!(!super::needs_ellipsis(
                width,
                width - px(0.95) / scale,
                scale
            ));
            assert!(super::needs_ellipsis(width, px(40.), scale));
        }
    }
    #[test]
    fn tree_icons_follow_the_snapped_text_center() {
        // Microsoft YaHei UI at 14 px, including the semibold server label.
        for (center, low, high, expected) in [
            (22., -0.185, 10.767, 22.5),   // 3
            (134., -0.178, 10.767, 134.5), // 33
            (173., 0., 10.821, 173.5),     // 1
            (134., -1.894, 11.669, 134.),  // 中
        ] {
            let ink = Bounds::new(point(px(0.), px(low)), size(px(10.), px(high - low)));
            for scale in [1., 1.25, 1.5, 1.75, 2.] {
                let (baseline, icon) = super::ink_alignment(px(center), &ink, scale);
                let top = (baseline * scale).round() - (px(high) * scale).round();
                let bottom = (baseline * scale).round() - (px(low) * scale).round();
                assert!((icon * scale - (top + bottom) / 2.).abs() < px(0.001));
                assert!((icon - px(center)).abs() * scale <= px(0.5001));
                if scale == 1. {
                    assert_eq!(icon, px(expected));
                }
            }
        }
    }

    #[test]
    fn action_icons_have_equal_pixel_insets_at_each_button_height() {
        for scale in [1., 1.25, 1.5, 1.75, 2.] {
            for height in [27., 28., 32., 34., 36.] {
                let height = (px(height) * scale).round() / scale;
                let side = action_icon_side(height, scale);
                let inset = ((height - side) * scale / 2.).round();
                assert!((inset * 2. + side * scale - height * scale).abs() < px(0.001));
                assert!((side * scale - px(super::ACTION_ICON) * scale).abs() < px(2.));
            }
        }
    }

    #[test]
    fn fitted_actions_keep_spacing_without_padding_empty_slots() {
        let ink = Bounds::new(point(px(0.5), px(-1.6)), size(px(25.), px(12.5)));
        for (glyph, text, offset) in [
            ("chat", "私聊", 24.),
            ("go", "移动", 24.),
            ("logout", "移出服务器", 24.),
            ("edit", "修改昵称", 24.),
            ("close", "", 17.),
            ("", "完成", 0.),
        ] {
            let content = ButtonContent::new(glyph, text, 0);
            assert_eq!(content.prefix_width(), px(offset));
            for scale in [1., 1.25, 1.5, 1.75, 2.] {
                let bounds = Bounds::new(point(px(11.), px(0.)), size(px(90.), px(34.)));
                let (icon, at) = content.layout(bounds, ink, ink, scale);
                assert_eq!(at.x, bounds.left() + px(offset));
                if glyph.is_empty() || text.is_empty() {
                    assert_eq!(icon.center().y, bounds.center().y);
                    assert_eq!(at.y, baseline(icon.center().y, &ink, scale));
                } else {
                    let top = (at.y * scale).round() - (ink.bottom() * scale).round();
                    let bottom = (at.y * scale).round() - (ink.top() * scale).round();
                    assert!((icon.center().y * scale - (top + bottom) / 2.).abs() < px(0.001));
                }
            }
        }
    }

    #[test]
    fn compact_toolbar_stacks_and_centers_both_states() {
        let bounds = Bounds::new(point(px(10.), px(0.)), size(px(58.), px(46.)));
        for (active, width) in [(false, 24.), (true, 36.)] {
            let content = ButtonContent::new("mic", "闭麦", 0)
                .active_if(active, "mute", "已闭麦", 1)
                .toolbar(true);
            let ink = Bounds::new(point(px(0.5), px(-2.)), size(px(width), px(12.)));
            let (icon, at) = content.layout(bounds, ink, ink, 1.);
            assert_eq!(icon.center().x, bounds.center().x);
            assert_eq!(icon.top(), px(4.));
            assert_eq!(at.x + ink.center().x, bounds.center().x);
            assert_eq!(at.y - ink.center().y, px(33.));
        }
    }

    #[test]
    fn toolbar_states_keep_the_icon_fixed_and_center_the_label_in_remaining_space() {
        for scale in [1., 1.25, 1.5, 1.75, 2.] {
            let bounds = Bounds::new(
                point(px(20.), px(46.)),
                size(px(TOOLBAR_WIDTH), (px(34.) * scale).round() / scale),
            );
            for (base, label, glyph, active, width) in [
                ("server", "连接", "logout", "断开", 24.8),
                ("server", "连接", "logout", "取消", 25.1),
                ("mic", "闭麦", "mute", "已闭麦", 38.),
                ("phones", "静音", "deaf", "已静音", 38.),
                ("star", "收藏", "star", "已收藏", 38.),
                ("bookmark", "书签", "bookmark", "书签", 25.),
                ("gear", "设置", "gear", "设置", 25.),
            ] {
                let normal = ButtonContent::new(base, label, 0).toolbar(false);
                let changed = normal.clone().active_if(true, glyph, active, 0);
                let original = Bounds::new(point(px(0.5), px(-1.6)), size(px(25.), px(12.5)));

                let (base_icon, base_text) = normal.layout(bounds, original, original, scale);
                let base_half = base_icon.size.width * visible_width_ratio(base) / 2.;
                let left = base_icon.center().x - base_half - bounds.left();
                let original_right = bounds.right() - base_text.x - original.right();
                assert!((left - original_right).abs() < px(0.001));
                let ink = Bounds::new(point(px(0.65), px(-1.7)), size(px(width), px(12.6)));
                let (icon, text) = changed.layout(bounds, original, ink, scale);
                assert_eq!(icon, base_icon);
                assert_eq!(text.y, base_text.y);
                let half_width = icon.size.width * visible_width_ratio(glyph) / 2.;
                let middle = text.x + ink.left() - icon.center().x - half_width;
                let right = bounds.right() - text.x - ink.right();
                assert!(middle > px(0.));
                assert!((right - middle).abs() < px(0.001));
                assert!((icon.center().y - bounds.center().y).abs() < px(0.001));
                if scale == 1. {
                    assert_eq!(text.y, px(68.));
                }
            }
        }
    }

    #[test]
    fn different_captions_do_not_move_the_icon_or_the_baseline() {
        let button = ButtonContent::new("mic", "说话", 0).toolbar(false);
        let bounds = Bounds::new(point(px(0.), px(0.)), size(px(88.), px(34.)));
        let base = Bounds::new(point(px(1.), px(-2.)), size(px(24.), px(13.)));
        let alt = Bounds::new(point(px(1.), px(0.)), size(px(41.), px(9.)));
        let (icon, text) = button.layout(bounds, base, base, 1.);
        let toggle = button.clone().active_if(true, "mute", "关闭中", 1);
        let (next_icon, next) = toggle.layout(bounds, base, alt, 1.);
        assert_eq!(icon, next_icon);
        assert_eq!(text.y, next.y);
        assert!(next.x < text.x);
        assert_eq!(button.active_if(false, "mute", "关闭中", 1).anchor, None);
    }

    #[test]
    fn names_center_on_the_icon_at_display_scale() {
        for scale in [1., 1.25, 1.5, 1.75, 2.] {
            for center in [17., 22., 63., 163.5] {
                for (lo, hi) in [(0., 16.), (-2., 12.), (-3.6, 15.1), (0., 8.75)] {
                    let ink = Bounds::new(point(px(0.), px(lo)), size(px(12.), px(hi - lo)));
                    let baseline = f32::from(baseline(px(center), &ink, scale));
                    let ink_center = baseline - (lo + hi) / 2.;
                    assert!((ink_center - center).abs() * scale <= 0.5001);
                }
            }
        }
    }
}
