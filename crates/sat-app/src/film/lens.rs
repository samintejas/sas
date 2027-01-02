//! The camera: the window as a sheet in space, seen through a lens, with what
//! is out of focus and what moves blurred, and words over it.

use sat_theme::Rgba;
use sat_ui::paint::{Align, Face, Fonts, Painter, TextStyle};
use vello::kurbo::{Affine, BezPath, Point, Rect, Stroke};
use vello::peniko::{Color, Fill};
use vello::wgpu;
use vello::{AaConfig, RenderParams, Scene};

use super::{Shot, WIN};

/// Where the camera is, for one frame.
#[derive(Debug, Clone, Copy)]
pub struct Pose {
    /// The point in the middle of the picture.
    pub focus: Point,
    /// How many points of the window are in view, from top to bottom.
    pub height: f64,
    pub yaw: f64,
    pub pitch: f64,
    pub roll: f64,
    pub open: f64,
}

/// A pose as a place and three directions.
pub struct Cam {
    eye: [f64; 3],
    right: [f64; 3],
    down: [f64; 3],
    ahead: [f64; 3],
    dist: f64,
}

/// Half the picture's height at distance 1: a longish lens.
const TAN: f64 = 0.28;

impl Cam {
    fn new(p: &Pose) -> Cam {
        let (sy, cy) = p.yaw.to_radians().sin_cos();
        let (sp, cp) = p.pitch.to_radians().sin_cos();
        let (sr, cr) = p.roll.to_radians().sin_cos();
        let turn = |v: [f64; 3]| {
            let [x, y, z] = v;
            let (x, y) = (x * cr - y * sr, x * sr + y * cr);
            let (y, z) = (y * cp - z * sp, y * sp + z * cp);
            [x * cy + z * sy, y, -x * sy + z * cy]
        };
        let (right, down, ahead) = (turn([1.0, 0.0, 0.0]), turn([0.0, 1.0, 0.0]), turn([0.0, 0.0, 1.0]));
        let dist = p.height / (2.0 * TAN);
        let eye = [p.focus.x - ahead[0] * dist, p.focus.y - ahead[1] * dist, -ahead[2] * dist];
        Cam { eye, right, down, ahead, dist }
    }

    /// The point of the window seen at (x, y) of the picture, each from -1 to 1.
    fn sees(&self, x: f64, y: f64, aspect: f64) -> Point {
        let d: [f64; 3] =
            std::array::from_fn(|i| self.ahead[i] + self.right[i] * x * aspect * TAN + self.down[i] * y * TAN);
        let k = -self.eye[2] / d[2];
        Point::new(self.eye[0] + d[0] * k, self.eye[1] + d[1] * k)
    }

    fn put(&self, out: &mut Vec<f32>) {
        for (v, w) in [(self.eye, 0.0), (self.right, 0.0), (self.down, 0.0), (self.ahead, self.dist)] {
            out.extend(v.map(|x| x as f32));
            out.push(w as f32);
        }
    }
}

const SHADER: &str = r#"
struct U {
    a: mat4x4f, b: mat4x4f,
    part: vec4f,   // the piece of the window in the texture
    win: vec4f,    // size, corner, aperture
    out: vec4f,    // size, tan, frame
    desk: vec4f,   // colour, and how much the end card covers
}
@group(0) @binding(0) var<uniform> u: U;
@group(0) @binding(1) var sheet: texture_2d<f32>;
@group(0) @binding(2) var words: texture_2d<f32>;
@group(0) @binding(3) var smp: sampler;

@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let p = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    return vec4f(p * 2.0 - 1.0, 0.0, 1.0);
}

fn box_dist(p: vec2f, r: f32) -> f32 {
    let h = u.win.xy * 0.5;
    let q = abs(p - h) - h + r;
    return length(max(q, vec2f(0.0))) + min(max(q.x, q.y), 0.0) - r;
}

fn seen(p: vec2f) -> vec3f {
    let d = box_dist(p, u.win.z);
    if d < 0.0 {
        return textureSampleLevel(sheet, smp, (p - u.part.xy) / u.part.zw, 0.0).rgb;
    }
    // the desk, lit from above left, with the window's shadow on it
    let c = (p - u.win.xy * vec2f(0.4, 0.25)) / u.win.x;
    var desk = u.desk.rgb * (1.12 - 0.42 * clamp(length(c), 0.0, 1.5));
    let s = box_dist(p - vec2f(0.0, 26.0), 30.0);
    desk *= 1.0 - 0.42 * exp(-max(s, 0.0) / 46.0) ;
    desk *= 1.0 - 0.25 * exp(-d / 5.0);
    return desk;
}

@fragment fn fs(@builtin(position) at: vec4f) -> @location(0) vec4f {
    let uv = (at.xy / u.out.xy * 2.0 - 1.0) * vec2f(u.out.x / u.out.y, 1.0) * u.out.z;
    let f = u.out.w % 64.0;
    let px = at.xy + 5.588238 * f;
    let noise = fract(52.9829189 * fract(0.06711056 * px.x + 0.00583715 * px.y));
    var sum = vec3f(0.0);
    const N = 28;
    for (var i = 0; i < N; i++) {
        let k = f32(i);
        let t = fract(k * 0.61803399 + noise) * 0.5;
        let m = u.a * (1.0 - t) + u.b * t;
        let jitter = (vec2f(fract(k * 0.7548777 + noise), fract(k * 0.5698403 + noise)) - 0.5) / u.out.y * 2.0 * u.out.z;
        let v = uv + jitter * 0.9;
        let dir = m[3].xyz + m[1].xyz * v.x + m[2].xyz * v.y;
        let sharp = m[0].xyz + dir * m[3].w;
        let r = sqrt((k + 0.5) / f32(N)) * u.win.w * m[3].w;
        let g = k * 2.3999632 + noise * 6.2831853;
        let eye = m[0].xyz + (m[1].xyz * cos(g) + m[2].xyz * sin(g)) * r;
        let d = sharp - eye;
        let p = eye + d * (-eye.z / d.z);
        sum += seen(p.xy);
    }
    var c = sum / f32(N);
    let q = at.xy / u.out.xy - 0.5;
    c *= 1.0 - 0.13 * smoothstep(0.3, 1.0, length(q * vec2f(1.1, 1.0)) * 1.25);
    c = mix(c, vec3f(0.055, 0.055, 0.06), u.desk.w);
    let o = textureLoad(words, vec2i(at.xy), 0);
    c = c * (1.0 - o.a) + o.rgb;
    // a little noise hides the steps in the gradients
    return vec4f(c + (noise - 0.5) / 255.0, 1.0);
}
"#;

pub struct Lens {
    gpu: sat_ui::gfx::Gpu,
    pub size: (u32, u32),
    sheet: wgpu::Texture,
    words: wgpu::Texture,
    target: wgpu::Texture,
    uniforms: wgpu::Buffer,
    back: wgpu::Buffer,
    pipe: wgpu::RenderPipeline,
    bind: wgpu::BindGroup,
    /// The words drawn last.
    drawn: Option<(String, i64, i64)>,
}

impl Lens {
    pub fn new(size: (u32, u32)) -> Lens {
        let gpu = sat_ui::gfx::Gpu::headless().expect("a gpu");
        eprintln!("filming on {}", gpu.adapter_name);
        let dev = &gpu.device;
        let tex = |w: u32, h: u32, usage| {
            dev.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage,
                view_formats: &[],
            })
        };
        let drawn = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING;
        let (w, h) = size;
        let sheet = tex((w * 5 / 4).min(8192), (h * 5 / 4).min(8192), drawn);
        let words = tex(w, h, drawn);
        let target = tex(w, h, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
        let buf = |size: u64, usage| {
            dev.create_buffer(&wgpu::BufferDescriptor { label: None, size, usage, mapped_at_creation: false })
        };
        let uniforms = buf(192, wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST);
        let back = buf(row(w) as u64 * h as u64, wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
        let module = dev.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipe = dev.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::TextureFormat::Rgba8Unorm.into())],
            }),
            multiview_mask: None,
            cache: None,
        });
        let smp = dev.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let (sv, wv) = (sheet.create_view(&Default::default()), words.create_view(&Default::default()));
        let bind = dev.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipe.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniforms.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(&sv) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(&wv) },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::Sampler(&smp) },
            ],
        });
        Lens { gpu, size, sheet, words, target, uniforms, back, pipe, bind, drawn: None }
    }

    fn vello(&mut self, scene: &Scene, words: bool, base: Color) {
        let t = if words { &self.words } else { &self.sheet };
        let params = RenderParams {
            base_color: base,
            width: t.width(),
            height: t.height(),
            antialiasing_method: AaConfig::Area,
        };
        let view = t.create_view(&Default::default());
        let g = &mut self.gpu;
        g.renderer.render_to_texture(&g.device, &g.queue, scene, &view, &params).expect("renders");
    }

    /// A frame of film: the window `scene` from `pose` on the way to `next`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn shoot(
        &mut self,
        scene: &Scene,
        base: Color,
        pose: &Pose,
        next: &Pose,
        shot: &Shot,
        fonts: &mut Fonts,
        i: usize,
    ) -> Vec<u8> {
        let (w, h) = self.size;
        let aspect = w as f64 / h as f64;
        let (a, b) = (Cam::new(pose), Cam::new(next));
        // the piece of the window in view, as sharp as the picture
        let mut part: Option<Rect> = None;
        for c in [&a, &b] {
            for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let p = c.sees(x, y, aspect);
                part = Some(part.map_or(Rect::from_points(p, p), |r| r.union_pt(p)));
            }
        }
        let window = Rect::new(0.0, 0.0, WIN.0, WIN.1);
        let part = part.unwrap().inflate(pose.height * 0.02, pose.height * 0.02).intersect(window);
        let (tw, th) = (self.sheet.width() as f64, self.sheet.height() as f64);
        let scale = (tw / part.width()).min(th / part.height()).min(h as f64 / pose.height * 1.3);
        let to_sheet = Affine::scale(scale) * Affine::translate(-part.origin().to_vec2());
        let mut s = Scene::new();
        s.append(scene, Some(to_sheet));
        if shot.end < 0.5 {
            pointer(&mut s, to_sheet, shot, (pose.height / 900.0).powf(0.62));
        }
        self.vello(&s, false, base);
        self.write_words(shot, fonts);

        let mut v: Vec<f32> = Vec::with_capacity(48);
        a.put(&mut v);
        b.put(&mut v);
        v.extend([part.x0, part.y0, tw / scale, th / scale].map(|x| x as f32));
        v.extend([WIN.0, WIN.1, 11.0, pose.open * 0.011].map(|x| x as f32));
        v.extend([w as f32, h as f32, TAN as f32, i as f32]);
        v.extend([0.80, 0.80, 0.815, smoothstep(shot.end) as f32]);
        let bytes: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
        let g = &mut self.gpu;
        g.queue.write_buffer(&self.uniforms, 0, &bytes);
        let mut enc = g.device.create_command_encoder(&Default::default());
        {
            let view = self.target.create_view(&Default::default());
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipe);
            pass.set_bind_group(0, &self.bind, &[]);
            pass.draw(0..3, 0..1);
        }
        enc.copy_texture_to_buffer(
            self.target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &self.back,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(row(w)), rows_per_image: None },
            },
            self.target.size(),
        );
        g.queue.submit([enc.finish()]);
        let slice = self.back.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        g.device.poll(wgpu::PollType::wait_indefinitely()).expect("the gpu answers");
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        {
            let data = slice.get_mapped_range().expect("mapped");
            for y in 0..h as usize {
                let at = y * row(w) as usize;
                out.extend_from_slice(&data[at..at + w as usize * 4]);
            }
        }
        self.back.unmap();
        out
    }

    /// The word in the corner, and the end card.
    fn write_words(&mut self, shot: &Shot, fonts: &mut Fonts) {
        let key = (shot.word.0.to_string(), (shot.word.1 * 60.0) as i64, (shot.end * 120.0) as i64);
        if self.drawn.as_ref() == Some(&key) {
            return;
        }
        self.drawn = Some(key);
        let mut scene = Scene::new();
        {
            let mut p = Painter { scene: &mut scene, fonts };
            let white = |a: f64| Rgba::new(255, 255, 255, (a.clamp(0.0, 1.0) * 255.0) as u8);
            let (word, on) = (shot.word.0, smoothstep(shot.word.1));
            if on > 0.0 {
                let st = TextStyle { face: Face::Sans, size: 42.0, ..TextStyle::sans(42.0, white(on)) }.medium();
                let tw = p.fonts.measure(word, &st) as f64;
                let y = 972.0 + (1.0 - on) * 10.0;
                let r = Rect::new(80.0, y - 40.0, 80.0 + tw + 56.0, y + 40.0);
                p.rrect(r, 10.0, Rgba::new(14, 14, 16, (on * 225.0) as u8));
                p.text(108.0, y, word, &st, Align::Left);
            }
            let end = smoothstep((shot.end - 0.35) / 0.65);
            if end > 0.0 {
                let st = TextStyle::sans(120.0, white(end)).medium();
                p.text(960.0, 520.0, "Signals", &st, Align::Center);
            }
        }
        let mut s = Scene::new();
        s.append(&scene, Some(Affine::scale(self.size.1 as f64 / 1080.0)));
        self.vello(&s, true, Color::TRANSPARENT);
    }
}

fn row(w: u32) -> u32 {
    (w * 4).div_ceil(256) * 256
}

fn smoothstep(x: f64) -> f64 {
    let x = x.clamp(0.0, 1.0);
    x * x * (3.0 - 2.0 * x)
}

/// The mouse pointer, smaller while the button is down, with a ring.
fn pointer(s: &mut Scene, to: Affine, shot: &Shot, size: f64) {
    let at = to * Affine::translate(shot.mouse.to_vec2());
    if shot.down > 0.0 {
        let ring = vello::kurbo::Circle::new((0.0, 0.0), (7.0 + 8.0 * shot.down) * size);
        s.fill(Fill::NonZero, at, Color::from_rgba8(20, 20, 24, (40.0 * shot.down) as u8), None, &ring);
    }
    let k = size * 1.55 * (1.0 - 0.12 * shot.down);
    let mut p = BezPath::new();
    p.move_to((0.0, 0.0));
    for q in [(0.0, 16.6), (3.9, 13.0), (6.5, 19.0), (9.2, 17.8), (6.6, 12.0), (11.8, 11.6)] {
        p.line_to(q);
    }
    p.close_path();
    let arrow = at * Affine::scale(k);
    for (i, a) in [(3.0, 22u8), (2.0, 26), (1.0, 30)] {
        let soft = arrow * Affine::translate((0.5, 1.1));
        s.stroke(&Stroke::new(1.2 + i), soft, Color::from_rgba8(0, 0, 0, a), None, &p);
    }
    s.stroke(&Stroke::new(2.6), arrow, Color::WHITE, None, &p);
    s.fill(Fill::NonZero, arrow, Color::from_rgba8(16, 16, 18, 255), None, &p);
}
