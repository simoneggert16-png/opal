//! Both native windows and the in-memory preview use premultiplied RGBA.
//! Monochrome obsidian glass floating bar modeled after OpenAI Skydive:
//! slim 52px floating capsule with layered ambient shadow, subtle 1px top
//! specular rim, pure-white 5-bar voice equalizer & orbital running pulse,
//! seamless command area, and tactile icon-labeled capsule controls.

use cosmic_text::{
    Align, Attrs, Buffer, Color, Ellipsize, EllipsizeHeightLimit, FontSystem, Metrics, Shaping,
    SwashCache, Weight, Wrap,
};
use tiny_skia::{
    FillRule, GradientStop, LineCap, LineJoin, LinearGradient, Paint, Path, PathBuilder, Pixmap,
    Point, RadialGradient, SpreadMode, Stroke, Transform,
};

use super::*;
use crate::ui_copy::*;

const INK: Color = Color::rgb(245, 245, 247);
const SECONDARY: Color = Color::rgb(196, 196, 202);
const MUTED: Color = Color::rgb(138, 138, 146);
const AMBER: Color = Color::rgb(245, 158, 11);
const STOP_DOT: Color = Color::rgb(239, 68, 68);
const SHADOW: Color = Color::rgb(0, 0, 0);
const RIM: Color = Color::rgba(255, 255, 255, 30);
const HAIRLINE: Color = Color::rgba(255, 255, 255, 20);
const SPECULAR: Color = Color::rgba(255, 255, 255, 44);
const WHITE: Color = Color::rgb(255, 255, 255);
const ON_WHITE: Color = Color::rgb(17, 17, 19);

pub struct RenderedScene {
    pub canvas: Pixmap,
    pub pill: Pixmap,
    pub layout: PillLayout,
}

pub(super) struct Renderer {
    fonts: FontSystem,
    cache: SwashCache,
}

fn skia_color(c: Color) -> tiny_skia::Color {
    tiny_skia::Color::from_rgba8(c.r(), c.g(), c.b(), c.a())
}

fn paint(color: Color) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8(color.r(), color.g(), color.b(), color.a());
    paint.anti_alias = true;
    paint
}

fn stroke(pixels: &mut Pixmap, path: &Path, color: Color, width: f32) {
    let stroke = Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Default::default()
    };
    pixels.stroke_path(path, &paint(color), &stroke, Transform::identity(), None);
}

fn outline(canvas: &mut Pixmap, path: &Path) {
    stroke(canvas, path, alpha(SHADOW, 0.36), 3.6);
    stroke(canvas, path, alpha(WHITE, 0.92), 1.5);
}

fn fill(pixels: &mut Pixmap, path: &Path, color: Color) {
    pixels.fill_path(
        path,
        &paint(color),
        FillRule::Winding,
        Transform::identity(),
        None,
    );
}

fn fill_vertical_gradient(
    pixels: &mut Pixmap,
    path: &Path,
    rect: Rect,
    top: Color,
    mid: Color,
    bottom: Color,
) {
    let x = rect.x as f32 + rect.width as f32 * 0.5;
    let y0 = rect.y as f32;
    let y1 = y0 + (rect.height as f32).max(1.0);
    if let Some(shader) = LinearGradient::new(
        Point::from_xy(x, y0),
        Point::from_xy(x, y1),
        vec![
            GradientStop::new(0.0, skia_color(top)),
            GradientStop::new(0.45, skia_color(mid)),
            GradientStop::new(1.0, skia_color(bottom)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        let p = Paint {
            shader,
            anti_alias: true,
            ..Default::default()
        };
        pixels.fill_path(path, &p, FillRule::Winding, Transform::identity(), None);
    } else {
        fill(pixels, path, mid);
    }
}

fn fill_radial_glow(
    pixels: &mut Pixmap,
    cx: f32,
    cy: f32,
    radius: f32,
    inner: Color,
    outer: Color,
) {
    if radius <= 0.5 {
        return;
    }
    let Some(circle) = PathBuilder::from_circle(cx, cy, radius) else {
        return;
    };
    if let Some(shader) = RadialGradient::new(
        Point::from_xy(cx, cy),
        0.0,
        Point::from_xy(cx, cy),
        radius,
        vec![
            GradientStop::new(0.0, skia_color(inner)),
            GradientStop::new(0.55, skia_color(alpha(inner, 0.30))),
            GradientStop::new(1.0, skia_color(outer)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        let p = Paint {
            shader,
            anti_alias: true,
            ..Default::default()
        };
        pixels.fill_path(&circle, &p, FillRule::Winding, Transform::identity(), None);
    }
}

fn rounded(b: Rect, radius: f32) -> Option<Path> {
    let (x, y, w, h) = (b.x as f32, b.y as f32, b.width as f32, b.height as f32);
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let r = radius.min(w.min(h) * 0.5);
    let mut p = PathBuilder::new();
    p.move_to(x + r, y);
    p.line_to(x + w - r, y);
    p.quad_to(x + w, y, x + w, y + r);
    p.line_to(x + w, y + h - r);
    p.quad_to(x + w, y + h, x + w - r, y + h);
    p.line_to(x + r, y + h);
    p.quad_to(x, y + h, x, y + h - r);
    p.line_to(x, y + r);
    p.quad_to(x, y, x + r, y);
    p.close();
    p.finish()
}

fn inset(b: Rect, dx: u32, dy: u32) -> Rect {
    Rect {
        x: b.x.saturating_add_unsigned(dx),
        y: b.y.saturating_add_unsigned(dy),
        width: b.width.saturating_sub(2 * dx),
        height: b.height.saturating_sub(2 * dy),
    }
}

fn raster(bounds: Rect) -> Result<Pixmap, OverlayError> {
    Pixmap::new(bounds.width, bounds.height)
        .ok_or_else(|| OverlayError::Backend(format!("pixmap {bounds:?}")))
}

fn arrow(a: (f32, f32), b: (f32, f32)) -> Option<Path> {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len = dx.hypot(dy);
    if len < 1.0 {
        return PathBuilder::from_circle(a.0, a.1, 2.0);
    }
    let (ux, uy) = (dx / len, dy / len);
    let head = (0.42 * len).min(18.0);
    let mut p = PathBuilder::new();
    p.move_to(a.0, a.1);
    p.line_to(b.0, b.1);
    for side in [-0.55, 0.55] {
        p.move_to(b.0, b.1);
        p.line_to(b.0 - head * (ux + side * uy), b.1 - head * (uy - side * ux));
    }
    p.finish()
}

/// Visual shell rectangle inside `layout.bounds`:
/// In single-row live mode (`76 px` tall window), draw a razor-slim `52 px` floating
/// capsule centered vertically so the surrounding margin carries a real layered drop shadow.
fn visual_shell(state: &PillState, bounds: Rect, s: f32) -> Rect {
    let px = |n: f32| (s * n).round() as u32;
    let logical_h = (bounds.height as f32 / s.max(0.25)).round();
    let single_row_live = !matches!(state, PillState::Reviewing(_)) && (70.0..=82.0).contains(&logical_h);
    if single_row_live {
        let h = px(52.0).min(bounds.height.saturating_sub(px(4.0)));
        let y = (bounds.height.saturating_sub(h)) / 2;
        Rect {
            x: px(2.0) as i32,
            y: y as i32,
            width: bounds.width.saturating_sub(px(4.0)),
            height: h,
        }
    } else {
        inset(
            Rect {
                x: 0,
                y: 0,
                ..bounds
            },
            px(2.0),
            px(2.0),
        )
    }
}

impl Renderer {
    pub(super) fn new() -> Self {
        Self {
            fonts: FontSystem::new(),
            cache: SwashCache::new(),
        }
    }

    /// Source-over compositing into the premultiplied tiny-skia byte buffer.
    fn text(
        &mut self,
        pixels: &mut Pixmap,
        b: Rect,
        text: &str,
        color: Color,
        style: (f32, Weight, Align),
        editing: bool,
    ) -> i32 {
        if b.width == 0 || b.height == 0 || text.is_empty() {
            return 0;
        }
        let (size, weight, align) = style;
        let mut buffer = Buffer::new_empty(Metrics::new(size, b.height as f32));
        buffer.set_size(Some(b.width as f32), Some(b.height as f32));
        buffer.set_wrap(Wrap::None);
        let limit = EllipsizeHeightLimit::Lines(1);
        buffer.set_ellipsize(if editing {
            Ellipsize::Start(limit)
        } else {
            Ellipsize::End(limit)
        });
        buffer.set_text(
            text.lines().next().unwrap_or_default(),
            &Attrs::new().weight(weight),
            Shaping::Advanced,
            Some(align),
        );
        buffer.shape_until_scroll(&mut self.fonts, false);
        let width = buffer
            .layout_runs()
            .next()
            .map_or(0, |r| r.line_w.ceil() as i32);
        let (pw, ph) = (pixels.width() as i32, pixels.height() as i32);
        let dst = pixels.data_mut();
        buffer.draw(&mut self.fonts, &mut self.cache, color, |x, y, w, h, c| {
            for py in y..y + h as i32 {
                for px in x..x + w as i32 {
                    let (dx, dy) = (b.x + px, b.y + py);
                    if px < 0
                        || py < 0
                        || px >= b.width as i32
                        || py >= b.height as i32
                        || !(0..pw).contains(&dx)
                        || !(0..ph).contains(&dy)
                    {
                        continue;
                    }
                    let i = 4 * (dy as usize * pw as usize + dx as usize);
                    let alpha = u32::from(c.a());
                    for (d, s) in dst[i..i + 4].iter_mut().zip([c.r(), c.g(), c.b(), 255]) {
                        *d = ((u32::from(s) * alpha + u32::from(*d) * (255 - alpha) + 127) / 255)
                            as u8;
                    }
                }
            }
        });
        width
    }

    pub(super) fn render(
        &mut self,
        scene: &Scene,
        workspace: Rect,
        dock: Rect,
        command: &str,
        top_offset: u32,
    ) -> Result<RenderedScene, OverlayError> {
        let layout = PillLayout::with_top_offset(scene, dock, top_offset);
        let canvas = self.annotations(scene, workspace)?;
        let pill = self.pill(&scene.pill, &layout, command, None)?;
        Ok(RenderedScene {
            canvas,
            pill,
            layout,
        })
    }

    pub(super) fn annotations(
        &mut self,
        scene: &Scene,
        workspace: Rect,
    ) -> Result<Pixmap, OverlayError> {
        let mut canvas = raster(workspace)?;
        // Annotation sizes and coordinates are physical desktop pixels.
        let pos = |p: NormPoint| -> Result<_, OverlayError> {
            let (x, y) = p
                .to_pixel(scene.bounds)
                .map_err(|e| OverlayError::Backend(e.to_string()))?;
            Ok((
                (i64::from(x) - i64::from(workspace.x)) as f32 + 0.5,
                (i64::from(y) - i64::from(workspace.y)) as f32 + 0.5,
            ))
        };
        for shape in &scene.shapes {
            let path = match shape {
                OverlayShape::Circle { center, radius_px } => {
                    let (x, y) = pos(*center)?;
                    if !radius_px.is_finite() || *radius_px <= 0.0 {
                        return Err(OverlayError::Backend(format!("radius_px {radius_px}")));
                    }
                    PathBuilder::from_circle(x, y, *radius_px as f32)
                }
                OverlayShape::Box { bounds } => rounded(
                    Rect {
                        x: bounds.x.saturating_sub(workspace.x),
                        y: bounds.y.saturating_sub(workspace.y),
                        ..*bounds
                    },
                    10.0,
                ),
                OverlayShape::Arrow { from, to } => arrow(pos(*from)?, pos(*to)?),
                OverlayShape::Label { at, text } => {
                    let (x, y) = pos(*at)?;
                    let width =
                        (text.chars().count().min(44) as u32 * 9 + 28).min(workspace.width);
                    let b = Rect {
                        x: (x as i32).min((workspace.width - width) as i32),
                        y: (y as i32).min(workspace.height.saturating_sub(32) as i32),
                        width,
                        height: 32,
                    };
                    if let Some(bg) = rounded(b, 16.0) {
                        fill_vertical_gradient(
                            &mut canvas,
                            &bg,
                            b,
                            Color::rgba(30, 30, 34, 240),
                            Color::rgba(21, 21, 24, 244),
                            Color::rgba(15, 15, 18, 248),
                        );
                        stroke(&mut canvas, &bg, RIM, 1.1);
                        self.text(
                            &mut canvas,
                            inset(b, 10, 0),
                            text,
                            INK,
                            (13.0, Weight::MEDIUM, Align::Center),
                            false,
                        );
                    }
                    continue;
                }
            }
            .ok_or_else(|| OverlayError::Backend("annotation path".into()))?;
            outline(&mut canvas, &path);
        }
        Ok(canvas)
    }

    pub(super) fn pill(
        &mut self,
        state: &PillState,
        layout: &PillLayout,
        command: &str,
        phase: Option<HudPhase>,
    ) -> Result<Pixmap, OverlayError> {
        let s = layout.scale;
        let mut p = raster(layout.bounds)?;
        let shell = visual_shell(state, layout.bounds, s);
        let radius = (shell.height as f32 * 0.5).min(28.0 * s);

        // Multi-layered soft floating drop shadow (macOS NSPanel / OpenAI Skydive elevation).
        if shell.y >= (4.0 * s).round() as i32 {
            for (dy, spread, opacity) in [(5.0, 4.0, 0.14), (3.0, 2.0, 0.20), (1.5, 0.5, 0.26)] {
                let sh_rect = Rect {
                    x: shell.x,
                    y: shell.y + (dy * s).round() as i32,
                    width: shell.width,
                    height: shell.height,
                };
                if let Some(sh) = rounded(sh_rect, radius) {
                    stroke(&mut p, &sh, alpha(SHADOW, opacity), spread * s);
                }
            }
        }

        // Pure monochrome obsidian satin-glass capsule (zero colored neon borders).
        if let Some(bg) = rounded(shell, radius) {
            fill_vertical_gradient(
                &mut p,
                &bg,
                shell,
                Color::rgba(31, 31, 35, 236),
                Color::rgba(20, 20, 23, 242),
                Color::rgba(14, 14, 17, 248),
            );
            let border = match state {
                PillState::Editing => Color::rgba(255, 255, 255, 58),
                PillState::Reviewing(_) => Color::rgba(245, 158, 11, 88),
                _ => RIM,
            };
            stroke(&mut p, &bg, border, 1.05 * s);
        }

        // Subtle 1px top specular glass hairline along the capsule top edge.
        if shell.width > (radius * 2.2) as u32 {
            let mut sheen = PathBuilder::new();
            let y_top = shell.y as f32 + 1.1 * s;
            sheen.move_to(shell.x as f32 + radius, y_top);
            sheen.line_to(shell.x as f32 + shell.width as f32 - radius, y_top);
            if let Some(sheen_path) = sheen.finish() {
                stroke(&mut p, &sheen_path, SPECULAR, 0.9 * s);
            }
        }

        // Quiet vertical divider between status text and command prompt on seamless single-row layouts
        // (omitted in Editing state because the active recessed input capsule already separates itself).
        if *state != PillState::Editing
            && let Some(editor) = layout.editor
            && editor.y == layout.orb.y
            && editor.x > layout.status.x + 8
        {
            let div_x = editor.x as f32 - 5.0 * s;
            let mut div = PathBuilder::new();
            div.move_to(div_x, shell.y as f32 + 14.0 * s);
            div.line_to(div_x, shell.y as f32 + shell.height as f32 - 14.0 * s);
            if let Some(div_path) = div.finish() {
                stroke(&mut p, &div_path, HAIRLINE, 1.0 * s);
            }
        }

        // Left focal indicator (the single animated element on the quiet monochrome chrome).
        let cx = layout.orb.x as f32 + layout.orb.width as f32 * 0.5;
        let cy = layout.orb.y as f32 + layout.orb.height as f32 * 0.5;
        let accent = match state {
            PillState::Reviewing(_) | PillState::Paused => AMBER,
            PillState::Terminated => MUTED,
            _ => WHITE,
        };
        match state {
            PillState::Listening => {
                draw_waveform(&mut p, cx, cy, s, 0.0, false);
            }
            PillState::Running => {
                draw_skydive_orb(&mut p, cx, cy, s, 0.0);
            }
            _ => {
                fill_radial_glow(
                    &mut p,
                    cx,
                    cy,
                    10.5 * s,
                    alpha(accent, 0.16),
                    Color::rgba(accent.r(), accent.g(), accent.b(), 0),
                );
                if let Some(core) = PathBuilder::from_circle(cx, cy, 4.8 * s) {
                    fill(&mut p, &core, accent);
                }
            }
        }

        self.status(&mut p, layout, state, phase, accent);
        self.editor(&mut p, layout, command, *state == PillState::Editing);
        self.buttons(&mut p, layout);
        Ok(p)
    }

    fn status(
        &mut self,
        p: &mut Pixmap,
        layout: &PillLayout,
        state: &PillState,
        phase: Option<HudPhase>,
        orb: Color,
    ) {
        let s = layout.scale;
        let px = |n: f32| (s * n).round() as u32;
        let status = layout.status;
        if let PillState::Reviewing(prompt) = state {
            let row = Rect {
                y: px(13.) as i32,
                height: px(22.),
                ..status
            };
            let compact = layout.bounds.width <= 280 || row.width < px(280.);
            let timer = state.review_timer(Instant::now(), compact).unwrap();
            let title_width = px(134.).min(row.width.saturating_sub(px(42.)));
            self.text(
                p,
                Rect {
                    width: title_width,
                    ..row
                },
                state.status(),
                INK,
                (13.5 * s, Weight::SEMIBOLD, Align::Left),
                false,
            );
            self.text(
                p,
                Rect {
                    x: row.x + title_width as i32,
                    width: row.width.saturating_sub(title_width),
                    ..row
                },
                &timer,
                orb,
                (12.5 * s, Weight::MEDIUM, Align::Left),
                false,
            );
            self.text(
                p,
                Rect {
                    y: px(38.) as i32,
                    ..row
                },
                &prompt.summary,
                MUTED,
                (13.0 * s, Weight::NORMAL, Align::Left),
                false,
            );
        } else {
            let label = phase.map_or_else(|| state.status(), HudPhase::label);
            let label_color = match state {
                PillState::Paused => Color::rgb(253, 230, 138),
                PillState::Terminated => MUTED,
                _ => INK,
            };
            self.text(
                p,
                status,
                label,
                label_color,
                (13.5 * s, Weight::MEDIUM, Align::Left),
                false,
            );
        }
    }

    fn editor(&mut self, p: &mut Pixmap, layout: &PillLayout, command: &str, editing: bool) {
        let s = layout.scale;
        let px = |n: f32| (s * n).round() as u32;
        if let Some(input) = layout.editor {
            let r = (input.height as f32 * 0.5).min(18.0 * s);
            // OpenAI Skydive restraint: keep the bar seamless & borderless until actively editing.
            if editing
                && let Some(bg) = rounded(input, r)
            {
                fill(p, &bg, Color::rgba(255, 255, 255, 16));
                stroke(p, &bg, Color::rgba(255, 255, 255, 76), 1.15 * s);
            }
            let (text, color) = if command.is_empty() && !editing && input.width < px(228.) {
                (STATUS_EDITING, MUTED)
            } else if command.is_empty() && !editing {
                (PLACEHOLDER_INPUT, MUTED)
            } else {
                (command, if editing { INK } else { SECONDARY })
            };
            let area = inset(input, px(10.), 0);
            let width = self.text(
                p,
                area,
                text,
                color,
                (13.0 * s, Weight::NORMAL, Align::Left),
                editing,
            );
            if editing && area.width > 0 {
                let x = area.x + width.min(area.width as i32);
                if let Some(cursor) = tiny_skia::Rect::from_xywh(
                    x as f32,
                    area.y as f32 + 9.0 * s,
                    1.5 * s,
                    18.0 * s,
                ) {
                    p.fill_rect(cursor, &paint(WHITE), Transform::identity(), None);
                }
            }
        }
    }

    fn buttons(&mut self, p: &mut Pixmap, layout: &PillLayout) {
        let s = layout.scale;
        // Stop button: quiet OpenAI monochrome glass pill with crisp red stop-square glyph + white text.
        if let Some(rect) = layout.stop {
            let r = (rect.height as f32 * 0.5).min(18.0 * s);
            if let Some(bg) = rounded(rect, r) {
                fill(p, &bg, Color::rgba(255, 255, 255, 18));
                stroke(p, &bg, Color::rgba(255, 255, 255, 30), 1.0 * s);
                let sq = (7.5 * s).round().max(4.0) as u32;
                let sq_x = rect.x + (16.0 * s).round() as i32;
                let sq_y = rect.y + (rect.height.saturating_sub(sq) / 2) as i32;
                if let Some(icon) = rounded(
                    Rect {
                        x: sq_x,
                        y: sq_y,
                        width: sq,
                        height: sq,
                    },
                    2.0 * s,
                ) {
                    fill(p, &icon, STOP_DOT);
                }
                let text_rect = Rect {
                    x: sq_x + sq as i32 + (7.0 * s).round() as i32,
                    y: rect.y,
                    width: rect
                        .width
                        .saturating_sub(sq + (28.0 * s).round() as u32),
                    height: rect.height,
                };
                self.text(
                    p,
                    text_rect,
                    BTN_STOP,
                    INK,
                    (12.5 * s, Weight::MEDIUM, Align::Left),
                    false,
                );
            }
        }
        // High-contrast OpenAI primary white capsules (Confirm / Resume) & quiet glass Cancel.
        for (rect, label, background, border, foreground) in [
            (layout.resume, BTN_RESUME, WHITE, None, ON_WHITE),
            (layout.confirm, BTN_CONFIRM, WHITE, None, ON_WHITE),
            (
                layout.cancel,
                BTN_CANCEL,
                Color::rgba(255, 255, 255, 16),
                Some(Color::rgba(255, 255, 255, 28)),
                INK,
            ),
        ] {
            let Some(rect) = rect else { continue };
            let r = (rect.height as f32 * 0.5).min(18.0 * s);
            if let Some(bg) = rounded(rect, r) {
                fill(p, &bg, background);
                if let Some(rim) = border {
                    stroke(p, &bg, rim, 1.0 * s);
                }
                self.text(
                    p,
                    rect,
                    label,
                    foreground,
                    (12.5 * s, Weight::SEMIBOLD, Align::Center),
                    false,
                );
            }
        }
    }
}

/// Pure-white 5-bar ChatGPT / OpenAI Voice audio equalizer inside the orb slot.
fn draw_waveform(p: &mut Pixmap, cx: f32, cy: f32, s: f32, t: f32, animated: bool) {
    let bar_w = (2.2 * s).max(1.5);
    let spacing = 4.2 * s;
    let freqs: [(f32, f32, f32); 5] = [
        (5.6, 0.2, 0.56),
        (7.4, 1.4, 0.88),
        (6.2, 2.5, 1.00),
        (7.9, 0.8, 0.84),
        (5.2, 3.2, 0.52),
    ];
    for (i, (freq, phase, weight)) in freqs.into_iter().enumerate() {
        let idx = i as f32 - 2.0;
        let bx = cx + idx * spacing - bar_w * 0.5;
        let wave = if animated {
            0.30 + 0.70 * (0.5 + 0.5 * (t * freq + phase).sin())
        } else {
            0.46 + 0.34 * weight
        };
        let bar_h = (3.5 + 12.5 * wave * weight) * s;
        let by = cy - bar_h * 0.5;
        let rect = Rect {
            x: bx.round() as i32,
            y: by.round() as i32,
            width: bar_w.round().max(1.0) as u32,
            height: bar_h.round().max(2.0) as u32,
        };
        if let Some(bar) = rounded(rect, bar_w * 0.5) {
            let color = if i == 2 {
                WHITE
            } else if i == 1 || i == 3 {
                Color::rgba(255, 255, 255, 224)
            } else {
                Color::rgba(255, 255, 255, 168)
            };
            fill(p, &bar, color);
        }
    }
}

/// OpenAI monochrome pearl core + rotating orbital arc for active autonomous execution.
fn draw_skydive_orb(p: &mut Pixmap, cx: f32, cy: f32, s: f32, t: f32) {
    let pulse = 0.5 - 0.5 * (t * 3.2).cos();
    // Subtle translucent track ring.
    if let Some(track) = PathBuilder::from_circle(cx, cy, 8.8 * s) {
        stroke(p, &track, Color::rgba(255, 255, 255, 36), 1.35 * s);
    }
    // Smooth rotating orbital arc (~110 deg sweep) around the core.
    let start = t * 4.2;
    let sweep = 1.95_f32;
    let steps = 14;
    let r_arc = 8.8 * s;
    let mut pb = PathBuilder::new();
    for i in 0..=steps {
        let a = start + sweep * (i as f32 / steps as f32);
        let x = cx + a.cos() * r_arc;
        let y = cy + a.sin() * r_arc;
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    if let Some(arc) = pb.finish() {
        stroke(p, &arc, Color::rgba(255, 255, 255, 235), 1.7 * s);
    }
    // Breathing pure white pearl center dot.
    if let Some(core) = PathBuilder::from_circle(cx, cy, (4.2 + 0.7 * pulse) * s) {
        fill(p, &core, WHITE);
    }
}

impl HudPhase {
    fn label(self) -> &'static str {
        match self {
            Self::Thinking => PHASE_THINKING,
            Self::Locating => PHASE_LOCATING,
            Self::Moving => PHASE_MOVING,
            Self::Clicking => PHASE_CLICKING,
            Self::Dragging => PHASE_DRAGGING,
            Self::Scrolling => PHASE_SCROLLING,
            Self::Typing => PHASE_TYPING,
            Self::Checking => PHASE_CHECKING,
        }
    }
}

/// 25 FPS pill indicator animation:
/// - Listening: crisp white 5-bar OpenAI Voice equalizer.
/// - Running: crisp white rotating OpenAI orbital pulse.
pub(super) fn breathe(base: &Pixmap, layout: &PillLayout, listening: bool, elapsed: f32) -> Pixmap {
    let mut p = base.clone();
    let s = layout.scale;
    let orb = layout.orb;
    let cx = orb.x as f32 + orb.width as f32 * 0.5;
    let cy = orb.y as f32 + orb.height as f32 * 0.5;

    let clear_r = (orb.width.min(orb.height) as f32 * 0.45).min(14.5 * s);
    if let Some(disc) = PathBuilder::from_circle(cx, cy, clear_r) {
        fill(&mut p, &disc, Color::rgba(20, 20, 23, 245));
    }
    let amplitude = 0.5 - 0.5 * (elapsed * std::f32::consts::TAU / 2.0).cos();
    fill_radial_glow(
        &mut p,
        cx,
        cy,
        clear_r,
        alpha(WHITE, 0.08 + 0.08 * amplitude),
        Color::rgba(255, 255, 255, 0),
    );
    if listening {
        draw_waveform(&mut p, cx, cy, s, elapsed, true);
    } else {
        draw_skydive_orb(&mut p, cx, cy, s, elapsed);
    }
    p
}

fn alpha(c: Color, opacity: f32) -> Color {
    Color::rgba(c.r(), c.g(), c.b(), (c.a() as f32 * opacity) as u8)
}

struct Marks<'a> {
    pixels: &'a mut Pixmap,
    damage: Vec<Rect>,
    scale: f32,
}

impl Marks<'_> {
    fn mark(&mut self, path: &Path, padding: f32) {
        let b = path.bounds();
        let pad = padding * self.scale + 1.;
        let x = (b.left() - pad).floor().max(0.) as i32;
        let y = (b.top() - pad).floor().max(0.) as i32;
        let right = ((b.right() + pad).ceil() as u32).min(self.pixels.width());
        let bottom = ((b.bottom() + pad).ceil() as u32).min(self.pixels.height());
        if right > x as u32 && bottom > y as u32 {
            self.damage.push(Rect {
                x,
                y,
                width: right - x as u32,
                height: bottom - y as u32,
            });
        }
    }

    fn ring(&mut self, (x, y): (f32, f32), radius: f32, opacity: f32, glow: bool) {
        let s = self.scale;
        if let Some(path) = PathBuilder::from_circle(x, y, radius * s) {
            self.mark(&path, 5.);
            if glow {
                // Understated monochrome Skydive cursor ring (high contrast on both light & dark apps).
                stroke(self.pixels, &path, alpha(SHADOW, opacity * 0.34), 4.0 * s);
                stroke(self.pixels, &path, alpha(WHITE, opacity * 0.90), 1.6 * s);
            } else {
                stroke(self.pixels, &path, alpha(SHADOW, opacity * 0.30), 3.6 * s);
                stroke(self.pixels, &path, alpha(WHITE, opacity * 0.94), 1.6 * s);
            }
        }
    }

    fn target(&mut self, b: Option<Rect>, (x, y): (f32, f32), opacity: f32) {
        let s = self.scale;
        if let Some(rect) = b {
            if let Some(path) = rounded(rect, 8. * s) {
                self.mark(&path, 4.);
                fill(self.pixels, &path, alpha(WHITE, opacity * 0.08));
                stroke(self.pixels, &path, alpha(SHADOW, opacity * 0.34), 3.6 * s);
                stroke(self.pixels, &path, alpha(WHITE, opacity * 0.90), 1.5 * s);
            }
        } else if let Some(path) = PathBuilder::from_circle(x, y, 21.0 * s) {
            self.mark(&path, 5.);
            stroke(self.pixels, &path, alpha(SHADOW, opacity * 0.32), 3.6 * s);
            stroke(self.pixels, &path, alpha(WHITE, opacity * 0.90), 1.5 * s);
        }
    }
}

impl Renderer {
    pub(super) fn cues(
        &mut self,
        pixels: &mut Pixmap,
        cues: &native::Cues,
        workspace: Rect,
        layout: &PillLayout,
    ) -> Vec<Rect> {
        let s = layout.scale;
        let point = |(x, y): (i32, i32)| {
            (
                x.saturating_sub(workspace.x) as f32 + 0.5,
                y.saturating_sub(workspace.y) as f32 + 0.5,
            )
        };
        let mut marks = Marks {
            pixels,
            damage: vec![],
            scale: s,
        };
        if let Some((target, opacity)) = cues.target {
            let b = target.bounds.map(|r| Rect {
                x: r.x.saturating_sub(workspace.x),
                y: r.y.saturating_sub(workspace.y),
                ..r
            });
            marks.target(b, point(target.point), opacity);
        }
        if let Some((from, to)) = cues.drag {
            let (x, y) = point(from);
            let (u, v) = point(to);
            let mut path = PathBuilder::new();
            path.move_to(x, y);
            path.line_to(u, v);
            if let Some(path) = path.finish() {
                marks.mark(&path, 3.);
                stroke(marks.pixels, &path, alpha(SHADOW, 0.32), 3.4 * s);
                stroke(marks.pixels, &path, alpha(WHITE, 0.88), 1.6 * s);
            }
            marks.ring((u, v), 8., 1., false);
        }
        if let Some((p, t)) = cues.ripple {
            marks.ring(point(p), 32. - 24. * (1. - t).powi(3), 1. - t, false);
        }
        if let Some(text) = &cues.shortcut {
            let mut badge = layout.badge(text);
            badge.x -= workspace.x;
            badge.y -= workspace.y;
            let r = (badge.height as f32 * 0.5).min(16. * s);
            if let Some(path) = rounded(badge, r) {
                marks.mark(&path, 3.);
                fill_vertical_gradient(
                    marks.pixels,
                    &path,
                    badge,
                    Color::rgba(31, 31, 35, 240),
                    Color::rgba(20, 20, 23, 244),
                    Color::rgba(14, 14, 17, 248),
                );
                stroke(marks.pixels, &path, RIM, 1.05 * s);
                self.text(
                    marks.pixels,
                    badge,
                    text,
                    INK,
                    (12.5 * s, Weight::MEDIUM, Align::Center),
                    false,
                );
            }
        }
        marks.damage
    }
}

/// Keep the small patch under the cursor, including any stationary target,
/// vector or badge. Moving the pointer alone does not repaint those layers.
pub(super) fn halo(
    pixels: &mut Pixmap,
    (x, y): (i32, i32),
    workspace: Rect,
    scale: f32,
) -> Option<(Rect, Pixmap)> {
    use tiny_skia::IntRect;
    let x = x.checked_sub(workspace.x)?;
    let y = y.checked_sub(workspace.y)?;
    let radius = (19. * scale).ceil() as i32 + 1;
    let area = IntRect::from_ltrb(
        x.checked_sub(radius)?,
        y.checked_sub(radius)?,
        x.checked_add(radius + 1)?,
        y.checked_add(radius + 1)?,
    )?
    .intersect(&IntRect::from_xywh(0, 0, pixels.width(), pixels.height())?)?;
    let patch = pixels.clone_rect(area)?;
    let mut marks = Marks {
        pixels,
        damage: vec![],
        scale,
    };
    marks.ring((x as f32 + 0.5, y as f32 + 0.5), 12., 1., true);
    Some((
        Rect {
            x: area.x(),
            y: area.y(),
            width: area.width(),
            height: area.height(),
        },
        patch,
    ))
}
