use waxyy::{
    analysis::BAND_COUNT,
    mood::Mood,
    scene::{SceneData, SceneRenderer, HEIGHT, WIDTH},
};

#[test]
fn public_renderer_reuses_a_full_size_framebuffer_across_states() {
    let bands = [0.0; BAND_COUNT];
    let mut renderer = SceneRenderer::new();
    let mut allocation = None;
    for phase in [0.0, 0.01, std::f32::consts::TAU] {
        let frame = renderer.render(&SceneData {
            mood: Mood::Focused,
            song: "integration test",
            artist: "waxyy",
            bands: &bands,
            spin: phase,
            needle_phase: phase,
            progress: 0.5,
            volume: 0.7,
            playing: true,
        });
        assert_eq!(frame.dimensions(), (WIDTH, HEIGHT));
        assert!(frame.pixels().all(|pixel| pixel[3] == 255));
        let pointer = frame.as_raw().as_ptr();
        assert_eq!(*allocation.get_or_insert(pointer), pointer);
    }
}
