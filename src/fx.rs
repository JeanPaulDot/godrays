//! GPU effects, drawn with one small fragment shader. Everything they draw
//! sits on one global grid of square pixels (cells), switched on and off by
//! an 8 x 8 ordered (Bayer) dither: the look of the brand.
//!
//! * **Rays**: the backdrop. Light shafts fall from a source just above the
//!   window, reduced to a few greys by the dither, with the odd accent mote
//!   drifting through. It is calmer behind text ("quiet" rectangles).
//!   With `reveal` set, the same field is drawn *over* a screen that just
//!   opened and dissolves away cell by cell in Bayer order.
//! * **Edge**: a dithered glow around the selected card. Only outside the
//!   card: its interior stays flat.
//! * **Ramp**: a dithered gradient for progress bars, "measuring" states and
//!   the code-entry caret.
//!
//! When the shader cannot be used (old OpenGL, compile failure), `paint`
//! returns false and the caller draws a plain fallback.

use std::sync::{Arc, OnceLock};

use eframe::egui::{self, Color32, Rect};
use eframe::{egui_glow, glow};
use glow::HasContext;

const VERTEX: &str = r#"
const vec2 corners[3] = vec2[3](vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));
void main() {
    gl_Position = vec4(corners[gl_VertexID], 0.0, 1.0);
}
"#;

const FRAGMENT: &str = r#"
#ifdef GL_ES
precision highp float;
#endif
uniform vec4 u_rect;      // left, bottom, width, height in framebuffer pixels
uniform float u_mode;     // 0 = rays, 1 = edge, 2 = ramp
uniform float u_time;
uniform float u_cell;     // cell size in pixels
uniform vec2 u_light;     // rays: light position, rect uv, y down
uniform float u_strength;
uniform float u_reveal;   // rays: < 0 backdrop, 0..1 dissolve progress
uniform vec4 u_p0;
uniform vec4 u_p1;
uniform vec4 u_quiet[8];  // rays: calm rectangles, rect pixels, y up
uniform float u_quiet_n;
uniform vec3 u_c0;
uniform vec3 u_c1;
uniform vec3 u_c2;
uniform vec3 u_c3;
uniform vec3 u_accent;
out vec4 out_color;

float bayer2(vec2 a) {
    a = floor(a);
    return fract(a.x / 2.0 + a.y * a.y * 0.75);
}
float bayer4(vec2 a) { return bayer2(0.5 * a) * 0.25 + bayer2(a); }
float bayer8(vec2 a) { return bayer4(0.5 * a) * 0.25 + bayer2(a); }

float hash(vec2 p) {
    p = fract(p * vec2(123.34, 456.21));
    p += dot(p, p + 45.32);
    return fract(p.x * p.y);
}
float noise(vec2 p) {
    vec2 i = floor(p);
    vec2 f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash(i), hash(i + vec2(1.0, 0.0)), f.x),
               mix(hash(i + vec2(0.0, 1.0)), hash(i + vec2(1.0, 1.0)), f.x), f.y);
}

// 1 inside the square pixel of the cell, 0 in the gutter around it.
float pixel(vec2 frag) {
    float gutter = u_cell >= 3.0 ? max(1.0, floor(u_cell * 0.25)) : 0.0;
    vec2 f = fract(frag / u_cell) * u_cell;
    return step(gutter, f.x) * step(gutter, f.y);
}

float box(vec2 p, vec2 half_size, float radius) {
    vec2 q = abs(p) - half_size + radius;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - radius;
}

float quiet(vec2 p) {
    float q = 0.0;
    for (int i = 0; i < 8; i++) {
        if (float(i) >= u_quiet_n) break;
        vec4 r = u_quiet[i];
        float d = box(p - (r.xy + r.zw) * 0.5, (r.zw - r.xy) * 0.5, 0.0);
        q = max(q, 1.0 - smoothstep(0.0, u_p0.x, d));
    }
    return q;
}

void main() {
    vec2 frag = gl_FragCoord.xy;
    // One grid for every effect, anchored to the framebuffer.
    vec2 cell = floor(frag / u_cell);
    vec2 centre = (cell + 0.5) * u_cell - u_rect.xy;   // rect pixels, y up
    float th = bayer8(cell);
    float on_pixel = pixel(frag);

    if (u_mode < 0.5) {
        // ------------------------------------------------------ god rays
        vec2 uv = centre / u_rect.zw;
        uv.y = 1.0 - uv.y;
        float aspect = u_rect.z / u_rect.w;
        vec2 d = uv - u_light;
        d.x *= aspect;
        float dist = length(d);
        float ang = atan(d.x, d.y);
        float t = u_time;
        float shafts = noise(vec2(ang * 7.0, t * 0.18)) * 0.6
                     + noise(vec2(ang * 19.0 + 4.0, t * 0.31 + 9.0)) * 0.3
                     + noise(vec2(ang * 43.0 + 2.0, t * 0.47 + 3.0)) * 0.1;
        shafts = smoothstep(0.38, 0.82, shafts);
        float fall = exp(-dist * 1.3);
        float core = exp(-dist * 4.2);
        float light = (shafts * fall * 0.95 + core * 0.8) * u_strength;
        // Darker towards the far corners.
        vec2 v = (uv - vec2(0.5, 0.4)) * vec2(aspect, 1.0);
        light *= smoothstep(1.3, 0.2, length(v));
        float calm = quiet(centre);
        light *= 1.0 - 0.8 * calm;

        // Three greys over the background, by ordered dither.
        float level = clamp(light, 0.0, 0.999) * 3.0;
        float tone = floor(level) + (fract(level) > th ? 1.0 : 0.0);
        vec3 c = tone < 0.5 ? u_c0 + vec3(0.016) : (tone < 1.5 ? u_c1 : (tone < 2.5 ? u_c2 : u_c3));
        // Motes: single accent pixels drifting down through the shafts.
        float mote = hash(vec2(cell.x, cell.y + floor(t * 2.5)) * 0.0137);
        if (mote > 1.0 - 0.014 * light * light) c = u_accent;
        vec3 base = u_c0 + u_c1 * 0.4 * clamp(core * 1.2, 0.0, 1.0) * u_strength;
        vec3 colour = mix(base, c, on_pixel);
        if (u_reveal < 0.0) {
            out_color = vec4(colour, 1.0);
        } else {
            // Covers what is under it, cell by cell, less and less.
            float cover = th >= u_reveal ? 1.0 : 0.0;
            out_color = vec4(colour, 1.0) * cover;
        }
    } else if (u_mode < 1.5) {
        // --------------------------------------------- focus edge glow
        // u_p0: margin px, corner radius px, intensity
        float margin = u_p0.x;
        vec2 half_size = u_rect.zw * 0.5 - margin;
        vec2 p = centre - u_rect.zw * 0.5;
        float dist = box(p, half_size, u_p0.y);
        if (dist < 0.5) {
            out_color = vec4(0.0);
            return;
        }
        float g = clamp(1.0 - dist / margin, 0.0, 1.0);
        float level = pow(g, 1.6) * u_p0.z * 2.1;
        float tone = floor(level) + (fract(level) > th ? 1.0 : 0.0);
        if (tone < 0.5) {
            out_color = vec4(0.0);
            return;
        }
        vec3 c = tone < 1.5 ? u_c1 : u_c2;
        // An arc of accent light travelling slowly round the card.
        float ang = atan(p.y * u_rect.z / u_rect.w, p.x);
        float arc = smoothstep(0.88, 1.0, 0.5 + 0.5 * cos(ang - u_time * 0.9));
        if (arc * g * u_p0.z > th * 0.9 + 0.2) c = u_accent;
        out_color = vec4(c, 1.0) * on_pixel;
    } else {
        // ------------------------------------------ dithered gradients
        // u_p0: fraction, edge softness, gain, scan (1 = moving band)
        // u_p1: vertical (1 = bottom-up), track alpha
        vec2 lc = centre / u_rect.zw;
        float x = u_p1.x > 0.5 ? lc.y : lc.x;
        float f = u_p0.x;
        float level;
        if (u_p0.w > 0.5) {
            float c = fract(u_time * 0.55) * 1.8 - 0.4;
            level = clamp(1.0 - abs(x - c) / 0.4, 0.0, 1.0);
            level = level * level;
        } else if (f >= 0.999) {
            level = 1.0;
        } else if (x <= f) {
            level = mix(0.3, 1.0, x / max(f, 0.001));
        } else {
            level = clamp(1.0 - (x - f) / max(u_p0.y, 0.001), 0.0, 1.0) * 0.8;
        }
        level *= u_p0.z;
        if (level > th) {
            float k = u_p0.w > 0.5 ? level : clamp(x / max(f, 0.001), 0.0, 1.0);
            out_color = vec4(mix(u_c1, u_c2, k), 1.0) * on_pixel;
        } else {
            out_color = vec4(u_c0, 1.0) * on_pixel * u_p1.y;
        }
    }
}
"#;

/// Rectangles the backdrop keeps calm, at most this many.
pub const QUIET_MAX: usize = 8;

/// What to draw, in the callback's own rectangle.
#[derive(Clone, Copy)]
pub struct Effect {
    mode: f32,
    time: f32,
    /// Cell size in points.
    cell: f32,
    light: [f32; 2],
    strength: f32,
    reveal: f32,
    p0: [f32; 4],
    p1: [f32; 4],
    colors: [[f32; 3]; 4],
    accent: [f32; 3],
    /// Calm rectangles in points, relative to the callback rect, y down.
    quiet: [[f32; 4]; QUIET_MAX],
    quiet_n: usize,
}

fn rgb(colour: Color32) -> [f32; 3] {
    [
        colour.r() as f32 / 255.0,
        colour.g() as f32 / 255.0,
        colour.b() as f32 / 255.0,
    ]
}

/// The cell size every effect shares, in points.
pub const CELL: f32 = 4.0;

impl Effect {
    fn new(mode: f32, time: f32) -> Self {
        Self {
            mode,
            time,
            cell: CELL,
            light: [0.5, 0.0],
            strength: 1.0,
            reveal: -1.0,
            p0: [0.0; 4],
            p1: [0.0; 4],
            colors: [[0.0; 3]; 4],
            accent: [1.0; 3],
            quiet: [[0.0; 4]; QUIET_MAX],
            quiet_n: 0,
        }
    }

    /// The backdrop. `light` is the light position in the rect's uv space
    /// (x right, y down; above the top edge is fine). `palette` is the
    /// background and three greys, lightest last.
    pub fn rays(
        time: f32,
        light: [f32; 2],
        strength: f32,
        palette: [Color32; 4],
        accent: Color32,
    ) -> Self {
        Self {
            light,
            strength,
            colors: palette.map(rgb),
            accent: rgb(accent),
            // Feather of the quiet rectangles, in points.
            p0: [36.0, 0.0, 0.0, 0.0],
            ..Self::new(0.0, time)
        }
    }

    /// Calm rectangles, in points relative to the rect the effect is
    /// painted over. Extra ones are ignored.
    pub fn with_quiet(mut self, origin: egui::Pos2, rects: &[Rect]) -> Self {
        self.quiet_n = rects.len().min(QUIET_MAX);
        for (slot, rect) in self.quiet.iter_mut().zip(rects) {
            *slot = [
                rect.left() - origin.x,
                rect.top() - origin.y,
                rect.right() - origin.x,
                rect.bottom() - origin.y,
            ];
        }
        self
    }

    /// The same field drawn over a screen, covering a share `1 - progress`
    /// of its cells.
    pub fn dissolving(mut self, progress: f32) -> Self {
        self.reveal = progress.clamp(0.0, 1.0);
        self
    }

    /// A dithered glow around a card. Paint it over the card's rect grown
    /// by `margin` points; the card itself (corner `radius`) stays clear.
    /// `near` lights the cells by the edge, `far` the ones further out.
    /// An arc of `accent` travels slowly round it.
    pub fn edge(
        time: f32,
        margin: f32,
        radius: f32,
        intensity: f32,
        [near, far, accent]: [Color32; 3],
    ) -> Self {
        Self {
            p0: [margin, radius, intensity, 0.0],
            colors: [[0.0; 3], rgb(far), rgb(near), [0.0; 3]],
            accent: rgb(accent),
            ..Self::new(1.0, time)
        }
    }

    /// A bar filled to `fraction`, denser and brighter towards its leading
    /// edge, which breaks up into the dither. `track` shows the empty cells.
    pub fn ramp(time: f32, fraction: f32, from: Color32, to: Color32, track: Color32) -> Self {
        Self {
            cell: 3.0,
            p0: [fraction.clamp(0.0, 1.0), 0.12, 1.0, 0.0],
            p1: [0.0, 1.0, 0.0, 0.0],
            colors: [rgb(track), rgb(from), rgb(to), [0.0; 3]],
            ..Self::new(2.0, time)
        }
    }

    /// A band of light sweeping along a bar: something is being measured.
    pub fn scan(time: f32, from: Color32, to: Color32, track: Color32) -> Self {
        Self {
            p0: [0.0, 0.0, 1.0, 1.0],
            ..Self::ramp(time, 0.0, from, to, track)
        }
    }

    /// A solid block whose cells come and go with `gain` (0..1), in Bayer
    /// order: the code-entry caret.
    pub fn caret(time: f32, gain: f32, colour: Color32) -> Self {
        Self {
            p0: [1.0, 0.1, gain.clamp(0.0, 1.0), 0.0],
            p1: [1.0, 0.0, 0.0, 0.0],
            ..Self::ramp(time, 1.0, colour, colour, colour)
        }
    }

    /// Overrides the cell size, in points.
    pub fn cell(mut self, cell: f32) -> Self {
        self.cell = cell;
        self
    }
}

struct Program {
    program: glow::Program,
    vao: glow::VertexArray,
    rect: Option<glow::UniformLocation>,
    mode: Option<glow::UniformLocation>,
    time: Option<glow::UniformLocation>,
    cell: Option<glow::UniformLocation>,
    light: Option<glow::UniformLocation>,
    strength: Option<glow::UniformLocation>,
    reveal: Option<glow::UniformLocation>,
    p0: Option<glow::UniformLocation>,
    p1: Option<glow::UniformLocation>,
    quiet: Option<glow::UniformLocation>,
    quiet_n: Option<glow::UniformLocation>,
    colors: [Option<glow::UniformLocation>; 4],
    accent: Option<glow::UniformLocation>,
}

static PROGRAM: OnceLock<Option<Arc<Program>>> = OnceLock::new();

/// Compiles the shader. Call once, with the GL context current (at startup).
pub fn init(gl: Option<&glow::Context>) {
    let program = gl.and_then(|gl| match unsafe { compile(gl) } {
        Ok(program) => Some(Arc::new(program)),
        Err(error) => {
            eprintln!("Godrays: shader effects unavailable: {error}");
            None
        }
    });
    let _ = PROGRAM.set(program);
}

/// Whether the effects can be drawn.
pub fn available() -> bool {
    matches!(PROGRAM.get(), Some(Some(_)))
}

unsafe fn compile(gl: &glow::Context) -> Result<Program, String> {
    let version = egui_glow::ShaderVersion::get(gl);
    if !version.is_new_shader_interface() {
        return Err(format!("{version:?} is too old"));
    }
    let header = version.version_declaration();
    let program = gl.create_program()?;
    let mut shaders = Vec::new();
    for (kind, body) in [
        (glow::VERTEX_SHADER, VERTEX),
        (glow::FRAGMENT_SHADER, FRAGMENT),
    ] {
        let shader = gl.create_shader(kind)?;
        gl.shader_source(shader, &format!("{header}{body}"));
        gl.compile_shader(shader);
        if !gl.get_shader_compile_status(shader) {
            let log = gl.get_shader_info_log(shader);
            gl.delete_shader(shader);
            gl.delete_program(program);
            return Err(log);
        }
        gl.attach_shader(program, shader);
        shaders.push(shader);
    }
    gl.link_program(program);
    for shader in shaders {
        gl.detach_shader(program, shader);
        gl.delete_shader(shader);
    }
    if !gl.get_program_link_status(program) {
        let log = gl.get_program_info_log(program);
        gl.delete_program(program);
        return Err(log);
    }
    let vao = gl.create_vertex_array()?;
    let at = |name: &str| gl.get_uniform_location(program, name);
    Ok(Program {
        program,
        vao,
        rect: at("u_rect"),
        mode: at("u_mode"),
        time: at("u_time"),
        cell: at("u_cell"),
        light: at("u_light"),
        strength: at("u_strength"),
        reveal: at("u_reveal"),
        p0: at("u_p0"),
        p1: at("u_p1"),
        quiet: at("u_quiet[0]").or_else(|| at("u_quiet")),
        quiet_n: at("u_quiet_n"),
        colors: [at("u_c0"), at("u_c1"), at("u_c2"), at("u_c3")],
        accent: at("u_accent"),
    })
}

impl Program {
    unsafe fn draw(&self, gl: &glow::Context, info: &egui::PaintCallbackInfo, effect: &Effect) {
        let viewport = info.viewport_in_pixels();
        let ppp = info.pixels_per_point;
        let cell = (effect.cell * ppp).round().max(2.0);
        let height = viewport.height_px.max(1) as f32;
        gl.use_program(Some(self.program));
        gl.bind_vertex_array(Some(self.vao));
        gl.uniform_4_f32(
            self.rect.as_ref(),
            viewport.left_px as f32,
            viewport.from_bottom_px as f32,
            viewport.width_px.max(1) as f32,
            height,
        );
        gl.uniform_1_f32(self.mode.as_ref(), effect.mode);
        gl.uniform_1_f32(self.time.as_ref(), effect.time);
        gl.uniform_1_f32(self.cell.as_ref(), cell);
        gl.uniform_2_f32(self.light.as_ref(), effect.light[0], effect.light[1]);
        gl.uniform_1_f32(self.strength.as_ref(), effect.strength);
        gl.uniform_1_f32(self.reveal.as_ref(), effect.reveal);
        let mut p0 = effect.p0;
        // Lengths given in points.
        match effect.mode as i32 {
            0 => p0[0] *= ppp,
            1 => {
                p0[0] *= ppp;
                p0[1] *= ppp;
            }
            _ => {}
        }
        gl.uniform_4_f32(self.p0.as_ref(), p0[0], p0[1], p0[2], p0[3]);
        let p1 = effect.p1;
        gl.uniform_4_f32(self.p1.as_ref(), p1[0], p1[1], p1[2], p1[3]);
        let mut quiet = [0.0f32; QUIET_MAX * 4];
        for (index, r) in effect.quiet.iter().take(effect.quiet_n).enumerate() {
            // Points, y down -> pixels, y up.
            quiet[index * 4] = r[0] * ppp;
            quiet[index * 4 + 1] = height - r[3] * ppp;
            quiet[index * 4 + 2] = r[2] * ppp;
            quiet[index * 4 + 3] = height - r[1] * ppp;
        }
        gl.uniform_4_f32_slice(self.quiet.as_ref(), &quiet);
        gl.uniform_1_f32(self.quiet_n.as_ref(), effect.quiet_n as f32);
        for (location, colour) in self.colors.iter().zip(effect.colors) {
            gl.uniform_3_f32(location.as_ref(), colour[0], colour[1], colour[2]);
        }
        let a = effect.accent;
        gl.uniform_3_f32(self.accent.as_ref(), a[0], a[1], a[2]);
        gl.draw_arrays(glow::TRIANGLES, 0, 3);
        gl.bind_vertex_array(None);
    }
}

/// Queues `effect` over `rect`. Returns false when shaders are unavailable,
/// so the caller can draw something simpler instead.
pub fn paint(painter: &egui::Painter, rect: Rect, effect: Effect) -> bool {
    let Some(Some(program)) = PROGRAM.get().cloned() else {
        return false;
    };
    let callback = egui_glow::CallbackFn::new(move |info, painter| unsafe {
        program.draw(painter.gl(), &info, &effect);
    });
    painter.add(egui::PaintCallback {
        rect,
        callback: Arc::new(callback),
    });
    true
}
