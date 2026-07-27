use std::{
    io::Cursor,
    time::{Duration, Instant},
};

use image::ImageFormat;
use waxyy::{
    analysis::BAND_COUNT,
    mood::Mood,
    scene::{SceneData, SceneRenderer},
};

fn data(bands: &[f32; BAND_COUNT], spin: f32) -> SceneData<'_> {
    SceneData {
        mood: Mood::Calm,
        song: "regression",
        artist: "waxyy",
        bands,
        spin,
        needle_phase: 0.0,
        progress: 0.55,
        volume: 0.72,
        playing: true,
    }
}

#[test]
fn scheduler_targets_sixty_frames_per_second() {
    assert!(
        waxyy::app::FRAME_INTERVAL <= Duration::from_millis(17),
        "scheduler caps rendering at {:?}",
        waxyy::app::FRAME_INTERVAL
    );
}

#[test]
fn spinning_source_pixels_are_clipped_to_the_visible_vinyl_silhouette() {
    let bands = [0.0; BAND_COUNT];
    let mut renderer = SceneRenderer::new();
    let before = renderer.render(&data(&bands, 0.0)).clone();
    let after = renderer
        .render(&data(&bands, std::f32::consts::FRAC_PI_2))
        .clone();

    let leaks: Vec<_> = before
        .enumerate_pixels()
        .zip(after.pixels())
        .filter_map(|((x, y, before), after)| {
            if before == after || !(59..=919).contains(&x) || !(681..=1035).contains(&y) {
                return None;
            }
            // Surveyed against the supplied artwork. The rotating source
            // pixels must never paint the deck or platter.
            let nx = (x as f32 - 489.0) / 424.0;
            let ny = (y as f32 - 824.0) / 207.0;
            (nx * nx + ny * ny > 0.94_f32.powi(2)).then_some((x, y))
        })
        .take(32)
        .collect();

    assert!(
        leaks.is_empty(),
        "rotating pixels escaped vinyl at {leaks:?}"
    );
}

#[test]
fn spin_moves_the_actual_source_label_pixels() {
    let bands = [0.0; BAND_COUNT];
    let mut renderer = SceneRenderer::new();
    let before = renderer.render(&data(&bands, 0.0)).clone();
    let after = renderer
        .render(&data(&bands, std::f32::consts::FRAC_PI_2))
        .clone();
    let changed = (350..640)
        .flat_map(|x| (741..881).map(move |y| (x, y)))
        .filter(|&(x, y)| {
            let nx = (x as f32 - 489.0) / 140.0;
            let ny = (y as f32 - 811.0) / 70.0;
            nx * nx + ny * ny <= 1.0 && before.get_pixel(x, y) != after.get_pixel(x, y)
        })
        .count();
    assert!(
        changed > 2_000,
        "only {changed} source-label pixels moved; the disc still looks stationary"
    );
}

#[test]
fn spin_keeps_the_vinyl_art_fixed_and_moves_only_the_center_label() {
    let bands = [0.0; BAND_COUNT];
    let mut renderer = SceneRenderer::new();
    let before = renderer.render(&data(&bands, 0.0)).clone();
    let after = renderer
        .render(&data(&bands, std::f32::consts::FRAC_PI_2))
        .clone();

    let (inside_label, outside_label) = (59..=919)
        .flat_map(|x| (681..=1035).map(move |y| (x, y)))
        .filter(|&(x, y)| before.get_pixel(x, y) != after.get_pixel(x, y))
        .fold((0, 0), |(inside, outside), (x, y)| {
            let label_x = (x as f32 - 489.0) / 140.0;
            let label_y = (y as f32 - 811.0) / 70.0;
            if label_x * label_x + label_y * label_y <= 0.88_f32.powi(2) {
                (inside + 1, outside)
            } else {
                (inside, outside + 1)
            }
        });

    assert!(
        inside_label > 2_000,
        "center-label decoration did not visibly rotate"
    );
    assert_eq!(
        outside_label, 0,
        "{outside_label} vinyl/reflection pixels rotated into destructive wedges"
    );
}

#[test]
fn adjacent_cached_frames_advance_without_stalling() {
    let bands = [0.0; BAND_COUNT];
    let mut renderer = SceneRenderer::new();
    let before = renderer.render(&data(&bands, 0.0)).clone();
    let after = renderer
        .render(&data(&bands, std::f32::consts::TAU / 120.0))
        .clone();
    let changed = (59..=919)
        .flat_map(|x| (681..=1035).map(move |y| (x, y)))
        .filter(|&(x, y)| before.get_pixel(x, y) != after.get_pixel(x, y))
        .count();

    assert!(
        changed > 100,
        "adjacent cached source frames stalled with only {changed} changed pixels"
    );
}

#[test]
fn every_step_of_a_complete_revolution_uses_a_distinct_cached_frame() {
    let bands = [0.0; BAND_COUNT];
    let mut renderer = SceneRenderer::new();
    let mut previous = renderer.render(&data(&bands, 0.0)).clone();

    for step in 1..120 {
        let phase = step as f32 / 120.0 * std::f32::consts::TAU;
        let current = renderer.render(&data(&bands, phase)).clone();
        let changed = (59..=919)
            .flat_map(|x| (681..=1035).map(move |y| (x, y)))
            .filter(|&(x, y)| previous.get_pixel(x, y) != current.get_pixel(x, y))
            .count();
        assert!(
            changed > 100,
            "cached record animation stalled at revolution frame {step}"
        );
        previous = current;
    }
}

#[test]
fn a_complete_revolution_returns_to_the_identical_record_frame() {
    let bands = [0.0; BAND_COUNT];
    let mut renderer = SceneRenderer::new();
    let before = renderer.render(&data(&bands, 0.0)).clone();
    let after = renderer
        .render(&data(&bands, std::f32::consts::TAU))
        .clone();

    let changed = (59..=919)
        .flat_map(|x| (681..=1035).map(move |y| (x, y)))
        .filter(|&(x, y)| before.get_pixel(x, y) != after.get_pixel(x, y))
        .count();
    assert_eq!(changed, 0, "record animation has a loop-boundary glitch");
}

#[test]
fn complete_frame_production_meets_a_twenty_fps_budget() {
    let bands = [0.25; BAND_COUNT];
    let mut renderer = SceneRenderer::new();
    let _ = renderer.render(&data(&bands, 0.0));

    let frames = 12;
    let started = Instant::now();
    for index in 0..frames {
        let phase = index as f32 / frames as f32 * std::f32::consts::TAU;
        let frame = renderer.render(&data(&bands, phase));
        let mut png = Cursor::new(Vec::new());
        frame.write_to(&mut png, ImageFormat::Png).unwrap();
    }
    let elapsed = started.elapsed();
    // Debug image encoding is intentionally unoptimized; the release threshold
    // is the production contract that prevents a sub-20 FPS renderer.
    let per_frame_budget = if cfg!(debug_assertions) { 750 } else { 50 };
    let budget = Duration::from_millis(per_frame_budget * frames);
    assert!(
        elapsed <= budget,
        "{frames} complete PNG frames took {elapsed:?}, budget {budget:?}"
    );
}
