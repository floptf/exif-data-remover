use eframe::egui::{
    self, Color32, LayerId, Mesh, Order, Painter, Pos2, Rect, Shape, TextureId, Vec2,
};
use eframe::epaint::Vertex;

fn rand01(seed: u32) -> f32 {
    let mut x = seed.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    x = (x ^ (x >> 16)).wrapping_mul(2_246_822_519);
    x = (x ^ (x >> 13)).wrapping_mul(3_266_489_917);
    x ^= x >> 16;
    (x & 0x00FF_FFFF) as f32 / 16_777_215.0
}

struct Particle {
    home: Pos2,
    half: Vec2,
    uv_min: Pos2,
    uv_max: Pos2,
    delay: f32,
    drift: Vec2,
    swirl_amp: Vec2,
    swirl_freq: f32,
    phase: f32,
    spin: f32,
    life: f32,
    red_tint: f32,
}

struct Spark {
    origin: Pos2,
    delay: f32,
    drift: Vec2,
    life: f32,
    radius: f32,
    phase: f32,
    color: Color32,
}

pub struct Dust {
    texture: TextureId,
    particles: Vec<Particle>,
    sparks: Vec<Spark>,
    start: f64,
    duration: f32,
}

impl Dust {
    pub fn new(texture: TextureId, image_rect: Rect, now: f64) -> Self {
        let cell = 4.4f32;
        let cols = ((image_rect.width() / cell).round() as usize).clamp(28, 120);
        let rows = ((image_rect.height() / cell).round() as usize).clamp(18, 90);
        let cw = image_rect.width() / cols as f32;
        let ch = image_rect.height() / rows as f32;
        let mut particles = Vec::with_capacity(cols * rows);
        let mut max_end = 0.9f32;
        let mut seed = 17u32;
        for row in 0..rows {
            for col in 0..cols {
                seed = seed.wrapping_add(1);
                let r1 = rand01(seed.wrapping_mul(3));
                let r2 = rand01(seed.wrapping_mul(5).wrapping_add(11));
                let r3 = rand01(seed.wrapping_mul(7).wrapping_add(23));
                let r4 = rand01(seed.wrapping_mul(11).wrapping_add(37));
                let nx = (col as f32 + 0.5) / cols as f32;
                let ny = (row as f32 + 0.5) / rows as f32;
                let delay = 0.05 + nx * 0.32 + (1.0 - ny) * 0.07 + r1 * 0.17;
                let life = 0.58 + r2 * 0.36;
                let speed = 95.0 + r3 * 120.0;
                let drift = Vec2::new(speed, -18.0 - r4 * 46.0 + (r2 - 0.5) * 24.0);
                let amp = 5.0 + r4 * 15.0;
                let center_x = image_rect.min.x + (col as f32 + 0.5) * cw;
                let center_y = image_rect.min.y + (row as f32 + 0.5) * ch;
                let overlap = 0.35f32;
                let half = Vec2::new(cw * 0.5 + overlap, ch * 0.5 + overlap);
                let u_inset = overlap / image_rect.width();
                let v_inset = overlap / image_rect.height();
                let u0 = (col as f32 / cols as f32 - u_inset).clamp(0.0, 1.0);
                let v0 = (row as f32 / rows as f32 - v_inset).clamp(0.0, 1.0);
                let u1 = ((col + 1) as f32 / cols as f32 + u_inset).clamp(0.0, 1.0);
                let v1 = ((row + 1) as f32 / rows as f32 + v_inset).clamp(0.0, 1.0);
                max_end = max_end.max(delay + life);
                particles.push(Particle {
                    home: Pos2::new(center_x, center_y),
                    half,
                    uv_min: Pos2::new(u0, v0),
                    uv_max: Pos2::new(u1, v1),
                    delay,
                    drift,
                    swirl_amp: Vec2::new(amp, amp * (0.45 + r1 * 0.5)),
                    swirl_freq: 4.5 + r3 * 5.5,
                    phase: r4 * std::f32::consts::TAU,
                    spin: (r1 - 0.5) * 2.8 + nx * 0.8,
                    life,
                    red_tint: if r4 > 0.86 { 0.38 } else { 0.06 },
                });
            }
        }
        let spark_count = ((cols * rows) / 14).clamp(90, 260);
        let mut sparks = Vec::with_capacity(spark_count);
        for i in 0..spark_count {
            let s = i as u32 + 1000;
            let a = rand01(s.wrapping_mul(3) + 1);
            let b = rand01(s.wrapping_mul(5) + 2);
            let c = rand01(s.wrapping_mul(7) + 3);
            let d = rand01(s.wrapping_mul(11) + 4);
            let origin = Pos2::new(
                image_rect.min.x + a * image_rect.width(),
                image_rect.min.y + b * image_rect.height(),
            );
            let col = if c > 0.84 {
                Color32::from_rgb(255, 62, 56)
            } else if c > 0.55 {
                Color32::from_rgb(230, 230, 236)
            } else {
                Color32::from_rgb(160, 160, 170)
            };
            sparks.push(Spark {
                origin,
                delay: 0.06 + a * 0.44,
                drift: Vec2::new(70.0 + c * 110.0, -30.0 - d * 70.0),
                life: 0.45 + d * 0.45,
                radius: 0.7 + b * 1.15,
                phase: a * std::f32::consts::TAU,
                color: col,
            });
        }
        Dust {
            texture,
            particles,
            sparks,
            start: now,
            duration: max_end + 0.12,
        }
    }

    pub fn elapsed(&self, now: f64) -> f32 {
        (now - self.start) as f32
    }

    pub fn is_finished(&self, now: f64) -> bool {
        self.elapsed(now) >= self.duration
    }

    pub fn draw(&self, ctx: &egui::Context, now: f64, viewport: Rect) -> bool {
        let t = self.elapsed(now);
        if t >= self.duration {
            return false;
        }
        let painter: Painter = ctx.layer_painter(LayerId::new(
            Order::Foreground,
            egui::Id::unique("dust-overlay"),
        ));
        let mut mesh = Mesh::with_texture(self.texture);
        mesh.vertices.reserve(self.particles.len() * 4);
        mesh.indices.reserve(self.particles.len() * 6);
        for p in &self.particles {
            let age = t - p.delay;
            let (pos, angle, scale, alpha, tint_mix) = if age <= 0.0 {
                (p.home, 0.0f32, 1.0f32, 1.0f32, 0.0f32)
            } else {
                let progress = (age / p.life).clamp(0.0, 1.0);
                if progress >= 1.0 {
                    continue;
                }
                let ease = 1.0 - (1.0 - progress).powi(2);
                let travel = age * (1.0 - 0.22 * progress);
                let wobble_x = (age * p.swirl_freq + p.phase).sin() * p.swirl_amp.x * ease;
                let wobble_y =
                    (age * p.swirl_freq * 0.83 + p.phase * 1.7).cos() * p.swirl_amp.y * ease;
                let px = p.home.x + p.drift.x * travel + wobble_x;
                let py = p.home.y + p.drift.y * travel + wobble_y - 18.0 * progress * progress;
                let angle = p.spin * age + 0.35 * wobble_x / p.swirl_amp.x.max(1.0);
                let scale = 1.0 - 0.58 * progress.powf(1.15);
                let alpha = (1.0 - progress).powf(1.25);
                (Pos2::new(px, py), angle, scale, alpha, progress)
            };
            if pos.x < viewport.min.x - 30.0
                || pos.x > viewport.max.x + 30.0
                || pos.y < viewport.min.y - 30.0
                || pos.y > viewport.max.y + 30.0
            {
                continue;
            }
            let hx = p.half.x * scale;
            let hy = p.half.y * scale;
            let (s, c) = angle.sin_cos();
            let corners = [(-hx, -hy), (hx, -hy), (hx, hy), (-hx, hy)];
            let a = (alpha.clamp(0.0, 1.0) * 255.0) as u8;
            let tr = 255.0 - 70.0 * tint_mix * p.red_tint;
            let tg = 255.0 - 170.0 * tint_mix * p.red_tint;
            let tb = 255.0 - 160.0 * tint_mix * p.red_tint;
            let r = (a as f32 * tr / 255.0) as u8;
            let g = (a as f32 * tg / 255.0) as u8;
            let b = (a as f32 * tb / 255.0) as u8;
            let color = Color32::from_rgba_premultiplied(r, g, b, a);
            let base = mesh.vertices.len() as u32;
            let uvs = [
                (p.uv_min.x, p.uv_min.y),
                (p.uv_max.x, p.uv_min.y),
                (p.uv_max.x, p.uv_max.y),
                (p.uv_min.x, p.uv_max.y),
            ];
            for (i, (lx, ly)) in corners.iter().enumerate() {
                let rx = lx * c - ly * s;
                let ry = lx * s + ly * c;
                mesh.vertices.push(Vertex {
                    pos: Pos2::new(pos.x + rx, pos.y + ry),
                    uv: Pos2::new(uvs[i].0, uvs[i].1),
                    color,
                });
            }
            mesh.indices
                .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
        }
        if !mesh.indices.is_empty() {
            painter.add(Shape::mesh(mesh));
        }
        for sp in &self.sparks {
            let age = t - sp.delay;
            if age <= 0.0 {
                continue;
            }
            let progress = (age / sp.life).clamp(0.0, 1.0);
            if progress >= 1.0 {
                continue;
            }
            let travel = age * (1.0 - 0.18 * progress);
            let wob = (age * 6.0 + sp.phase).sin() * 8.0 * progress;
            let pos = Pos2::new(
                sp.origin.x + sp.drift.x * travel + wob,
                sp.origin.y + sp.drift.y * travel - 10.0 * progress * progress,
            );
            let alpha = ((1.0 - progress).powf(1.6) * 0.85 * 255.0) as u8;
            let col =
                Color32::from_rgba_unmultiplied(sp.color.r(), sp.color.g(), sp.color.b(), alpha);
            let radius = sp.radius * (1.0 - 0.45 * progress);
            painter.circle_filled(pos, radius, col);
        }
        true
    }
}
