use std::sync::Arc;

use gpui_kit::RenderImage;
use image::{Frame, RgbaImage};
use smallvec::smallvec;

/// Low-resolution procedural texture dimensions.
/// The `rise` gradient field is ultra-smooth, so GPU bilinear upscaling from
/// 80x52 looks identical while evaluating 3.3x fewer pixels per frame.
pub const FIELD_WIDTH: u32 = 80;
pub const FIELD_HEIGHT: u32 = 52;

const SRGB_LUT_LEN: usize = 512;

/// Base palette from the React Bits GradientASCII component:
/// ['#1e3fd8', '#f6f8ff', '#a5d8ff', '#38bdf8']
const BASE_PALETTE_SRGB: [[f32; 3]; 4] = [
    [0x1e as f32 / 255.0, 0x3f as f32 / 255.0, 0xd8 as f32 / 255.0],
    [0xf6 as f32 / 255.0, 0xf8 as f32 / 255.0, 0xff as f32 / 255.0],
    [0xa5 as f32 / 255.0, 0xd8 as f32 / 255.0, 0xff as f32 / 255.0],
    [0x38 as f32 / 255.0, 0xbd as f32 / 255.0, 0xf8 as f32 / 255.0],
];

/// Deep dark base behind the translucent gradient field (#0b0f17)
const BACKDROP_RGB: [f32; 3] = [11.0 / 255.0, 15.0 / 255.0, 23.0 / 255.0];

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldShape {
    Horizon,
    Pinch,
    Rise,
    Eclipse,
}

#[derive(Clone, Copy, Debug)]
struct Vec2(f32, f32);

impl Vec2 {
    #[inline(always)]
    fn new(x: f32, y: f32) -> Self {
        Self(x, y)
    }

    #[inline(always)]
    fn dot(self, o: Self) -> f32 {
        self.0 * o.0 + self.1 * o.1
    }

    #[inline(always)]
    fn length(self) -> f32 {
        self.dot(self).sqrt()
    }
}

#[inline(always)]
fn fract(x: f32) -> f32 {
    x - x.floor()
}

#[inline(always)]
fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline(always)]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline(always)]
fn hash12(x: f32, y: f32) -> f32 {
    let mut qx = fract(x * 0.1031);
    let mut qy = fract(y * 0.1031);
    let mut qz = fract(x * 0.1031);
    let d = qx * (qy + 33.33) + qy * (qz + 33.33) + qz * (qx + 33.33);
    qx += d;
    qy += d;
    qz += d;
    fract((qx + qy) * qz)
}

#[inline(always)]
fn hash22(px: f32, py: f32) -> Vec2 {
    let mut qx = fract(px * 0.1031);
    let mut qy = fract(py * 0.103);
    let mut qz = fract(px * 0.0973);
    let d = qx * (qy + 33.33) + qy * (qz + 33.33) + qz * (qx + 33.33);
    qx += d;
    qy += d;
    qz += d;
    let rx = fract((qx + qy) * qz) * 2.0 - 1.0;
    let ry = fract((qx + qz) * qy) * 2.0 - 1.0;
    Vec2(rx, ry)
}

#[inline(always)]
fn noise(px: f32, py: f32) -> f32 {
    let ix = px.floor();
    let iy = py.floor();
    let fx = px - ix;
    let fy = py - iy;
    let ux = fx * fx * fx * (fx * (fx * 6.0 - 15.0) + 10.0);
    let uy = fy * fy * fy * (fy * (fy * 6.0 - 15.0) + 10.0);

    let a = hash22(ix, iy).dot(Vec2(fx, fy));
    let b = hash22(ix + 1.0, iy).dot(Vec2(fx - 1.0, fy));
    let c = hash22(ix, iy + 1.0).dot(Vec2(fx, fy - 1.0));
    let d = hash22(ix + 1.0, iy + 1.0).dot(Vec2(fx - 1.0, fy - 1.0));
    0.5 + 0.5 * mix(mix(a, b, ux), mix(c, d, ux), uy)
}

#[inline(always)]
fn to_linear(v: f32) -> f32 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn srgb_to_oklab(rgb: [f32; 3]) -> [f32; 3] {
    let lr = to_linear(rgb[0]);
    let lg = to_linear(rgb[1]);
    let lb = to_linear(rgb[2]);
    let l = (0.4122214708 * lr + 0.5363325363 * lg + 0.0514459929 * lb).cbrt();
    let m = (0.2119034982 * lr + 0.6806995451 * lg + 0.1073969566 * lb).cbrt();
    let s = (0.0883024619 * lr + 0.2817188376 * lg + 0.6299787005 * lb).cbrt();
    [
        0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s,
        1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s,
        0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s,
    ]
}

#[inline(always)]
fn oklab_to_linear_rgb(lab: [f32; 3]) -> [f32; 3] {
    let mut l = lab[0] + 0.3963377774 * lab[1] + 0.2158037573 * lab[2];
    let mut m = lab[0] - 0.1055613458 * lab[1] - 0.0638541728 * lab[2];
    let mut s = lab[0] - 0.0894841775 * lab[1] - 1.2914855480 * lab[2];
    l = l * l * l;
    m = m * m * m;
    s = s * s * s;
    [
        4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
        -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
        -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s,
    ]
}

#[inline(always)]
fn encode_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c < 0.0031308 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

#[inline(always)]
fn sample_tone(ramp: &[[f32; 3]; 4], t: f32) -> ([f32; 3], f32) {
    let x = smoothstep(0.3, 1.0, t) * 3.0;
    let idx = (x.floor() as usize).min(3);
    let next = (idx + 1).min(3);
    let f = x - x.floor();
    let lab = [
        mix(ramp[idx][0], ramp[next][0], f),
        mix(ramp[idx][1], ramp[next][1], f),
        mix(ramp[idx][2], ramp[next][2], f),
    ];
    let alpha = smoothstep(0.0, 0.38, t);
    (lab, alpha)
}

#[inline(always)]
fn shape_horizon(
    p: Vec2,
    aspect: f32,
    time: f32,
    softness: f32,
    audio_lift: f32,
) -> (f32, f32, f32) {
    // Lateral horizon on both left and right edges, gently curving inward
    // and expanding toward the center as microphone energy rises.
    let half_w = 0.5 * aspect.max(1.0);
    let side_x = p.0.abs();
    let side_sign = if p.0 >= 0.0 { 1.0 } else { -1.0 };
    let y = p.1 / 0.5;

    let arch_x = half_w * (0.76 - 0.30 * audio_lift)
        - 0.14 * y * y
        + 0.025 * (time * 0.6 + side_sign * 1.1).sin();
    let soft = mix(0.14, 0.36, softness);
    let edge = side_x - arch_x;
    let rim = (0.42 + 0.26 * audio_lift) * smoothstep(-soft, 0.42, edge);

    let sun_x = half_w * (1.02 - 0.12 * audio_lift);
    let sun_y = 0.24 * (time * 0.31 + side_sign * 1.4).sin();
    let spread = Vec2::new(
        (side_x - sun_x) / (0.62 * half_w),
        (p.1 - sun_y) / 0.78,
    )
    .length();
    let sky = mix(0.58 + 0.18 * audio_lift, 1.0, smoothstep(0.18, 0.95, spread));
    let blend = smoothstep(0.08, 0.52, edge);
    (rim.clamp(0.0, 1.0), sky.clamp(0.0, 1.0), blend)
}

#[inline(always)]
fn shape_pinch(p: Vec2, aspect: f32, time: f32, softness: f32) -> (f32, f32, f32) {
    let span = 0.5 * aspect.max(0.75);
    let x = p.0 / span;
    let sway = 0.02 * (x * 1.7 + time * 0.55).sin();
    let breathe = 1.0 + 0.06 * (time * 0.8).sin();
    let width = (0.13 + 0.22 * x * x) * breathe * mix(0.85, 1.2, softness);
    let y = (p.1 - sway).abs() / width;
    let t = (-y.powf(2.2)).exp() * (0.42 + 0.58 * (-x * x * 1.8).exp());
    (t, t, 0.0)
}

#[inline(always)]
fn shape_rise(p: Vec2, aspect: f32, time: f32, softness: f32, audio_lift: f32) -> (f32, f32, f32) {
    let wide = aspect.max(0.9);
    let cx = 0.06 * (time * 0.45).sin() * wide;
    let cy = -0.72 + 0.14 * audio_lift;
    let rx = (0.82 + 0.24 * audio_lift) * wide;
    let ry = (0.62 + 0.36 * audio_lift) * (1.0 + 0.05 * (time * 0.8).sin());
    let d = Vec2::new((p.0 - cx) / rx, (p.1 - cy) / ry).length();
    let soft = mix(0.6, 1.15, softness);
    let t = ((1.0 - d).clamp(0.0, 1.0).powf(soft) * (1.28 + 0.42 * audio_lift)).clamp(0.0, 1.0);
    (t, t, 0.0)
}

#[inline(always)]
fn shape_eclipse(p: Vec2, aspect: f32, time: f32, softness: f32) -> (f32, f32, f32) {
    let fit = (aspect * 1.25).min(1.0);
    let r = 0.23 * fit * (1.0 + 0.015 * (time * 0.9).sin());
    let angle = p.1.atan2(p.0);
    let rays = noise(angle.cos() * 2.2 + time * 0.08, angle.sin() * 2.2 + time * 0.08) * 0.8 + 0.6;
    let d = p.length() - r;
    let reach = mix(0.07, 0.15, softness) * rays * fit;
    let t = smoothstep(-0.006, 0.006 + 0.02 * softness, d) * (-(d.max(0.0)) / reach).exp();
    (t, t, 0.0)
}

/// Fast separable Gaussian blur directly on the low-res RGB field buffer.
/// Uses the same 5-tap kernel weights as the React Bits BLUR shader; on an
/// 80x52 grid this costs ~0.04ms and yields a creamy ~50px frosted glow once
/// upscaled bilinearly by the GPU.
fn blur_rgb_separable(
    src: &mut [[f32; 3]],
    tmp: &mut [[f32; 3]],
    w: usize,
    h: usize,
    radius: usize,
) {
    const W0: f32 = 0.22702703;
    const W1: f32 = 0.31621622;
    const W2: f32 = 0.07027027;
    let step1 = radius;
    let step2 = radius * 2;

    // Horizontal pass: src -> tmp
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let xm2 = x.saturating_sub(step2);
            let xm1 = x.saturating_sub(step1);
            let xp1 = (x + step1).min(w - 1);
            let xp2 = (x + step2).min(w - 1);

            let c0 = src[row + x];
            let l1 = src[row + xm1];
            let r1 = src[row + xp1];
            let l2 = src[row + xm2];
            let r2 = src[row + xp2];

            tmp[row + x] = [
                c0[0] * W0 + (l1[0] + r1[0]) * W1 + (l2[0] + r2[0]) * W2,
                c0[1] * W0 + (l1[1] + r1[1]) * W1 + (l2[1] + r2[1]) * W2,
                c0[2] * W0 + (l1[2] + r1[2]) * W1 + (l2[2] + r2[2]) * W2,
            ];
        }
    }

    // Vertical pass: tmp -> src
    for y in 0..h {
        let ym2 = y.saturating_sub(step2) * w;
        let ym1 = y.saturating_sub(step1) * w;
        let y0 = y * w;
        let yp1 = (y + step1).min(h - 1) * w;
        let yp2 = (y + step2).min(h - 1) * w;
        for x in 0..w {
            let c0 = tmp[y0 + x];
            let u1 = tmp[ym1 + x];
            let d1 = tmp[yp1 + x];
            let u2 = tmp[ym2 + x];
            let d2 = tmp[yp2 + x];

            src[y0 + x] = [
                c0[0] * W0 + (u1[0] + d1[0]) * W1 + (u2[0] + d2[0]) * W2,
                c0[1] * W0 + (u1[1] + d1[1]) * W1 + (u2[1] + d2[1]) * W2,
                c0[2] * W0 + (u1[2] + d1[2]) * W1 + (u2[2] + d2[2]) * W2,
            ];
        }
    }
}

pub struct ReactiveFieldRenderer {
    shape: FieldShape,
    ramp_lab: [[f32; 3]; 4],
    srgb_lut: [f32; SRGB_LUT_LEN],
    time: f32,
    wave_phase: f32,
    envelope: f32,
    frame_seed: f32,
}

impl ReactiveFieldRenderer {
    pub fn new(shape: FieldShape) -> Self {
        let ramp_lab = [
            srgb_to_oklab(BASE_PALETTE_SRGB[0]),
            srgb_to_oklab(BASE_PALETTE_SRGB[1]),
            srgb_to_oklab(BASE_PALETTE_SRGB[2]),
            srgb_to_oklab(BASE_PALETTE_SRGB[3]),
        ];
        let mut srgb_lut = [0.0f32; SRGB_LUT_LEN];
        for (i, slot) in srgb_lut.iter_mut().enumerate() {
            let lin = i as f32 / (SRGB_LUT_LEN - 1) as f32;
            *slot = encode_srgb(lin);
        }
        Self {
            shape,
            ramp_lab,
            srgb_lut,
            time: 0.0,
            wave_phase: 0.0,
            envelope: 0.0,
            frame_seed: 0.0,
        }
    }

    #[inline(always)]
    fn encode_srgb_fast(&self, c: f32) -> f32 {
        let idx = ((c.clamp(0.0, 1.0) * (SRGB_LUT_LEN - 1) as f32) + 0.5) as usize;
        self.srgb_lut[idx.min(SRGB_LUT_LEN - 1)]
    }

    /// Advances the continuous breathing wave + microphone envelope follower.
    /// Returns true if audio energy is actively animating (used to switch between
    /// 30 FPS active reaction and ~15 FPS calm idle breathing).
    pub fn step(&mut self, dt_secs: f32, mic_level: f32) -> bool {
        let dt = dt_secs.clamp(0.001, 0.1);
        let target = mic_level.clamp(0.0, 1.0);

        // Fast attack (~35ms) when voice hits, smooth organic release (~280ms)
        let tau = if target > self.envelope { 0.035 } else { 0.28 };
        let coeff = 1.0 - (-dt / tau).exp();
        self.envelope += (target - self.envelope) * coeff;
        if self.envelope < 0.0005 && target < 0.0005 {
            self.envelope = 0.0;
        }

        // Continuous slow breathing wave, accelerated gently by microphone signal
        self.wave_phase = (self.wave_phase + dt * (1.15 + self.envelope * 2.4)) % std::f32::consts::TAU;
        self.time += dt * (0.45 + self.envelope * 1.55);
        self.frame_seed = (self.frame_seed + 1.0) % 97.0;

        self.envelope > 0.015 || target > 0.015
    }

    /// Evaluates the FIELD shader + separable Gaussian blur directly on the
    /// low-res buffer and packs into a BGRA `RenderImage` for GPUI.
    pub fn render_frame(&self, aspect: f32) -> Arc<RenderImage> {
        let w = FIELD_WIDTH as usize;
        let h = FIELD_HEIGHT as usize;
        let mut field_rgb = vec![[0.0f32; 3]; w * h];
        let mut blur_tmp = vec![[0.0f32; 3]; w * h];
        let mut buf = vec![0u8; w * h * 4];

        let aspect = aspect.clamp(0.5, 3.0);
        // Smooth wave breathing (0..1) combined with microphone envelope
        let breath_wave = 0.5 + 0.5 * self.wave_phase.sin();
        let audio = self.envelope;

        // Glow parameter modulated by wave + audio signal (inspired by React Bits glow wave)
        let glow_factor = 0.46 + 0.18 * breath_wave + 0.88 * audio;
        let scale = 0.94 + 0.05 * breath_wave + 0.28 * audio;
        let softness = (0.55 + 0.10 * breath_wave + 0.22 * audio).clamp(0.0, 1.0);
        let flow = 0.48 + 0.15 * breath_wave + 0.72 * audio;
        let audio_lift = 0.14 * breath_wave + 0.86 * audio;
        let time = self.time;
        let flow_amp = if self.shape == FieldShape::Eclipse {
            0.04
        } else {
            0.18
        };

        let inv_w = 1.0 / (w as f32);
        let inv_h = 1.0 / (h as f32);

        for py in 0..h {
            // Flip Y so vUv.y = 0 is bottom of the window (matching WebGL)
            let v_uv_y = 1.0 - (py as f32 + 0.5) * inv_h;
            let p_y = v_uv_y - 0.5;
            let row = py * w;

            for px in 0..w {
                let v_uv_x = (px as f32 + 0.5) * inv_w;
                let p_x = (v_uv_x - 0.5) * aspect;

                let mut qx = p_x / scale;
                let mut qy = p_y / scale;

                let wx = noise(qx * 1.6, qy * 1.6 + time * 0.3) - 0.5;
                let wy = noise(qx * 1.6 + 4.3, qy * 1.6 - time * 0.24) - 0.5;
                qx += wx * flow * flow_amp;
                qy += wy * flow * flow_amp;
                let q = Vec2::new(qx, qy);

                let (sx, sy, sz) = match self.shape {
                    FieldShape::Horizon => shape_horizon(q, aspect, time, softness, audio_lift),
                    FieldShape::Pinch => shape_pinch(q, aspect, time, softness),
                    FieldShape::Rise => shape_rise(q, aspect, time, softness, audio_lift),
                    FieldShape::Eclipse => shape_eclipse(q, aspect, time, softness),
                };

                let (lab_a, alpha_a) = sample_tone(&self.ramp_lab, sx.clamp(0.0, 1.0));
                let (lab, alpha) = if sz > 0.0001 {
                    let (lab_b, alpha_b) = sample_tone(&self.ramp_lab, sy.clamp(0.0, 1.0));
                    (
                        [
                            mix(lab_a[0], lab_b[0], sz),
                            mix(lab_a[1], lab_b[1], sz),
                            mix(lab_a[2], lab_b[2], sz),
                        ],
                        mix(alpha_a, alpha_b, sz),
                    )
                } else {
                    (lab_a, alpha_a)
                };

                let lin = oklab_to_linear_rgb(lab);
                let sr = self.encode_srgb_fast(lin[0]);
                let sg = self.encode_srgb_fast(lin[1]);
                let sb = self.encode_srgb_fast(lin[2]);

                let field_alpha = (alpha * glow_factor).clamp(0.0, 1.0);
                let boost = 1.0 + 0.28 * audio * alpha;

                field_rgb[row + px] = [
                    (BACKDROP_RGB[0] * (1.0 - field_alpha * 0.72) + sr * field_alpha * boost)
                        .clamp(0.0, 1.0),
                    (BACKDROP_RGB[1] * (1.0 - field_alpha * 0.72) + sg * field_alpha * boost)
                        .clamp(0.0, 1.0),
                    (BACKDROP_RGB[2] * (1.0 - field_alpha * 0.72) + sb * field_alpha * boost)
                        .clamp(0.0, 1.0),
                ];
            }
        }

        // Multi-stage separable Gaussian blur directly on the 80x52 grid:
        // progressive radii (1 -> 2 -> 4 -> 3 -> 1) yield an ultra-creamy
        // ~120px frosted diffusion across the window for <0.1ms/frame.
        blur_rgb_separable(&mut field_rgb, &mut blur_tmp, w, h, 1);
        blur_rgb_separable(&mut field_rgb, &mut blur_tmp, w, h, 2);
        blur_rgb_separable(&mut field_rgb, &mut blur_tmp, w, h, 4);
        blur_rgb_separable(&mut field_rgb, &mut blur_tmp, w, h, 3);
        blur_rgb_separable(&mut field_rgb, &mut blur_tmp, w, h, 1);

        // Clamp-extrude the outer 1-texel apron so GPU bilinear sampling near
        // the viewport edges (combined with overscan clipping) never blends
        // against neighboring DirectX sprite atlas tiles.
        for y in 1..(h - 1) {
            let row = y * w;
            field_rgb[row] = field_rgb[row + 1];
            field_rgb[row + w - 1] = field_rgb[row + w - 2];
        }
        for x in 0..w {
            field_rgb[x] = field_rgb[w + x];
            field_rgb[(h - 1) * w + x] = field_rgb[(h - 2) * w + x];
        }

        for py in 0..h {
            let row = py * w;
            let row_offset = row * 4;
            for px in 0..w {
                let c = field_rgb[row + px];
                let dither = (hash12(px as f32 + self.frame_seed * 13.7, py as f32) - 0.5) / 255.0;
                let out_r = (c[0] + dither).clamp(0.0, 1.0);
                let out_g = (c[1] + dither).clamp(0.0, 1.0);
                let out_b = (c[2] + dither).clamp(0.0, 1.0);

                // GPUI RenderImage expects BGRA byte order
                let idx = row_offset + px * 4;
                buf[idx] = (out_b * 255.0 + 0.5) as u8;
                buf[idx + 1] = (out_g * 255.0 + 0.5) as u8;
                buf[idx + 2] = (out_r * 255.0 + 0.5) as u8;
                buf[idx + 3] = 255;
            }
        }

        let rgba = RgbaImage::from_raw(FIELD_WIDTH, FIELD_HEIGHT, buf)
            .expect("valid BGRA buffer size");
        Arc::new(RenderImage::new(smallvec![Frame::new(rgba)]))
    }
}
