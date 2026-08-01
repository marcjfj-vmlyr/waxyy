use std::sync::OnceLock;

use ab_glyph::{point, Font, FontRef, PxScale, ScaleFont};
use image::{Rgba, RgbaImage};

use crate::{
    analysis::{BAND_COUNT, BAND_COUNT as BANDS},
    mood::{Mood, Palette, Rgb},
};

const REFERENCE_BYTES: &[u8] = include_bytes!("../assets/reference.jpg");
const GEIST_MONO_REGULAR_BYTES: &[u8] = include_bytes!("../assets/fonts/GeistMono-Regular.ttf");
const GEIST_MONO_WORDMARK_BYTES: &[u8] =
    include_bytes!("../assets/fonts/GeistMono-BlackItalic.ttf");

pub const WIDTH: u32 = 1196;
pub const HEIGHT: u32 = 1200;

pub struct SceneData<'a> {
    pub mood: Mood,
    pub song: &'a str,
    pub artist: &'a str,
    pub bands: &'a [f32; BAND_COUNT],
    pub spin: f32,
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

        draw_card_title(&mut c, data, p);
        draw_spectrum(&mut c, data.bands, p);
        clear_source_needle(&mut c, data.mood);
        draw_record_frame(&mut c, data.mood, data.spin);
        draw_needle_frame(&mut c, data.progress);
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

fn draw_card_title(c: &mut Canvas, data: &SceneData<'_>, p: Palette) {
    // Preserve the physical sleeve and its blue binding, but turn its entire
    // printed face into negative space. The song title is the only card copy;
    // the live waveform owns the open face below it.
    let paper = c.sample(478, 82);
    c.rect(465, 41, 647, 569, paper);
    // Continue the clean face behind the platter, but stop before the
    // counterweight and pivot assembly that sit in front of the sleeve.
    c.rect(465, 610, 435, 45, paper);
    // The product mark is a heavy italic display face with a colored print
    // shadow. Song metadata remains quiet and uses the exact Geist Mono family
    // configured in Kitty.
    let wordmark_shadow = TextStyle::new(wordmark_font(), 49.0, p.accent, 1.0);
    let wordmark = TextStyle::new(wordmark_font(), 49.0, p.ink, 1.0);
    let title = TextStyle::new(song_font(), 25.0, p.ink, 1.0);
    let artist = TextStyle::new(song_font(), 16.0, p.ink, 0.62);
    c.font_text("waxyy", 496.0, 64.0, wordmark_shadow);
    c.font_text("waxyy", 491.0, 59.0, wordmark);
    for (line, text) in display_text_lines(data.song, 37, 2).iter().enumerate() {
        c.font_text(text, 493.0, 132.0 + line as f32 * 31.0, title);
    }
    // A record without an artist is only half a discovery experience. Keep
    // this deliberately quieter than the title so it adds context without
    // competing with the waveform.
    c.font_text(
        &display_text_lines(data.artist, 53, 1)[0],
        493.0,
        211.0,
        artist,
    );
}

fn song_font() -> &'static FontRef<'static> {
    static FONT: OnceLock<FontRef<'static>> = OnceLock::new();
    FONT.get_or_init(|| {
        FontRef::try_from_slice(GEIST_MONO_REGULAR_BYTES)
            .expect("the embedded Geist Mono Regular font must decode")
    })
}

fn wordmark_font() -> &'static FontRef<'static> {
    static FONT: OnceLock<FontRef<'static>> = OnceLock::new();
    FONT.get_or_init(|| {
        FontRef::try_from_slice(GEIST_MONO_WORDMARK_BYTES)
            .expect("the embedded Geist Mono Black Italic font must decode")
    })
}

fn draw_spectrum(c: &mut Canvas, bands: &[f32; BANDS], p: Palette) {
    // Resample the analyzed bands into one dense, gapless mirrored envelope:
    // one x-column, one value, and one stable mood-gradient color.
    const CENTER_Y: i32 = 365;
    const MIN_HALF_HEIGHT: f32 = 6.0;
    const MAX_HALF_HEIGHT: f32 = 146.0;
    let column_count = (CARD_WAVE_RIGHT - CARD_WAVE_LEFT).round() as i32;
    for column in 0..=column_count {
        let t = column as f32 / column_count as f32;
        let band_position = t * (BANDS - 1) as f32;
        let band_index = band_position.floor() as usize;
        let next_index = (band_index + 1).min(BANDS - 1);
        let energy = lerp(
            bands[band_index].clamp(0.0, 1.0),
            bands[next_index].clamp(0.0, 1.0),
            band_position.fract(),
        )
        .powf(0.68);
        let half_height = lerp(MIN_HALF_HEIGHT, MAX_HALF_HEIGHT, energy).round() as i32;
        let x = CARD_WAVE_LEFT.round() as i32 + column;
        let color = waveform_color(p, t);
        c.rect(x, CENTER_Y - half_height, 1, half_height * 2 + 1, color);
    }
}

const VINYL_CENTER: (f32, f32) = (489.0, 824.0);
const VINYL_RADII: (f32, f32) = (424.0, 207.0);
const CARD_WAVE_LEFT: f32 = 493.0;
const CARD_WAVE_RIGHT: f32 = 1084.0;
const LABEL_CENTER: (f32, f32) = (489.0, 811.0);
const LABEL_RADII: (f32, f32) = (140.0, 70.0);
const LABEL_FIXED_RADIUS: f32 = 1.02;
const RECORD_SPIN_RADIUS: f32 = 0.94;
const RECORD_VISIBLE_TOP: u32 = 681;
const RECORD_FRAME_COUNT: usize = 108;
const NEEDLE_PIVOT: (f32, f32) = (958.0, 682.0);
const STYLUS_SOURCE: (f32, f32) = (575.0, 951.0);
const NEEDLE_CROP: (u32, u32, u32, u32) = (500, 600, 540, 450);
const NEEDLE_FRAME_COUNT: usize = 361;
const NEEDLE_START_ANGLE: f32 = (-8.340_739_f32).to_radians();
const NEEDLE_END_ANGLE: f32 = 6.743_22_f32.to_radians();
const OUTER_GROOVE_RADIUS: f32 = 0.92;
const INNER_GROOVE_RADIUS: f32 = 0.41;

fn vinyl_radius(x: f32, y: f32) -> f32 {
    let normalized_x = (x - VINYL_CENTER.0) / VINYL_RADII.0;
    let normalized_y = (y - VINYL_CENTER.1) / VINYL_RADII.1;
    (normalized_x * normalized_x + normalized_y * normalized_y).sqrt()
}

fn draw_record_frame(c: &mut Canvas, mood: Mood, phase: f32) {
    let normalized = phase.rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU;
    let frame_index =
        (normalized * RECORD_FRAME_COUNT as f32).round() as usize % RECORD_FRAME_COUNT;
    let frame_phase = frame_index as f32 / RECORD_FRAME_COUNT as f32 * std::f32::consts::TAU;
    let source = mood_base(mood);

    // Nothing moves geometrically. Existing authored highlight shapes remain
    // at their source coordinates while a broad exposure wave changes how
    // strongly each one catches light.
    for &index in record_shading_indices() {
        let x = index % WIDTH;
        let y = index / WIDTH;
        let normalized_x = (x as f32 - LABEL_CENTER.0) / VINYL_RADII.0;
        let normalized_y = (y as f32 - LABEL_CENTER.1) / VINYL_RADII.1;
        let authored_angle = normalized_y.atan2(normalized_x);
        let bounce = ((authored_angle - frame_phase).cos() * 0.5 + 0.5).powf(1.6);
        let exposure = 0.82 + bounce * 0.36;
        c.image
            .put_pixel(x, y, expose_source_pixel(source.get_pixel(x, y), exposure));
    }
}

fn expose_source_pixel(source: &Rgba<u8>, exposure: f32) -> Rgba<u8> {
    Rgba([
        (source[0] as f32 * exposure).round().clamp(0.0, 255.0) as u8,
        (source[1] as f32 * exposure).round().clamp(0.0, 255.0) as u8,
        (source[2] as f32 * exposure).round().clamp(0.0, 255.0) as u8,
        source[3],
    ])
}

fn record_destinations() -> &'static [u32] {
    static DESTINATIONS: OnceLock<Box<[u32]>> = OnceLock::new();
    DESTINATIONS.get_or_init(|| {
        let left = (VINYL_CENTER.0 - VINYL_RADII.0 * RECORD_SPIN_RADIUS) as u32;
        let right = (VINYL_CENTER.0 + VINYL_RADII.0 * RECORD_SPIN_RADIUS) as u32;
        let bottom = (VINYL_CENTER.1 + VINYL_RADII.1 * RECORD_SPIN_RADIUS) as u32;
        (RECORD_VISIBLE_TOP..=bottom)
            .flat_map(|y| {
                (left..=right)
                    .filter_map(move |x| record_annulus_pixel(x, y).then_some(y * WIDTH + x))
            })
            .collect::<Vec<_>>()
            .into_boxed_slice()
    })
}

fn record_surface_pixel(x: u32, y: u32) -> bool {
    y >= RECORD_VISIBLE_TOP && vinyl_radius(x as f32, y as f32) <= RECORD_SPIN_RADIUS
}

/// Returns whether a design-space pointer lands on the playable vinyl rather
/// than the deck. The UI uses this as an intentionally forgiving play/pause
/// target, so the familiar physical object doubles as a control.
pub fn record_at_design_position(x: f32, y: f32) -> bool {
    y >= RECORD_VISIBLE_TOP as f32 && vinyl_radius(x, y) <= RECORD_SPIN_RADIUS
}

fn record_annulus_pixel(x: u32, y: u32) -> bool {
    record_surface_pixel(x, y) && label_radius(x as f32, y as f32) > LABEL_FIXED_RADIUS
}

fn record_shading_indices() -> &'static [u32] {
    static INDICES: OnceLock<Box<[u32]>> = OnceLock::new();
    INDICES.get_or_init(|| {
        record_shading_mask()
            .iter()
            .enumerate()
            .filter_map(|(index, &selected)| selected.then_some(index as u32))
            .collect::<Vec<_>>()
            .into_boxed_slice()
    })
}

fn record_shading_mask() -> &'static [bool] {
    static MASK: OnceLock<Box<[bool]>> = OnceLock::new();
    MASK.get_or_init(|| {
        let mut candidates = vec![false; (WIDTH * HEIGHT) as usize];
        for &index in record_destinations() {
            let x = index % WIDTH;
            let y = index / WIDTH;
            if tonearm_source_shape(x as f32, y as f32) {
                continue;
            }
            let pixel = reference().get_pixel(x, y);
            let luma = (pixel[0] as u16 * 3 + pixel[1] as u16 * 6 + pixel[2] as u16) / 10;
            candidates[index as usize] = luma >= 158;
        }

        // Keep only compact authored highlights and scuffs. Large connected
        // light fields belong to neighboring hardware and remain untouched.
        let mut visited = vec![false; candidates.len()];
        let mut selected = vec![false; candidates.len()];
        for &start in record_destinations() {
            if !candidates[start as usize] || visited[start as usize] {
                continue;
            }
            let mut stack = vec![start];
            let mut component = Vec::new();
            visited[start as usize] = true;
            while let Some(index) = stack.pop() {
                component.push(index);
                let x = index % WIDTH;
                let y = index / WIDTH;
                for (next_x, next_y) in [
                    (x.wrapping_sub(1), y),
                    (x + 1, y),
                    (x, y.wrapping_sub(1)),
                    (x, y + 1),
                ] {
                    if next_x >= WIDTH || next_y >= HEIGHT {
                        continue;
                    }
                    let next = next_y * WIDTH + next_x;
                    if candidates[next as usize] && !visited[next as usize] {
                        visited[next as usize] = true;
                        stack.push(next);
                    }
                }
            }
            if (4..=1_100).contains(&component.len()) {
                for index in component {
                    let x = index % WIDTH;
                    let y = index / WIDTH;
                    for offset_y in -1..=1 {
                        for offset_x in -1..=1 {
                            let selected_x = x as i32 + offset_x;
                            let selected_y = y as i32 + offset_y;
                            if selected_x >= 0
                                && selected_y >= 0
                                && selected_x < WIDTH as i32
                                && selected_y < HEIGHT as i32
                                && record_annulus_pixel(selected_x as u32, selected_y as u32)
                                && !tonearm_source_shape(selected_x as f32, selected_y as f32)
                            {
                                selected
                                    [(selected_y as u32 * WIDTH + selected_x as u32) as usize] =
                                    true;
                            }
                        }
                    }
                }
            }
        }
        selected.into_boxed_slice()
    })
}

fn label_radius(x: f32, y: f32) -> f32 {
    let normalized_x = (x - LABEL_CENTER.0) / LABEL_RADII.0;
    let normalized_y = (y - LABEL_CENTER.1) / LABEL_RADII.1;
    (normalized_x * normalized_x + normalized_y * normalized_y).sqrt()
}

fn waveform_color(p: Palette, normalized_x: f32) -> Rgb {
    let position = normalized_x.clamp(0.0, 1.0) * (p.grooves.len() - 1) as f32;
    let left = position.floor() as usize;
    let right = (left + 1).min(p.grooves.len() - 1);
    blend(p.grooves[left], p.grooves[right], position.fract())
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

fn draw_needle_frame(c: &mut Canvas, progress: f32) {
    let angle = needle_angle(progress);
    let normalized = (angle - NEEDLE_START_ANGLE) / (NEEDLE_END_ANGLE - NEEDLE_START_ANGLE);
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
                let angle = lerp(NEEDLE_START_ANGLE, NEEDLE_END_ANGLE, amount);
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

fn needle_angle(progress: f32) -> f32 {
    let progress = progress.clamp(0.0, 1.0);
    if progress <= 0.0 {
        return NEEDLE_START_ANGLE;
    }
    if progress >= 1.0 {
        return NEEDLE_END_ANGLE;
    }

    // Groove pitch is effectively constant, so the stylus moves inward by
    // radius rather than by tonearm angle. Solve the arm angle that places the
    // stylus on the linearly advancing groove for this exact song progress.
    let target_radius = lerp(OUTER_GROOVE_RADIUS, INNER_GROOVE_RADIUS, progress);
    let mut outer_angle = NEEDLE_START_ANGLE;
    let mut inner_angle = NEEDLE_END_ANGLE;
    for _ in 0..16 {
        let middle = (outer_angle + inner_angle) * 0.5;
        if stylus_vinyl_radius(middle) > target_radius {
            outer_angle = middle;
        } else {
            inner_angle = middle;
        }
    }
    (outer_angle + inner_angle) * 0.5
}

fn stylus_vinyl_radius(angle: f32) -> f32 {
    let (x, y) = rotate_from_pivot(STYLUS_SOURCE, angle);
    vinyl_radius(x, y)
}

fn rotate_from_pivot(point: (f32, f32), angle: f32) -> (f32, f32) {
    let (sin, cos) = angle.sin_cos();
    let x = point.0 - NEEDLE_PIVOT.0;
    let y = point.1 - NEEDLE_PIVOT.1;
    (
        NEEDLE_PIVOT.0 + x * cos - y * sin,
        NEEDLE_PIVOT.1 + x * sin + y * cos,
    )
}

pub const VOLUME_TICKS: [(i32, i32, i32); 9] = [
    (1094, 984, 30),
    (1090, 976, 34),
    (1086, 968, 38),
    (1082, 960, 42),
    (1078, 952, 46),
    (1074, 944, 50),
    (1070, 936, 54),
    (1066, 928, 58),
    (1062, 920, 62),
];

pub fn volume_level(volume: f32) -> usize {
    (volume.clamp(0.0, 1.0) * (VOLUME_TICKS.len() - 1) as f32).round() as usize
}

pub fn volume_for_level(level: usize) -> f32 {
    level.min(VOLUME_TICKS.len() - 1) as f32 / (VOLUME_TICKS.len() - 1) as f32
}

pub fn volume_at_design_position(x: f32, y: f32) -> Option<f32> {
    ((1058.0..=1134.0).contains(&x) && (916.0..=992.0).contains(&y))
        .then(|| volume_at_design_y(y))
        .flatten()
}

pub fn volume_at_design_y(y: f32) -> Option<f32> {
    if !(916.0..=992.0).contains(&y) {
        return None;
    }
    let level = VOLUME_TICKS
        .iter()
        .enumerate()
        .min_by(|(_, left), (_, right)| {
            (y - (left.1 as f32 + 2.5))
                .abs()
                .total_cmp(&(y - (right.1 as f32 + 2.5)).abs())
        })
        .map(|(index, _)| index)?;
    Some(volume_for_level(level))
}

fn draw_volume(c: &mut Canvas, volume: f32, p: Palette) {
    // The nine existing stair-step marks are the control itself. Filled steps
    // are audible levels, and the same coordinates are used for mouse input.
    let level = volume_level(volume);
    let board = c.sample(1045, 960);
    c.rect(1058, 904, 76, 96, board);
    for (index, &(x, y, width)) in VOLUME_TICKS.iter().enumerate() {
        let color = if index <= level {
            p.grooves[index % p.grooves.len()]
        } else {
            dark(p.ink, 0.72)
        };
        c.rect(x, y, width, 4, color);
    }
}

fn draw_play_lamp(c: &mut Canvas, playing: bool, p: Palette) {
    let color = if playing { p.accent } else { dark(p.ink, 0.55) };
    c.rect(1083, 842, 11, 6, color);
}

struct Canvas {
    image: RgbaImage,
}

#[derive(Clone, Copy)]
struct TextStyle<'a> {
    font: &'a FontRef<'static>,
    size: f32,
    color: Rgb,
    opacity: f32,
}

impl<'a> TextStyle<'a> {
    const fn new(font: &'a FontRef<'static>, size: f32, color: Rgb, opacity: f32) -> Self {
        Self {
            font,
            size,
            color,
            opacity,
        }
    }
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

    fn blend_dot(&mut self, x: i32, y: i32, color: Rgb, opacity: f32) {
        if x < 0 || y < 0 || x >= WIDTH as i32 || y >= HEIGHT as i32 {
            return;
        }
        let background = self.image.get_pixel(x as u32, y as u32);
        let background = Rgb(background[0], background[1], background[2]);
        self.dot(x, y, blend(background, color, opacity));
    }

    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, color: Rgb) {
        for yy in y.max(0)..(y + h).min(HEIGHT as i32) {
            for xx in x.max(0)..(x + w).min(WIDTH as i32) {
                self.dot(xx, yy, color);
            }
        }
    }

    fn font_text(&mut self, text: &str, x: f32, y: f32, style: TextStyle<'_>) {
        let scale = PxScale::from(style.size);
        let scaled_font = style.font.as_scaled(scale);
        let mut cursor = point(x, y + scaled_font.ascent());
        let mut previous = None;
        for ch in text.chars() {
            let glyph_id = style.font.glyph_id(ch);
            if let Some(previous_id) = previous {
                cursor.x += scaled_font.kern(previous_id, glyph_id);
            }
            let glyph = glyph_id.with_scale_and_position(scale, cursor);
            if let Some(outlined) = style.font.outline_glyph(glyph) {
                let bounds = outlined.px_bounds();
                outlined.draw(|glyph_x, glyph_y, coverage| {
                    self.blend_dot(
                        bounds.min.x.floor() as i32 + glyph_x as i32,
                        bounds.min.y.floor() as i32 + glyph_y as i32,
                        style.color,
                        coverage * style.opacity,
                    );
                });
            }
            cursor.x += scaled_font.h_advance(glyph_id);
            previous = Some(glyph_id);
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
        || point_in_polygon(
            x,
            y,
            &[
                (567.0, 940.0),
                (585.0, 940.0),
                (584.0, 958.0),
                (569.0, 958.0),
            ],
        )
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

fn display_text_lines(value: &str, width: usize, max_lines: usize) -> Vec<String> {
    let normalized = value.trim();
    let mut lines = Vec::with_capacity(max_lines);
    let mut current = String::new();
    for word in normalized.split_whitespace() {
        if lines.len() == max_lines {
            break;
        }
        if current.is_empty() {
            current.extend(word.chars().take(width));
        } else if current.chars().count() + 1 + word.chars().count() <= width {
            current.push(' ');
            current.push_str(word);
        } else {
            lines.push(std::mem::take(&mut current));
            current.extend(word.chars().take(width));
        }
    }
    if !current.is_empty() && lines.len() < max_lines {
        lines.push(current);
    }
    if lines.is_empty() {
        lines.push("FINDING A RECORD...".to_owned());
    }
    lines
}

#[cfg(test)]
mod tests {
    use crate::{analysis::BAND_COUNT, mood::Mood};
    use std::collections::HashSet;

    use super::{
        draw_record_frame, label_radius, mood_base, needle_angle, needle_clean_plate,
        needle_frames, record_annulus_pixel, record_at_design_position, record_destinations,
        record_shading_indices, record_shading_mask, reference, render_scene, stylus_vinyl_radius,
        tonearm_source_shape, volume_at_design_position, volume_for_level, volume_level,
        waveform_color, Canvas, SceneData, HEIGHT, INNER_GROOVE_RADIUS, LABEL_FIXED_RADIUS,
        OUTER_GROOVE_RADIUS, VOLUME_TICKS, WIDTH,
    };

    fn test_frame(mood: Mood) -> image::RgbaImage {
        let bands = std::array::from_fn(|index| index as f32 / BAND_COUNT as f32);
        render_scene(SceneData {
            mood,
            song: "song",
            artist: "artist",
            bands: &bands,
            spin: 1.25,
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
    fn card_face_contains_only_the_brand_song_title_and_waveform() {
        let frame = test_frame(Mood::Calm);
        let paper = frame.get_pixel(478, 82);
        let waveform_pixels = (493..1085)
            .flat_map(|x| (196..533).map(move |y| (x, y)))
            .filter(|&(x, y)| frame.get_pixel(x, y) != paper)
            .count();
        assert!(
            waveform_pixels > 8_000,
            "waveform does not visibly fill the card"
        );
        assert!(
            (600..1080)
                .flat_map(|x| (550..600).map(move |y| (x, y)))
                .all(|(x, y)| frame.get_pixel(x, y) == paper),
            "printed card illustration remains below the waveform"
        );
    }

    #[test]
    fn card_uses_a_stylized_waxyy_mark_and_antialiased_terminal_font_title() {
        let frame = test_frame(Mood::Calm);
        let paper = frame.get_pixel(478, 82);
        let wordmark_pixels = (487..650)
            .flat_map(|x| (55..112).map(move |y| (x, y)))
            .filter(|&(x, y)| frame.get_pixel(x, y) != paper)
            .count();
        assert!(
            wordmark_pixels > 1_000,
            "stylized WAXYY mark is not visible"
        );

        let song_pixels: Vec<_> = (490..900)
            .flat_map(|x| (128..190).map(move |y| (x, y)))
            .map(|(x, y)| frame.get_pixel(x, y))
            .filter(|pixel| pixel != &paper)
            .collect();
        assert!(song_pixels.len() > 200, "Geist Mono song title is missing");
        assert!(
            song_pixels
                .iter()
                .any(|pixel| pixel[0] > 34 && pixel[0] < paper[0]),
            "song title has no antialiased Geist Mono edge pixels"
        );
    }

    #[test]
    fn audio_bands_strongly_animate_only_the_back_card() {
        let silent = [0.0; BAND_COUNT];
        let loud = [1.0; BAND_COUNT];
        let frame = |bands| {
            render_scene(SceneData {
                mood: Mood::Calm,
                song: "song",
                artist: "artist",
                bands,
                spin: 0.75,
                progress: 0.5,
                volume: 0.5,
                playing: true,
            })
        };
        let silent_frame = frame(&silent);
        let loud_frame = frame(&loud);
        let card_changes = (493..1085)
            .flat_map(|x| (196..533).map(move |y| (x, y)))
            .filter(|&(x, y)| silent_frame.get_pixel(x, y) != loud_frame.get_pixel(x, y))
            .count();
        assert!(
            card_changes > 25_000,
            "full energy changes only {card_changes} card pixels"
        );
        assert!(
            (59..=919)
                .flat_map(|x| (681..=1035).map(move |y| (x, y)))
                .all(|(x, y)| silent_frame.get_pixel(x, y) == loud_frame.get_pixel(x, y)),
            "waveform leaked from the back card onto the record"
        );
    }

    #[test]
    fn stepped_level_is_the_visible_and_interactive_volume_control() {
        let bands = [0.0; BAND_COUNT];
        let frame_at = |volume| {
            render_scene(SceneData {
                mood: Mood::Calm,
                song: "song",
                artist: "artist",
                bands: &bands,
                spin: 0.0,
                progress: 0.5,
                volume,
                playing: true,
            })
        };
        let muted = frame_at(0.0);
        let loud = frame_at(1.0);
        let level_changes = (1060..1132)
            .flat_map(|x| (916..992).map(move |y| (x, y)))
            .filter(|&(x, y)| muted.get_pixel(x, y) != loud.get_pixel(x, y))
            .count();
        assert!(
            level_changes > 900,
            "higher volume does not fill the physical level"
        );
        assert_eq!(volume_at_design_position(1100.0, 986.0), Some(0.0));
        assert_eq!(volume_at_design_position(1100.0, 922.0), Some(1.0));
        for level in 0..VOLUME_TICKS.len() {
            assert_eq!(volume_level(volume_for_level(level)), level);
        }
    }

    #[test]
    fn vinyl_is_a_generous_play_pause_target_without_including_the_deck() {
        assert!(record_at_design_position(489.0, 824.0));
        assert!(record_at_design_position(489.0, 690.0));
        assert!(!record_at_design_position(958.0, 682.0));
        assert!(!record_at_design_position(1100.0, 900.0));
    }

    #[test]
    fn authored_record_shading_bounces_across_a_quarter_turn() {
        let bands = [0.0; BAND_COUNT];
        let frame = |spin| {
            render_scene(SceneData {
                mood: Mood::Calm,
                song: "song",
                artist: "artist",
                bands: &bands,
                spin,
                progress: 0.5,
                volume: 0.5,
                playing: true,
            })
        };
        let before = frame(0.0);
        let after = frame(std::f32::consts::FRAC_PI_2);
        let changes = (90..=888)
            .flat_map(|x| (681..=1018).map(move |y| (x, y)))
            .filter(|&(x, y)| before.get_pixel(x, y) != after.get_pixel(x, y))
            .count();
        assert!(
            changes > 1_000,
            "only {changes} authored shading pixels changed exposure"
        );
    }

    #[test]
    fn reported_regression_spin_bounces_authored_shading_without_moving_art() {
        let frame = |phase| {
            let mut canvas = Canvas {
                image: mood_base(Mood::Calm).clone(),
            };
            draw_record_frame(&mut canvas, Mood::Calm, phase);
            canvas.image
        };
        let before = frame(0.0);
        let after = frame(std::f32::consts::FRAC_PI_2);
        let label_changes = (350..=628)
            .flat_map(|x| (741..=881).map(move |y| (x, y)))
            .filter(|&(x, y)| {
                label_radius(x as f32, y as f32) <= LABEL_FIXED_RADIUS
                    && before.get_pixel(x, y) != after.get_pixel(x, y)
            })
            .count();
        assert_eq!(
            label_changes, 0,
            "the source artwork itself rotated instead of keeping the disc fixed"
        );

        let shading_changes = record_destinations()
            .iter()
            .filter(|&&index| {
                let x = index % WIDTH;
                let y = index / WIDTH;
                before.get_pixel(x, y) != after.get_pixel(x, y)
            })
            .count();
        assert!(
            shading_changes > 1_000,
            "authored record shading did not bounce with platter phase"
        );
    }

    #[test]
    fn authored_vinyl_shading_mask_never_leaves_the_source_record() {
        let shading = record_shading_indices();
        assert!(
            (1_000..20_000).contains(&shading.len()),
            "source shading mask contains {} pixels",
            shading.len()
        );
        for &index in shading {
            assert!(index < WIDTH * HEIGHT);
            assert!(record_shading_mask()[index as usize]);
            let x = index % WIDTH;
            let y = index / WIDTH;
            assert!(record_annulus_pixel(x, y));
            assert!(!tonearm_source_shape(x as f32, y as f32));
        }
    }

    #[test]
    fn tonearm_visibly_sweeps_with_song_progress() {
        let bands = [0.0; BAND_COUNT];
        let frame = |progress| {
            render_scene(SceneData {
                mood: Mood::Calm,
                song: "song",
                artist: "artist",
                bands: &bands,
                spin: 0.0,
                progress,
                volume: 0.5,
                playing: true,
            })
        };
        let before = frame(0.0);
        let after = frame(1.0);
        let changed = (500..1040)
            .flat_map(|x| (600..1050).map(move |y| (x, y)))
            .filter(|&(x, y)| before.get_pixel(x, y) != after.get_pixel(x, y))
            .count();
        assert!(changed > 10_000, "tonearm remains visually stationary");
    }

    #[test]
    fn stylus_starts_on_the_run_in_and_advances_linearly_to_the_inner_groove() {
        let mut previous = f32::INFINITY;
        for step in 0..=20 {
            let progress = step as f32 / 20.0;
            let radius = stylus_vinyl_radius(needle_angle(progress));
            let expected = super::lerp(OUTER_GROOVE_RADIUS, INNER_GROOVE_RADIUS, progress);
            assert!(
                (radius - expected).abs() < 0.001,
                "progress {progress} placed stylus at radius {radius}, expected {expected}"
            );
            assert!(
                radius <= previous,
                "stylus moved outward at progress {progress}"
            );
            previous = radius;
        }
    }

    #[test]
    fn waveform_palette_has_a_broad_harmonious_color_mix() {
        let palettes = Mood::ALL.map(|mood| {
            (0..12)
                .map(|index| {
                    let color = waveform_color(mood.palette(), index as f32 / 11.0);
                    (color.0, color.1, color.2)
                })
                .collect::<HashSet<_>>()
        });
        assert!(palettes.iter().all(|colors| colors.len() == 12));
        for left in 0..palettes.len() {
            for right in left + 1..palettes.len() {
                assert_ne!(
                    palettes[left],
                    palettes[right],
                    "{} and {} use the same waveform colors",
                    Mood::ALL[left].name(),
                    Mood::ALL[right].name()
                );
            }
        }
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
