//! Both native windows and the in-memory preview use premultiplied RGBA.

use cosmic_text::{
    Align, Attrs, Buffer, Color, Ellipsize, EllipsizeHeightLimit, FontSystem, Metrics, Shaping,
    SwashCache, Weight, Wrap,
};
use tiny_skia::{FillRule, LineCap, LineJoin, Paint, Path, PathBuilder, Pixmap, Stroke, Transform};

use super::*;
use crate::ui_copy::*;

const INK: Color = Color::rgb(244, 241, 234);
const MUTED: Color = Color::rgb(156, 160, 168);
const ACCENT: Color = Color::rgb(217, 78, 40);
const GLASS_GLOW: Color = Color::rgb(125, 211, 252);
const GLASS_LINE: Color = Color::rgb(240, 249, 255);
const SOFT_SHADOW: Color = Color::rgb(15, 23, 42);
const DARK: Color = Color::rgba(20, 21, 24, 248);
const RIM: Color = Color::rgba(47, 50, 56, 220);
const WHITE: Color = Color::rgb(255, 255, 255);

pub struct RenderedScene {
    pub canvas: Pixmap,
    pub pill: Pixmap,
    pub layout: PillLayout,
}

pub(super) struct Renderer {
    fonts: FontSystem,
    cache: SwashCache,
}

fn paint(color: Color) -> Paint<'static> {
    let mut paint = Paint::default();
    paint.set_color_rgba8(color.r(), color.g(), color.b(), color.a());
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
    stroke(canvas, path, alpha(SOFT_SHADOW, 0.28), 3.4);
    stroke(canvas, path, alpha(GLASS_GLOW, 0.45), 2.4);
    stroke(canvas, path, alpha(GLASS_LINE, 0.92), 1.5);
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
                    6.0,
                ),
                OverlayShape::Arrow { from, to } => arrow(pos(*from)?, pos(*to)?),
                OverlayShape::Label { at, text } => {
                    let (x, y) = pos(*at)?;
                    let width =
                        (text.chars().count().min(40) as u32 * 10 + 24).min(workspace.width);
                    let b = Rect {
                        x: (x as i32).min((workspace.width - width) as i32),
                        y: (y as i32).min(workspace.height.saturating_sub(32) as i32),
                        width,
                        height: 32,
                    };
                    if let Some(bg) = rounded(b, 8.0) {
                        fill(&mut canvas, &bg, DARK);
                        outline(&mut canvas, &bg);
                        self.text(
                            &mut canvas,
                            inset(b, 8, 0),
                            text,
                            INK,
                            (14.0, Weight::SEMIBOLD, Align::Center),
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
        let px = |n: f32| (s * n).round() as u32;
        let mut p = raster(layout.bounds)?;
        let b = Rect {
            x: 0,
            y: 0,
            ..layout.bounds
        };
        if let Some(bg) = rounded(inset(b, px(1.), px(1.)), 23.0 * s) {
            fill(&mut p, &bg, DARK);
            stroke(&mut p, &bg, RIM, 1.25 * s);
        }
        let orb = match state {
            PillState::Running => Color::rgb(34, 197, 94),
            PillState::Listening | PillState::Editing => ACCENT,
            PillState::Reviewing(_) | PillState::Paused => Color::rgb(229, 154, 43),
            PillState::Ready => Color::rgb(214, 211, 203),
            PillState::Terminated => Color::rgb(113, 117, 126),
        };
        draw_orb(&mut p, layout, state, 0.0);
        self.status(&mut p, layout, state, phase, orb);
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
                y: px(14.) as i32,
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
                (14.0 * s, Weight::BOLD, Align::Left),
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
                (13.0 * s, Weight::MEDIUM, Align::Left),
                false,
            );
            self.text(
                p,
                Rect {
                    y: px(39.) as i32,
                    ..row
                },
                &prompt.summary,
                MUTED,
                (14.0 * s, Weight::NORMAL, Align::Left),
                false,
            );
        } else {
            self.text(
                p,
                status,
                phase.map_or_else(|| state.status(), HudPhase::label),
                INK,
                (14.0 * s, Weight::SEMIBOLD, Align::Left),
                false,
            );
        }
    }

    fn editor(&mut self, p: &mut Pixmap, layout: &PillLayout, command: &str, editing: bool) {
        let s = layout.scale;
        let px = |n: f32| (s * n).round() as u32;
        if let Some(input) = layout.editor
            && let Some(bg) = rounded(input, 12.0 * s)
        {
            fill(p, &bg, Color::rgb(30, 32, 37));
            if editing {
                stroke(p, &bg, ACCENT, 1.5 * s);
            }
            let (text, color) = if command.is_empty() && !editing && input.width < px(228.) {
                (STATUS_EDITING, MUTED)
            } else if command.is_empty() && !editing {
                (PLACEHOLDER_INPUT, MUTED)
            } else {
                (command, INK)
            };
            let area = inset(input, px(11.), 0);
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
                if let Some(cursor) =
                    tiny_skia::Rect::from_xywh(x as f32, area.y as f32 + 8.0 * s, 1.5 * s, 20.0 * s)
                {
                    p.fill_rect(cursor, &paint(ACCENT), Transform::identity(), None);
                }
            }
        }
    }

    fn buttons(&mut self, p: &mut Pixmap, layout: &PillLayout) {
        let s = layout.scale;
        for (rect, label, background, foreground) in [
            (layout.stop, BTN_STOP, Color::rgb(200, 30, 30), WHITE),
            (layout.resume, BTN_RESUME, ACCENT, WHITE),
            (layout.confirm, BTN_CONFIRM, INK, Color::rgb(20, 21, 24)),
            (layout.cancel, BTN_CANCEL, Color::rgb(39, 42, 48), INK),
        ] {
            let Some(rect) = rect else { continue };
            if let Some(bg) = rounded(rect, 12.0 * s) {
                fill(p, &bg, background);
                self.text(
                    p,
                    rect,
                    label,
                    foreground,
                    (14.0 * s, Weight::BOLD, Align::Center),
                    false,
                );
            }
        }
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

/// The pill with its orb at `elapsed` seconds. Only the orb's box changes.
pub(super) fn breathe(base: &Pixmap, layout: &PillLayout, listening: bool, elapsed: f32) -> Pixmap {
    let state = if listening {
        PillState::Listening
    } else {
        PillState::Running
    };
    orb_at(base, layout, &state, elapsed)
}

fn orb_at(base: &Pixmap, layout: &PillLayout, state: &PillState, elapsed: f32) -> Pixmap {
    let mut p = base.clone();
    draw_orb(&mut p, layout, state, elapsed);
    p
}

/// Three colours that drift through each other inside a glass ball, as in a
/// voice assistant. Warm while listening, cool while working, and still
/// otherwise, so a waiting HUD costs no frames.
struct Look {
    colors: [Color; 3],
    /// Seconds of drift per second of wall clock. Zero holds it still.
    speed: f32,
    /// How far the ball swells and shrinks, as a fraction of its radius.
    swell: f32,
}

fn look(state: &PillState) -> Look {
    let (colors, speed, swell) = match state {
        PillState::Listening => ([(255, 94, 58), (255, 64, 129), (255, 196, 64)], 1.7, 0.10),
        PillState::Running => ([(66, 133, 244), (155, 114, 255), (45, 212, 235)], 2.3, 0.05),
        PillState::Editing => ([(255, 94, 58), (255, 64, 129), (255, 196, 64)], 0., 0.),
        PillState::Ready => ([(170, 184, 206), (120, 140, 175), (225, 230, 240)], 0., 0.),
        PillState::Reviewing(_) | PillState::Paused => {
            ([(245, 158, 11), (251, 113, 44), (253, 205, 100)], 0., 0.)
        }
        PillState::Terminated => ([(113, 117, 126), (85, 89, 98), (140, 144, 152)], 0., 0.),
    };
    Look {
        colors: colors.map(|(r, g, b)| Color::rgb(r, g, b)),
        speed,
        swell,
    }
}

fn shade(c: Color, opacity: f32) -> tiny_skia::Color {
    tiny_skia::Color::from_rgba8(c.r(), c.g(), c.b(), (255. * opacity.clamp(0., 1.)) as u8)
}

/// A soft round spot: `c` at the middle, clear at `radius`.
fn glow(
    at: (f32, f32),
    radius: f32,
    c: Color,
    peak: f32,
    mode: tiny_skia::BlendMode,
) -> Paint<'static> {
    let stops = vec![
        tiny_skia::GradientStop::new(0., shade(c, peak)),
        tiny_skia::GradientStop::new(0.5, shade(c, peak * 0.45)),
        tiny_skia::GradientStop::new(1., shade(c, 0.)),
    ];
    let mut paint = Paint {
        blend_mode: mode,
        anti_alias: true,
        ..Paint::default()
    };
    if let Some(shader) = tiny_skia::RadialGradient::new(
        tiny_skia::Point::from_xy(at.0, at.1),
        0.,
        tiny_skia::Point::from_xy(at.0, at.1),
        radius,
        stops,
        tiny_skia::SpreadMode::Pad,
        Transform::identity(),
    ) {
        paint.shader = shader;
    }
    paint
}

/// Paint the orb into its box in the pill, replacing what was there.
fn draw_orb(p: &mut Pixmap, layout: &PillLayout, state: &PillState, elapsed: f32) {
    use tiny_skia::BlendMode::SourceOver;
    let s = layout.scale;
    let look = look(state);
    let t = elapsed * look.speed;
    let (cx, cy) = (layout.orb.x as f32 + 16. * s, layout.orb.y as f32 + 18. * s);
    // Largest case: 12 * 1.1 + the 2 px halo stays inside the 15.5 px wipe.
    let r = 12. * s * (1. + look.swell * (t * 1.6).sin());
    // Wipe the previous frame: the box is plain pill background.
    if let Some(box_) = PathBuilder::from_circle(cx, cy, 15.5 * s) {
        let mut paint = paint(DARK);
        paint.blend_mode = tiny_skia::BlendMode::Source;
        p.fill_path(
            &box_,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
    let Some(disc) = PathBuilder::from_circle(cx, cy, r) else {
        return;
    };
    let spot = |p: &mut Pixmap, path: &Path, paint: &Paint| {
        p.fill_path(path, paint, FillRule::Winding, Transform::identity(), None);
    };
    // Halo, then a dark ball for the colours to move over.
    if let Some(halo) = PathBuilder::from_circle(cx, cy, r + 2. * s) {
        let paint = glow((cx, cy), r + 2. * s, look.colors[0], 0.32, SourceOver);
        spot(p, &halo, &paint);
    }
    let mut ball = paint(Color::rgb(12, 13, 18));
    ball.anti_alias = true;
    spot(p, &disc, &ball);
    for k in 0..4 {
        let phase = k as f32 * 1.7;
        let dir = if k % 2 == 0 { 1. } else { -1. };
        let angle = phase + dir * t * (0.9 + 0.3 * k as f32);
        let reach = r * (0.50 + 0.20 * (t * (0.7 + 0.25 * k as f32) + phase * 1.3).sin());
        let at = (cx + reach * angle.cos(), cy + reach * angle.sin());
        let size = r * (0.85 + 0.2 * (t * 1.1 + k as f32 * 2.).sin());
        // Filling the ball itself clips each spot to it.
        spot(
            p,
            &disc,
            &glow(at, size, look.colors[k % 3], 0.85, SourceOver),
        );
    }
    // Glass: a bright spot near the top left and a faint rim.
    let shine = glow(
        (cx - 0.3 * r, cy - 0.45 * r),
        0.65 * r,
        WHITE,
        0.32,
        SourceOver,
    );
    spot(p, &disc, &shine);
    stroke(p, &disc, alpha(WHITE, 0.22), 0.8 * s);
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
                stroke(
                    self.pixels,
                    &path,
                    alpha(GLASS_GLOW, opacity * 0.16),
                    7. * s,
                );
                stroke(
                    self.pixels,
                    &path,
                    alpha(SOFT_SHADOW, opacity * 0.18),
                    2.6 * s,
                );
                stroke(
                    self.pixels,
                    &path,
                    alpha(GLASS_LINE, opacity * 0.72),
                    1.35 * s,
                );
            } else {
                stroke(
                    self.pixels,
                    &path,
                    alpha(GLASS_GLOW, opacity * 0.26),
                    4.5 * s,
                );
                stroke(
                    self.pixels,
                    &path,
                    alpha(SOFT_SHADOW, opacity * 0.20),
                    2.4 * s,
                );
                stroke(
                    self.pixels,
                    &path,
                    alpha(GLASS_LINE, opacity * 0.90),
                    1.5 * s,
                );
            }
        }
    }

    fn target(&mut self, b: Option<Rect>, (x, y): (f32, f32), opacity: f32) {
        let s = self.scale;
        if let Some(rect) = b {
            if let Some(path) = rounded(rect, 8. * s) {
                self.mark(&path, 3.);
                fill(self.pixels, &path, alpha(GLASS_GLOW, opacity * 0.08));
                stroke(
                    self.pixels,
                    &path,
                    alpha(SOFT_SHADOW, opacity * 0.18),
                    2.6 * s,
                );
                stroke(
                    self.pixels,
                    &path,
                    alpha(GLASS_LINE, opacity * 0.85),
                    1.4 * s,
                );
            }
        } else if let Some(path) = PathBuilder::from_circle(x, y, 21.0 * s) {
            self.mark(&path, 4.);
            stroke(
                self.pixels,
                &path,
                alpha(GLASS_GLOW, opacity * 0.22),
                4. * s,
            );
            stroke(
                self.pixels,
                &path,
                alpha(SOFT_SHADOW, opacity * 0.18),
                2.4 * s,
            );
            stroke(
                self.pixels,
                &path,
                alpha(GLASS_LINE, opacity * 0.78),
                1.35 * s,
            );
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
                marks.mark(&path, 2.);
                stroke(marks.pixels, &path, alpha(SOFT_SHADOW, 0.22), 2.4 * s);
                stroke(marks.pixels, &path, alpha(GLASS_GLOW, 0.85), 1.5 * s);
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
            if let Some(path) = rounded(badge, 10. * s) {
                marks.mark(&path, 2.);
                fill(marks.pixels, &path, DARK);
                stroke(marks.pixels, &path, RIM, 1.5 * s);
                self.text(
                    marks.pixels,
                    badge,
                    text,
                    INK,
                    (14. * s, Weight::BOLD, Align::Center),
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

#[cfg(test)]
mod orb_tests {
    use super::*;

    fn scene(pill: PillState) -> Scene {
        Scene {
            revision: 1,
            bounds: Rect {
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
            },
            shapes: Vec::new(),
            pill,
        }
    }

    fn base(state: PillState) -> (Pixmap, PillLayout) {
        let scene = scene(state.clone());
        let layout = PillLayout::new(&scene, scene.bounds);
        let pill = Renderer::new().pill(&state, &layout, "", None).unwrap();
        (pill, layout)
    }

    fn pixel(p: &Pixmap, x: u32, y: u32) -> [u8; 4] {
        let c = p.pixel(x, y).unwrap();
        [c.red(), c.green(), c.blue(), c.alpha()]
    }

    fn within(r: Rect, x: u32, y: u32) -> bool {
        r.contains(x as i32, y as i32)
    }

    fn orb_pixels(p: &Pixmap, layout: &PillLayout) -> Vec<[u8; 4]> {
        let r = layout.orb;
        (r.y as u32..r.y as u32 + r.height)
            .flat_map(|y| (r.x as u32..r.x as u32 + r.width).map(move |x| (x, y)))
            .map(|(x, y)| pixel(p, x, y))
            .collect()
    }

    #[test]
    fn the_orb_only_changes_pixels_inside_its_box() {
        for (state, listening) in [(PillState::Listening, true), (PillState::Running, false)] {
            let (pill, layout) = base(state);
            for t in [0.0, 0.4, 1.1, 2.7] {
                let frame = breathe(&pill, &layout, listening, t);
                for y in 0..pill.height() {
                    for x in 0..pill.width() {
                        if !within(layout.orb, x, y) {
                            assert_eq!(
                                pixel(&frame, x, y),
                                pixel(&pill, x, y),
                                "({x}, {y}) at {t}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_listening_or_working_orb_keeps_moving() {
        for (state, listening) in [(PillState::Listening, true), (PillState::Running, false)] {
            let (pill, layout) = base(state);
            let a = orb_pixels(&breathe(&pill, &layout, listening, 0.0), &layout);
            let b = orb_pixels(&breathe(&pill, &layout, listening, 0.45), &layout);
            let moved = a.iter().zip(&b).filter(|(a, b)| a != b).count();
            assert!(moved > 60, "only {moved} pixels moved");
        }
    }

    #[test]
    fn the_orb_is_a_blend_of_colours_not_a_dot() {
        let (pill, layout) = base(PillState::Listening);
        let frame = breathe(&pill, &layout, true, 0.7);
        let mut shades: Vec<[u8; 3]> = orb_pixels(&frame, &layout)
            .into_iter()
            .filter(|c| c[3] > 200)
            .map(|c| [c[0] >> 4, c[1] >> 4, c[2] >> 4])
            .collect();
        shades.sort_unstable();
        shades.dedup();
        assert!(shades.len() >= 40, "{} shades", shades.len());
    }

    #[test]
    fn states_that_wait_show_the_same_orb_at_any_time() {
        for state in [PillState::Ready, PillState::Paused, PillState::Terminated] {
            let (pill, layout) = base(state.clone());
            let first = orb_pixels(&orb_at(&pill, &layout, &state, 0.0), &layout);
            let later = orb_pixels(&orb_at(&pill, &layout, &state, 3.3), &layout);
            assert_eq!(first, later, "{state:?}");
        }
    }

    /// Writes a contact sheet of the orb, enlarged, to look at while tuning it:
    /// `HANDSOFF_ORB_OUT=orb.png cargo test --lib orb_sheet -- --ignored`
    #[test]
    #[ignore = "writes an image for a person to look at"]
    fn orb_sheet() {
        let out = std::env::var("HANDSOFF_ORB_OUT").expect("HANDSOFF_ORB_OUT");
        let frames: Vec<(PillState, f32)> = [
            (PillState::Ready, 0.),
            (PillState::Listening, 0.),
            (PillState::Listening, 0.5),
            (PillState::Listening, 1.),
            (PillState::Listening, 1.5),
            (PillState::Running, 0.),
            (PillState::Running, 0.5),
            (PillState::Running, 1.),
            (PillState::Running, 1.5),
            (PillState::Paused, 0.),
            (PillState::Terminated, 0.),
        ]
        .into();
        let zoom = 8;
        let (w, h) = (32, 36);
        let mut sheet = image::RgbaImage::from_pixel(
            w * zoom * frames.len() as u32,
            h * zoom,
            image::Rgba([20, 21, 24, 255]),
        );
        for (i, (state, t)) in frames.into_iter().enumerate() {
            let (pill, layout) = base(state.clone());
            let frame = orb_at(&pill, &layout, &state, t);
            for y in 0..h * zoom {
                for x in 0..w * zoom {
                    let c = frame
                        .pixel(
                            layout.orb.x as u32 + x / zoom,
                            layout.orb.y as u32 + y / zoom,
                        )
                        .unwrap()
                        .demultiply();
                    sheet.put_pixel(
                        i as u32 * w * zoom + x,
                        y,
                        image::Rgba([c.red(), c.green(), c.blue(), 255]),
                    );
                }
            }
        }
        sheet.save(out).unwrap();
    }

    /// The bar in each state, on a plain background, for the README:
    /// `HANDSOFF_HUD_OUT=docs/hud.png cargo test --lib hud_sheet -- --ignored`
    #[test]
    #[ignore = "writes an image for a person to look at"]
    fn hud_sheet() {
        let out = std::env::var("HANDSOFF_HUD_OUT").expect("HANDSOFF_HUD_OUT");
        let review = PillState::Reviewing(ReviewPrompt {
            review_id: 1,
            summary: "OK (Delete the file?)".into(),
            deadline: Instant::now() + std::time::Duration::from_secs(9),
        });
        let mut renderer = Renderer::new();
        let rows: Vec<(PillState, &str, Option<HudPhase>, Option<f32>)> = vec![
            (PillState::Ready, "", None, None),
            (
                PillState::Listening,
                "open the settings and",
                None,
                Some(0.9),
            ),
            (
                PillState::Running,
                "Open the Settings app",
                Some(HudPhase::Clicking),
                Some(0.6),
            ),
            (PillState::Editing, "open the calendar", None, None),
            (review, "", None, None),
            (PillState::Paused, "", None, None),
        ];
        let scale = 2u32;
        let mut frames = Vec::new();
        for (state, command, phase, t) in rows {
            let mut s = scene(state.clone());
            s.bounds.width = 1400;
            let layout = PillLayout::live(
                &s,
                s.bounds,
                HudOptions {
                    top_offset: 0,
                    scale: Some(scale as f32),
                    quiet: false,
                },
            );
            let pill = renderer.pill(&state, &layout, command, phase).unwrap();
            let frame = match t {
                Some(t) => orb_at(&pill, &layout, &state, t),
                None => pill,
            };
            frames.push(frame);
        }
        let width = frames.iter().map(|f| f.width()).max().unwrap() + 80;
        let height: u32 = frames.iter().map(|f| f.height() + 36).sum::<u32>() + 36;
        let mut sheet = image::RgbaImage::from_fn(width, height, |_, y| {
            let shade = 226 + (y * 14 / height) as u8;
            image::Rgba([shade, shade + 3, shade + 8, 255])
        });
        let mut top = 36;
        for frame in &frames {
            let left = (width - frame.width()) / 2;
            for y in 0..frame.height() {
                for x in 0..frame.width() {
                    let c = frame.pixel(x, y).unwrap();
                    let a = f32::from(c.alpha()) / 255.;
                    let back = *sheet.get_pixel(left + x, top + y);
                    // Premultiplied source over the background.
                    let mix = |s: u8, b: u8| (f32::from(s) + f32::from(b) * (1. - a)).round() as u8;
                    sheet.put_pixel(
                        left + x,
                        top + y,
                        image::Rgba([
                            mix(c.red(), back[0]),
                            mix(c.green(), back[1]),
                            mix(c.blue(), back[2]),
                            255,
                        ]),
                    );
                }
            }
            top += frame.height() + 36;
        }
        sheet.save(out).unwrap();
    }

    #[test]
    fn each_state_has_its_own_colour() {
        let mean = |state: PillState| {
            let (pill, layout) = base(state);
            let px: Vec<_> = orb_pixels(&pill, &layout)
                .into_iter()
                .filter(|c| c[3] > 200)
                .collect();
            let n = px.len() as u32;
            [0, 1, 2].map(|i| px.iter().map(|c| u32::from(c[i])).sum::<u32>() / n)
        };
        let ready = mean(PillState::Ready);
        let listening = mean(PillState::Listening);
        let running = mean(PillState::Running);
        // Listening is warm (red over blue), working is cool (blue over red).
        assert!(listening[0] > listening[2] + 25, "{listening:?}");
        assert!(running[2] > running[0] + 25, "{running:?}");
        assert!(
            ready.iter().max().unwrap() - ready.iter().min().unwrap() < 40,
            "{ready:?}"
        );
    }
}
