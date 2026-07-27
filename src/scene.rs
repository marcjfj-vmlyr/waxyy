use std::sync::OnceLock;

use font8x8::{UnicodeFonts, BASIC_FONTS};
use image::{Rgba, RgbaImage};

use crate::{
    analysis::{BAND_COUNT, BAND_COUNT as BANDS},
    mood::{Mood, Palette, Rgb},
};

const REFERENCE_BYTES: &[u8] = include_bytes!("../assets/reference.jpg");

pub const WIDTH: u32 = 1196;
pub const HEIGHT: u32 = 1200;

pub struct SceneData<'a> {
    pub mood: Mood,
    pub song: &'a str,
    pub artist: &'a str,
    pub bands: &'a [f32; BAND_COUNT],
    pub spin: f32,
    pub needle_phase: f32,
    pub progress: f32,
    pub volume: f32,
    pub playing: bool,
}

pub fn render_scene(data: SceneData<'_>) -> RgbaImage {
    let mut renderer = SceneRenderer::new();
    renderer.render(&data).clone()
}

pub struct SceneRenderer {
    scratch: RgbaImage,
}

impl SceneRenderer {
    pub fn new() -> Self {
        Self {
            scratch: RgbaImage::new(WIDTH, HEIGHT),
        }
    }

    pub fn render(&mut self, data: &SceneData<'_>) -> &RgbaImage {
        let p = data.mood.palette();
        self.scratch.clone_from(mood_base(data.mood));
        let image = std::mem::take(&mut self.scratch);
        let mut c = Canvas { image };

        draw_card_copy(&mut c, data, p);
        draw_spectrum(&mut c, data.bands, data.spin, p);
        draw_record_motion(
            &mut c,
            data.mood,
            data.spin,
            data.needle_phase,
            data.progress,
        );
        draw_volume(&mut c, data.volume, p);
        draw_play_lamp(&mut c, data.playing, p);
        self.scratch = c.image;
        &self.scratch
    }
}

impl Default for SceneRenderer {
    fn default() -> Self {
        Self::new()
    }
}

fn reference() -> &'static RgbaImage {
    static IMAGE: OnceLock<RgbaImage> = OnceLock::new();
    IMAGE.get_or_init(|| {
        let image = image::load_from_memory(REFERENCE_BYTES)
            .expect("the embedded waxyy reference image must decode")
            .to_rgba8();
        assert_eq!(image.dimensions(), (WIDTH, HEIGHT));
        image
    })
}

fn mood_base(mood: Mood) -> &'static RgbaImage {
    static BASES: OnceLock<[RgbaImage; 5]> = OnceLock::new();
    &BASES.get_or_init(|| {
        Mood::ALL.map(|mood| {
            let mut image = reference().clone();
            if mood != Mood::Calm {
                recolor(&mut image, mood.palette());
            }
            image
        })
    })[mood.index()]
}

fn recolor(image: &mut RgbaImage, p: Palette) {
    const SOURCE: [Rgb; 5] = [
        Rgb(84, 155, 178),
        Rgb(190, 211, 212),
        Rgb(34, 27, 54),
        Rgb(236, 114, 39),
        Rgb(151, 166, 170),
    ];
    let targets = [p.sky, p.paper, p.ink, p.accent, blend(p.paper, p.ink, 0.28)];
    for pixel in image.pixels_mut() {
        let original = Rgb(pixel[0], pixel[1], pixel[2]);
        let nearest = SOURCE
            .iter()
            .enumerate()
            .min_by_key(|(_, anchor)| distance(original, **anchor))
            .map(|(index, _)| index)
            .unwrap_or(0);
        let source = SOURCE[nearest];
        let target = targets[nearest];
        pixel[0] = residual_map(original.0, source.0, target.0);
        pixel[1] = residual_map(original.1, source.1, target.1);
        pixel[2] = residual_map(original.2, source.2, target.2);
    }
}

fn draw_card_copy(c: &mut Canvas, data: &SceneData<'_>, p: Palette) {
    // The metadata and spectrum own this quiet panel; the illustrated card art
    // formerly beneath the title would compete with both.
    let paper = c.sample(478, 82);
    c.rect(482, 91, 365, 390, paper);
    c.text(data.mood.name(), 493, 108, 4, p.ink);
    c.text("NOW SPINNING", 493, 147, 2, p.ink);
    c.text(&display_text(data.song, 39), 493, 174, 1, dark(p.ink, 0.78));
    c.text(
        &display_text(data.artist, 39),
        493,
        190,
        1,
        dark(p.ink, 0.62),
    );
}

fn draw_spectrum(c: &mut Canvas, bands: &[f32; BANDS], spin: f32, p: Palette) {
    // The visualizer fills the art area below the title and ends well above the
    // tonearm's highest possible sweep.
    let left = 493;
    let baseline = 459;
    let width = 342;
    let gap = 3;
    let bar_width = (width - gap * (BANDS as i32 - 1)) / BANDS as i32;
    for (index, energy) in bands.iter().enumerate() {
        let floor = 8.0 + ((spin * 1.7 + index as f32 * 0.83).sin() + 1.0) * 3.0;
        let h = floor as i32 + (energy.clamp(0.0, 1.0) * 190.0) as i32;
        let x = left + index as i32 * (bar_width + gap);
        c.rect(
            x,
            baseline - h,
            bar_width.max(3),
            h,
            if index % 7 == 0 { p.accent } else { p.ink },
        );
    }
}

const VINYL_CENTER: (f32, f32) = (489.0, 824.0);
const VINYL_RADII: (f32, f32) = (424.0, 207.0);
const LABEL_CENTER: (f32, f32) = (489.0, 811.0);
const LABEL_RADII: (f32, f32) = (140.0, 70.0);
const LABEL_SPIN_RADIUS: f32 = 0.82;
const LABEL_ART_RADIUS: f32 = 0.76;
const LABEL_ART_DILATION: i32 = 5;
const LABEL_FRAME_COUNT: usize = 120;
const NEEDLE_PIVOT: (f32, f32) = (958.0, 682.0);
const NEEDLE_CROP: (u32, u32, u32, u32) = (520, 620, 500, 350);
const NEEDLE_FRAME_COUNT: usize = 129;
const NEEDLE_MIN_ANGLE: f32 = (-2.7_f32).to_radians();
const NEEDLE_MAX_ANGLE: f32 = 2.7_f32.to_radians();

fn draw_record_motion(c: &mut Canvas, mood: Mood, spin: f32, needle_phase: f32, progress: f32) {
    clear_source_needle(c, mood);
    draw_label_frame(c, mood, spin);
    draw_needle_frame(c, needle_phase, progress);
}

struct LabelFrame {
    source_indices: Box<[u32]>,
}

struct LabelFrames {
    destinations: Box<[u32]>,
    background_indices: Box<[u32]>,
    frames: Box<[LabelFrame]>,
}

fn draw_label_frame(c: &mut Canvas, mood: Mood, phase: f32) {
    let cache = label_frames();
    let normalized = phase.rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU;
    let frame_index = (normalized * LABEL_FRAME_COUNT as f32).round() as usize % LABEL_FRAME_COUNT;
    let frame = &cache.frames[frame_index];
    let source = mood_base(mood).as_raw();
    let destination = c.image.as_mut();

    // Restore the clean, stationary label before applying this pose. The
    // background indices also point into the source art, so no flat fill or
    // invented overlay color enters the frame.
    for (&destination_index, &background_index) in cache
        .destinations
        .iter()
        .zip(cache.background_indices.iter())
    {
        copy_pixel(destination, destination_index, source, background_index);
    }

    for (&destination_index, &source_index) in
        cache.destinations.iter().zip(frame.source_indices.iter())
    {
        let source_x = source_index % WIDTH;
        let source_y = source_index / WIDTH;
        if label_decoration_pixel(source_x, source_y) {
            copy_pixel(destination, destination_index, source, source_index);
        }
    }
}

fn copy_pixel(destination: &mut [u8], destination_index: u32, source: &[u8], source_index: u32) {
    let destination_index = destination_index as usize * 4;
    let source_index = source_index as usize * 4;
    destination[destination_index..destination_index + 4]
        .copy_from_slice(&source[source_index..source_index + 4]);
}

fn label_frames() -> &'static LabelFrames {
    static FRAMES: OnceLock<LabelFrames> = OnceLock::new();
    FRAMES.get_or_init(|| {
        let left = (LABEL_CENTER.0 - LABEL_RADII.0) as u32;
        let top = (LABEL_CENTER.1 - LABEL_RADII.1) as u32;
        let width = (LABEL_RADII.0 * 2.0) as u32 + 1;
        let height = (LABEL_RADII.1 * 2.0) as u32 + 1;
        let destinations: Vec<u32> = (top..top + height)
            .flat_map(|y| {
                (left..left + width).filter_map(move |x| {
                    (label_radius(x as f32, y as f32) <= LABEL_SPIN_RADIUS).then_some(y * WIDTH + x)
                })
            })
            .collect();
        let background_indices = destinations
            .iter()
            .map(|&destination| {
                let x = destination % WIDTH;
                let y = destination / WIDTH;
                label_background_index(x, y)
            })
            .collect::<Vec<_>>()
            .into_boxed_slice();

        let frames = (0..LABEL_FRAME_COUNT)
            .map(|frame_index| {
                let phase = frame_index as f32 / LABEL_FRAME_COUNT as f32 * std::f32::consts::TAU;
                let (sin, cos) = phase.sin_cos();
                let source_indices = destinations
                    .iter()
                    .map(|&destination| {
                        let x = (destination % WIDTH) as f32;
                        let y = (destination / WIDTH) as f32;
                        let target_x = (x - LABEL_CENTER.0) / LABEL_RADII.0;
                        let target_y = (y - LABEL_CENTER.1) / LABEL_RADII.1;
                        let source_x = target_x * cos + target_y * sin;
                        let source_y = -target_x * sin + target_y * cos;
                        label_source_index(source_x, source_y)
                    })
                    .collect::<Vec<_>>()
                    .into_boxed_slice();
                LabelFrame { source_indices }
            })
            .collect::<Vec<_>>()
            .into_boxed_slice();

        LabelFrames {
            destinations: destinations.into_boxed_slice(),
            background_indices,
            frames,
        }
    })
}

fn label_source_index(normalized_x: f32, normalized_y: f32) -> u32 {
    let radius = (normalized_x * normalized_x + normalized_y * normalized_y).sqrt();
    let angle = normalized_y.atan2(normalized_x);

    // The tonearm hides a small part of the label. Choose the nearest visible
    // source point on the same label ring, never an opposite-side vinyl/deck
    // donor that could stretch into a wedge.
    for step in 0..=180 {
        let offset = step as f32 * std::f32::consts::PI / 180.0;
        for candidate_angle in [angle + offset, angle - offset] {
            let x =
                (LABEL_CENTER.0 + candidate_angle.cos() * radius * LABEL_RADII.0).round() as i32;
            let y =
                (LABEL_CENTER.1 + candidate_angle.sin() * radius * LABEL_RADII.1).round() as i32;
            if x >= 0
                && y >= 0
                && x < WIDTH as i32
                && y < HEIGHT as i32
                && label_radius(x as f32, y as f32) <= LABEL_SPIN_RADIUS + 0.01
                && !tonearm_source_shape(x as f32, y as f32)
            {
                return y as u32 * WIDTH + x as u32;
            }
        }
    }

    unreachable!("no visible source pixel exists on label ring {radius}")
}

fn label_background_index(x: u32, y: u32) -> u32 {
    if !label_decoration_pixel(x, y) {
        return y * WIDTH + x;
    }

    for distance in 1..=100_i32 {
        for (sample_x, sample_y) in [
            (x as i32 - distance, y as i32),
            (x as i32 + distance, y as i32),
            (x as i32, y as i32 - distance),
            (x as i32, y as i32 + distance),
        ] {
            if sample_x >= 0
                && sample_y >= 0
                && sample_x < WIDTH as i32
                && sample_y < HEIGHT as i32
                && label_radius(sample_x as f32, sample_y as f32) <= LABEL_SPIN_RADIUS
                && !label_decoration_pixel(sample_x as u32, sample_y as u32)
                && !tonearm_source_shape(sample_x as f32, sample_y as f32)
            {
                return sample_y as u32 * WIDTH + sample_x as u32;
            }
        }
    }

    unreachable!("no clean source background exists for label pixel ({x}, {y})")
}

fn label_decoration_pixel(x: u32, y: u32) -> bool {
    label_decoration_mask()[(y * WIDTH + x) as usize]
}

fn label_decoration_mask() -> &'static [bool] {
    static MASK: OnceLock<Box<[bool]>> = OnceLock::new();
    MASK.get_or_init(|| {
        let mut mask = vec![false; (WIDTH * HEIGHT) as usize];
        let left = (LABEL_CENTER.0 - LABEL_RADII.0) as i32;
        let right = (LABEL_CENTER.0 + LABEL_RADII.0) as i32;
        let top = (LABEL_CENTER.1 - LABEL_RADII.1) as i32;
        let bottom = (LABEL_CENTER.1 + LABEL_RADII.1) as i32;

        for y in top..=bottom {
            for x in left..=right {
                if label_radius(x as f32, y as f32) > LABEL_ART_RADIUS {
                    continue;
                }
                let pixel = reference().get_pixel(x as u32, y as u32);
                let luma = (pixel[0] as u16 * 3 + pixel[1] as u16 * 6 + pixel[2] as u16) / 10;
                if luma >= 180 {
                    continue;
                }
                for dy in -LABEL_ART_DILATION..=LABEL_ART_DILATION {
                    for dx in -LABEL_ART_DILATION..=LABEL_ART_DILATION {
                        if dx * dx + dy * dy > LABEL_ART_DILATION * LABEL_ART_DILATION {
                            continue;
                        }
                        let mask_x = x + dx;
                        let mask_y = y + dy;
                        if mask_x >= 0
                            && mask_y >= 0
                            && mask_x < WIDTH as i32
                            && mask_y < HEIGHT as i32
                            && label_radius(mask_x as f32, mask_y as f32) <= LABEL_SPIN_RADIUS
                        {
                            mask[(mask_y as u32 * WIDTH + mask_x as u32) as usize] = true;
                        }
                    }
                }
            }
        }

        mask.into_boxed_slice()
    })
}

fn label_radius(x: f32, y: f32) -> f32 {
    let normalized_x = (x - LABEL_CENTER.0) / LABEL_RADII.0;
    let normalized_y = (y - LABEL_CENTER.1) / LABEL_RADII.1;
    (normalized_x * normalized_x + normalized_y * normalized_y).sqrt()
}

fn clear_source_needle(c: &mut Canvas, mood: Mood) {
    let plate = needle_clean_plate(mood);
    for y in NEEDLE_CROP.1..NEEDLE_CROP.1 + NEEDLE_CROP.3 {
        for x in NEEDLE_CROP.0..NEEDLE_CROP.0 + NEEDLE_CROP.2 {
            if tonearm_source_shape(x as f32, y as f32) {
                c.image.put_pixel(x, y, *plate.get_pixel(x, y));
            }
        }
    }
}

fn needle_clean_plate(mood: Mood) -> &'static RgbaImage {
    static PLATES: OnceLock<[RgbaImage; 5]> = OnceLock::new();
    &PLATES.get_or_init(|| {
        Mood::ALL.map(|mood| {
            let source = mood_base(mood);
            let mut plate = source.clone();
            for y in NEEDLE_CROP.1..NEEDLE_CROP.1 + NEEDLE_CROP.3 {
                for x in NEEDLE_CROP.0..NEEDLE_CROP.0 + NEEDLE_CROP.2 {
                    if tonearm_source_shape(x as f32, y as f32) {
                        plate.put_pixel(x, y, needle_background_pixel(source, x, y));
                    }
                }
            }
            plate
        })
    })[mood.index()]
}

fn needle_background_pixel(source: &RgbaImage, x: u32, y: u32) -> Rgba<u8> {
    let nx = (x as f32 - VINYL_CENTER.0) / VINYL_RADII.0;
    let ny = (y as f32 - VINYL_CENTER.1) / VINYL_RADII.1;
    let radius = (nx * nx + ny * ny).sqrt();
    if radius <= 1.0 {
        let angle = ny.atan2(nx);
        for offset in [0.35_f32, -0.35, 0.55, -0.55] {
            let sample_x =
                (VINYL_CENTER.0 + (angle + offset).cos() * radius * VINYL_RADII.0).round() as i32;
            let sample_y =
                (VINYL_CENTER.1 + (angle + offset).sin() * radius * VINYL_RADII.1).round() as i32;
            if sample_x >= 0
                && sample_y >= 0
                && sample_x < WIDTH as i32
                && sample_y < HEIGHT as i32
                && !tonearm_source_shape(sample_x as f32, sample_y as f32)
            {
                return *source.get_pixel(sample_x as u32, sample_y as u32);
            }
        }
    }

    for distance in 1..=80_i32 {
        for (sample_x, sample_y) in [
            (x as i32 - distance, y as i32),
            (x as i32 + distance, y as i32),
            (x as i32, y as i32 - distance),
            (x as i32, y as i32 + distance),
        ] {
            if sample_x >= 0
                && sample_y >= 0
                && sample_x < WIDTH as i32
                && sample_y < HEIGHT as i32
                && !tonearm_source_shape(sample_x as f32, sample_y as f32)
            {
                return *source.get_pixel(sample_x as u32, sample_y as u32);
            }
        }
    }
    *source.get_pixel(x, y)
}

struct NeedleFrame {
    pixels: Box<[NeedlePixel]>,
}

struct NeedlePixel {
    local_x: u16,
    local_y: u16,
    color: Rgba<u8>,
}

fn draw_needle_frame(c: &mut Canvas, phase: f32, progress: f32) {
    let travel = lerp(
        (-2.0_f32).to_radians(),
        2.0_f32.to_radians(),
        progress.clamp(0.0, 1.0),
    );
    let suspension = phase.sin() * 0.45_f32.to_radians();
    let angle = (travel + suspension).clamp(NEEDLE_MIN_ANGLE, NEEDLE_MAX_ANGLE);
    let normalized = (angle - NEEDLE_MIN_ANGLE) / (NEEDLE_MAX_ANGLE - NEEDLE_MIN_ANGLE);
    let index = (normalized * (NEEDLE_FRAME_COUNT - 1) as f32).round() as usize;
    let frame = &needle_frames()[index.min(NEEDLE_FRAME_COUNT - 1)];
    for pixel in &frame.pixels {
        c.image.put_pixel(
            NEEDLE_CROP.0 + u32::from(pixel.local_x),
            NEEDLE_CROP.1 + u32::from(pixel.local_y),
            pixel.color,
        );
    }
}

fn needle_frames() -> &'static [NeedleFrame] {
    static FRAMES: OnceLock<Vec<NeedleFrame>> = OnceLock::new();
    FRAMES.get_or_init(|| {
        (0..NEEDLE_FRAME_COUNT)
            .map(|index| {
                let amount = index as f32 / (NEEDLE_FRAME_COUNT - 1) as f32;
                let angle = lerp(NEEDLE_MIN_ANGLE, NEEDLE_MAX_ANGLE, amount);
                NeedleFrame {
                    pixels: render_needle_sprite(angle),
                }
            })
            .collect()
    })
}

fn render_needle_sprite(angle: f32) -> Box<[NeedlePixel]> {
    let source = reference();
    let mut pixels = Vec::with_capacity(24_000);
    let (sin, cos) = angle.sin_cos();
    for local_y in 0..NEEDLE_CROP.3 {
        for local_x in 0..NEEDLE_CROP.2 {
            let target_x = NEEDLE_CROP.0 as f32 + local_x as f32;
            let target_y = NEEDLE_CROP.1 as f32 + local_y as f32;
            let tx = target_x - NEEDLE_PIVOT.0;
            let ty = target_y - NEEDLE_PIVOT.1;
            let source_x = (NEEDLE_PIVOT.0 + tx * cos + ty * sin).round() as i32;
            let source_y = (NEEDLE_PIVOT.1 - tx * sin + ty * cos).round() as i32;
            if source_x >= 0
                && source_y >= 0
                && source_x < WIDTH as i32
                && source_y < HEIGHT as i32
                && tonearm_source_shape(source_x as f32, source_y as f32)
            {
                pixels.push(NeedlePixel {
                    local_x: local_x as u16,
                    local_y: local_y as u16,
                    color: *source.get_pixel(source_x as u32, source_y as u32),
                });
            }
        }
    }
    pixels.into_boxed_slice()
}

fn draw_volume(c: &mut Canvas, volume: f32, p: Palette) {
    // Keep every original stepped mark intact. One diamond identifies the
    // current level without replacing the artwork with new bars.
    const TICKS: [(i32, i32, i32); 9] = [
        (1096, 992, 30),
        (1092, 981, 34),
        (1088, 970, 38),
        (1084, 959, 42),
        (1080, 948, 46),
        (1076, 937, 50),
        (1072, 926, 54),
        (1068, 915, 58),
        (1064, 904, 62),
    ];
    let level = (volume.clamp(0.0, 1.0) * (TICKS.len() - 1) as f32).round() as usize;
    let (x, y, _width) = TICKS[level];
    let color = p.grooves[level % p.grooves.len()];
    for dy in 0_i32..5 {
        for dx in 0_i32..5 {
            if (dx - 2).abs() + (dy - 2).abs() > 2 {
                continue;
            }
            let marker_x = x - 10 + dx;
            let marker_y = y + dy;
            let pixel = c.image.get_pixel(marker_x as u32, marker_y as u32);
            let luma = (pixel[0] as u16 * 3 + pixel[1] as u16 * 6 + pixel[2] as u16) / 10;
            if luma >= 90 {
                c.dot(marker_x, marker_y, color);
            }
        }
    }
}

fn draw_play_lamp(c: &mut Canvas, playing: bool, p: Palette) {
    let color = if playing { p.accent } else { dark(p.ink, 0.55) };
    c.rect(1083, 842, 11, 6, color);
}

struct Canvas {
    image: RgbaImage,
}

impl Canvas {
    fn sample(&self, x: u32, y: u32) -> Rgb {
        let pixel = self.image.get_pixel(x, y);
        Rgb(pixel[0], pixel[1], pixel[2])
    }

    fn dot(&mut self, x: i32, y: i32, color: Rgb) {
        if x >= 0 && y >= 0 && x < WIDTH as i32 && y < HEIGHT as i32 {
            self.image.put_pixel(x as u32, y as u32, px(color));
        }
    }

    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: Rgb) {
        for yy in y.max(0)..(y + h).min(HEIGHT as i32) {
            for xx in x.max(0)..(x + w).min(WIDTH as i32) {
                self.dot(xx, yy, color);
            }
        }
    }

    fn text(&mut self, text: &str, x: i32, y: i32, scale: i32, color: Rgb) {
        let mut cursor = x;
        for ch in text.chars() {
            if let Some(glyph) = BASIC_FONTS.get(ch) {
                for (row, bits) in glyph.iter().enumerate() {
                    for col in 0..8 {
                        if bits & (1 << col) != 0 {
                            self.rect(
                                cursor + col * scale,
                                y + row as i32 * scale,
                                scale,
                                scale,
                                color,
                            );
                        }
                    }
                }
            }
            cursor += 9 * scale;
        }
    }
}

fn px(color: Rgb) -> Rgba<u8> {
    Rgba([color.0, color.1, color.2, 255])
}

fn distance(a: Rgb, b: Rgb) -> u32 {
    let r = a.0 as i32 - b.0 as i32;
    let g = a.1 as i32 - b.1 as i32;
    let b = a.2 as i32 - b.2 as i32;
    (r * r + g * g + b * b) as u32
}

fn residual_map(value: u8, source: u8, target: u8) -> u8 {
    (target as i16 + value as i16 - source as i16).clamp(0, 255) as u8
}

fn blend(a: Rgb, b: Rgb, amount: f32) -> Rgb {
    Rgb(
        lerp(a.0 as f32, b.0 as f32, amount) as u8,
        lerp(a.1 as f32, b.1 as f32, amount) as u8,
        lerp(a.2 as f32, b.2 as f32, amount) as u8,
    )
}

fn tonearm_source_shape(x: f32, y: f32) -> bool {
    const PATH: [(f32, f32); 5] = [
        (958.0, 682.0),
        (858.0, 785.0),
        (790.0, 850.0),
        (700.0, 878.0),
        (630.0, 886.0),
    ];
    PATH.windows(2)
        .any(|segment| point_segment_distance(x, y, segment[0], segment[1]) <= 24.0)
        || PATH.windows(2).any(|segment| {
            point_segment_distance(
                x,
                y,
                (segment[0].0, segment[0].1 + 16.0),
                (segment[1].0, segment[1].1 + 16.0),
            ) <= 14.0
        })
        || headshell_shape(x, y)
}

fn headshell_shape(x: f32, y: f32) -> bool {
    point_in_polygon(
        x,
        y,
        &[
            (548.0, 876.0),
            (611.0, 875.0),
            (640.0, 852.0),
            (665.0, 858.0),
            (674.0, 886.0),
            (642.0, 916.0),
            (610.0, 947.0),
            (552.0, 947.0),
            (547.0, 922.0),
        ],
    )
}

fn point_segment_distance(x: f32, y: f32, start: (f32, f32), end: (f32, f32)) -> f32 {
    let dx = end.0 - start.0;
    let dy = end.1 - start.1;
    let length_squared = dx * dx + dy * dy;
    let t = if length_squared > 0.0 {
        (((x - start.0) * dx + (y - start.1) * dy) / length_squared).clamp(0.0, 1.0)
    } else {
        0.0
    };
    ((x - (start.0 + t * dx)).powi(2) + (y - (start.1 + t * dy)).powi(2)).sqrt()
}

fn point_in_polygon(x: f32, y: f32, vertices: &[(f32, f32)]) -> bool {
    let mut inside = false;
    let mut previous = vertices.len() - 1;
    for current in 0..vertices.len() {
        let (xi, yi) = vertices[current];
        let (xj, yj) = vertices[previous];
        if (yi > y) != (yj > y) && x < (xj - xi) * (y - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        previous = current;
    }
    inside
}

fn dark(color: Rgb, factor: f32) -> Rgb {
    Rgb(
        (color.0 as f32 * factor).min(255.0) as u8,
        (color.1 as f32 * factor).min(255.0) as u8,
        (color.2 as f32 * factor).min(255.0) as u8,
    )
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t.clamp(0.0, 1.0)
}

fn display_text(value: &str, max: usize) -> String {
    value
        .chars()
        .map(|ch| {
            if ch.is_ascii() {
                ch.to_ascii_uppercase()
            } else {
                '?'
            }
        })
        .take(max)
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::{analysis::BAND_COUNT, mood::Mood};
    use std::collections::HashSet;

    use super::{
        label_frames, label_radius, needle_clean_plate, needle_frames, reference, render_scene,
        tonearm_source_shape, SceneData, HEIGHT, LABEL_SPIN_RADIUS, WIDTH,
    };

    fn test_frame(mood: Mood) -> image::RgbaImage {
        let bands = std::array::from_fn(|index| index as f32 / BAND_COUNT as f32);
        render_scene(SceneData {
            mood,
            song: "song",
            artist: "artist",
            bands: &bands,
            spin: 1.25,
            needle_phase: 1.25,
            progress: 0.6,
            volume: 0.5,
            playing: true,
        })
    }

    #[test]
    fn reference_dimensions_are_preserved() {
        assert_eq!(reference().dimensions(), (WIDTH, HEIGHT));
        let frame = test_frame(Mood::Calm);
        assert_eq!(frame.dimensions(), (WIDTH, HEIGHT));
    }

    #[test]
    fn every_mood_renders_a_distinct_full_size_scene() {
        let frames = Mood::ALL.map(test_frame);
        for frame in &frames {
            assert_eq!(frame.dimensions(), (WIDTH, HEIGHT));
        }
        for left in 0..frames.len() {
            for right in left + 1..frames.len() {
                assert_ne!(
                    frames[left].as_raw(),
                    frames[right].as_raw(),
                    "moods {} and {} rendered identically",
                    Mood::ALL[left].name(),
                    Mood::ALL[right].name()
                );
            }
        }
    }

    #[test]
    fn volume_annotation_preserves_the_original_board_marks() {
        let bands = [0.0; BAND_COUNT];
        let frame = render_scene(SceneData {
            mood: Mood::Calm,
            song: "song",
            artist: "artist",
            bands: &bands,
            spin: 0.0,
            needle_phase: 0.0,
            progress: 0.5,
            volume: 1.0,
            playing: true,
        });
        let source = reference();
        let preserved = (1060..1132)
            .flat_map(|x| (900..1002).map(move |y| (x, y)))
            .filter(|&(x, y)| {
                let pixel = source.get_pixel(x, y);
                let luma = (pixel[0] as u16 * 3 + pixel[1] as u16 * 6 + pixel[2] as u16) / 10;
                luma < 90
            })
            .all(|(x, y)| frame.get_pixel(x, y) == source.get_pixel(x, y));
        assert!(preserved, "volume drawing replaced original board pixels");
    }

    #[test]
    fn center_label_decoration_advances_across_a_quarter_turn() {
        let bands = [0.0; BAND_COUNT];
        let frame = |spin| {
            render_scene(SceneData {
                mood: Mood::Calm,
                song: "song",
                artist: "artist",
                bands: &bands,
                spin,
                needle_phase: 0.0,
                progress: 0.5,
                volume: 0.5,
                playing: true,
            })
        };
        let before = frame(0.0);
        let after = frame(std::f32::consts::FRAC_PI_2);
        let changes = (350..=628)
            .flat_map(|x| (742..=880).map(move |y| (x, y)))
            .filter(|&(x, y)| before.get_pixel(x, y) != after.get_pixel(x, y))
            .count();
        assert!(changes > 2_000, "only {changes} center-label pixels moved");
    }

    #[test]
    fn cached_label_frames_point_only_to_exact_source_art_pixels() {
        let cache = label_frames();
        let source_size = WIDTH * HEIGHT;
        assert_eq!(cache.frames.len(), 120);
        assert!(cache.destinations.len() > 15_000);
        for (index, frame) in cache.frames.iter().enumerate() {
            assert_eq!(frame.source_indices.len(), cache.destinations.len());
            assert!(
                frame.source_indices.iter().all(|&source_index| {
                    source_index < source_size
                        && label_radius(
                            (source_index % WIDTH) as f32,
                            (source_index / WIDTH) as f32,
                        ) <= LABEL_SPIN_RADIUS + 0.01
                }),
                "label frame {index} points outside the source label"
            );
        }
        assert!(cache
            .background_indices
            .iter()
            .all(|&source_index| source_index < source_size));
        assert!(
            cache.frames[0]
                .source_indices
                .iter()
                .zip(&cache.frames[1].source_indices)
                .filter(|(left, right)| left != right)
                .count()
                > 15_000,
            "adjacent cached label frames reuse stationary source coordinates"
        );
    }

    #[test]
    fn needle_pixels_visibly_displace_during_playback_motion() {
        let bands = [0.0; BAND_COUNT];
        let frame = |spin| {
            render_scene(SceneData {
                mood: Mood::Calm,
                song: "song",
                artist: "artist",
                bands: &bands,
                spin,
                needle_phase: spin,
                progress: 0.5,
                volume: 0.5,
                playing: true,
            })
        };
        let before = frame(0.0);
        let after = frame(std::f32::consts::FRAC_PI_2);
        let changed = (535..990)
            .flat_map(|x| (640..960).map(move |y| (x, y)))
            .filter(|&(x, y)| {
                tonearm_source_shape(x as f32, y as f32)
                    && before.get_pixel(x, y) != after.get_pixel(x, y)
            })
            .count();
        assert!(changed > 500, "needle remains visually stationary");
    }

    #[test]
    fn cached_needle_poses_use_only_exact_source_sprite_pixels() {
        let source_colors: HashSet<_> = reference()
            .enumerate_pixels()
            .filter(|(x, y, _)| tonearm_source_shape(*x as f32, *y as f32))
            .map(|(_, _, pixel)| *pixel)
            .collect();
        for (index, frame) in needle_frames().iter().enumerate() {
            assert!(
                (10_000..=30_000).contains(&frame.pixels.len()),
                "needle frame {index} has {} opaque pixels",
                frame.pixels.len()
            );
            assert!(
                frame
                    .pixels
                    .iter()
                    .all(|pixel| source_colors.contains(&pixel.color)),
                "needle frame {index} invented a non-source color"
            );
        }
    }

    #[test]
    fn needle_clean_plate_changes_only_the_tight_sprite_footprint() {
        let source = reference();
        let plate = needle_clean_plate(Mood::Calm);
        let changed: Vec<_> = source
            .enumerate_pixels()
            .zip(plate.pixels())
            .filter_map(|((x, y, source), plate)| (source != plate).then_some((x, y)))
            .collect();
        assert!(changed.len() > 1_000, "needle footprint was not cleaned");
        assert!(
            changed
                .iter()
                .all(|&(x, y)| tonearm_source_shape(x as f32, y as f32)),
            "clean plate modified pixels outside the needle sprite"
        );
    }

    #[test]
    fn calm_base_preserves_the_complete_source_art_pixel_for_pixel() {
        let source = super::reference();
        let base = super::mood_base(Mood::Calm);
        assert_eq!(source, base, "base reconstructed the supplied art");
    }
}
