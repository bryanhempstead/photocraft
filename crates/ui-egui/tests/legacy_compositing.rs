//! Preferences › Performance › Legacy Compositing: the GPU canvas takes its pixels from the CPU
//! compositor, the reference. Skips when no GPU adapter exists (like `live_stroke_canvas.rs`).

use photocraft_ui_egui::PhotocraftApp;
use serde_json::json;

#[test]
fn legacy_compositing_preference_composites_on_the_cpu() {
    let built = std::panic::catch_unwind(|| {
        egui_kittest::Harness::builder().with_size(egui::vec2(900.0, 640.0)).with_max_steps(64).wgpu().build_eframe(|cc| {
            PhotocraftApp::setup_context(&cc.egui_ctx, Default::default());
            let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), Default::default());
            if let Some(rs) = cc.wgpu_render_state.as_ref() {
                app.set_wgpu(rs.clone());
            }
            app
        })
    });
    let Ok(mut h) = built else {
        eprintln!("skipping: no GPU adapter");
        return;
    };
    let app = h.state_mut();
    app.run("file.new", json!({"width": 400, "height": 300})).expect("new");
    app.sync_views();
    h.run_steps(4);
    assert_eq!(h.state().perf.gpu_fallback, None, "the wgpu compositor draws this document");
    // Switching it on recomposites what is already on screen, and switching it off goes back.
    for legacy in [true, false] {
        h.state_mut().run("prefs.set", json!({"path": "performance.legacyCompositing", "value": legacy})).expect("set");
        h.run_steps(4);
        let fallback = h.state().perf.gpu_fallback.clone();
        assert_eq!(fallback.as_deref().is_some_and(|f| f.contains("Legacy Compositing")), legacy, "{legacy}: {fallback:?}");
    }
}
