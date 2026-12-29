//! The player graph of `PlayerController.swift`, run in manual (offline)
//! rendering mode: no audio device, no sound.
//!
//!   player ─ time-pitch ─ main mixer ─ (rendered into a buffer)

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

use apple_av::{AudioEngine, AudioFormat, AudioNode, ManualRenderingStatus, PcmBuffer, PlayerNode, TimePitch};

const BLOCK: u32 = 8_192;

fn block(format: &AudioFormat, value: f32) -> PcmBuffer {
    let mut buffer = PcmBuffer::new(format, BLOCK).unwrap();
    buffer.set_frame_length(BLOCK);
    for channel in buffer.float_channels_mut().unwrap() {
        channel.fill(value);
    }
    buffer
}

#[test]
fn scheduled_buffers_play_and_complete() {
    let format = AudioFormat::standard(48_000.0, 2).unwrap();
    let engine = AudioEngine::new();
    let node = PlayerNode::new();
    let time_pitch = TimePitch::new();

    engine.enable_manual_rendering_offline(&format, 4_096).unwrap();
    assert!(engine.is_in_manual_rendering_mode());
    engine.attach(&node).unwrap();
    engine.attach(&time_pitch).unwrap();
    engine.connect(&node, &time_pitch, Some(&format)).unwrap();
    engine.connect(&time_pitch, &engine.main_mixer_node(), Some(&format)).unwrap();
    engine.prepare();
    assert_eq!(node.output_format(0), format);

    assert!(!engine.is_running());
    assert!(node.last_render_time().is_none() || !node.is_playing());
    engine.start().unwrap();
    assert!(engine.is_running());

    assert_eq!(time_pitch.rate(), 1.0);
    time_pitch.set_rate(1.0);
    assert_eq!(node.volume(), 1.0);

    // Four blocks, as BlockReader keeps scheduled; each reports back.
    let completed = Arc::new(AtomicUsize::new(0));
    let (tx, rx) = mpsc::channel::<usize>();
    for i in 0..4 {
        let (completed, tx) = (completed.clone(), tx.clone());
        node.schedule_buffer(block(&format, 0.25), move || {
            completed.fetch_add(1, Ordering::SeqCst);
            let _ = tx.send(i);
        })
        .unwrap();
    }
    node.play().unwrap();
    assert!(node.is_playing());

    // Render 12 × 4096 frames: the 32768 scheduled and silence after.
    let mut out = PcmBuffer::new(&format, 4_096).unwrap();
    let mut rendered = 0i64;
    let mut audible = 0usize;
    for _ in 0..12 {
        let status = engine.render_offline(4_096, &mut out).unwrap();
        assert_eq!(status, ManualRenderingStatus::Success);
        assert_eq!(out.frame_length(), 4_096);
        rendered += i64::from(out.frame_length());
        audible += out.float_channel(0).unwrap().iter().filter(|s| s.abs() > 0.05).count();
    }
    assert_eq!(rendered, 49_152);
    assert_eq!(engine.manual_rendering_sample_time(), 49_152);

    // The completion handlers run on another thread, once each, in order.
    let mut order = Vec::new();
    while order.len() < 4 {
        order.push(rx.recv_timeout(Duration::from_secs(10)).expect("completion handler"));
    }
    assert_eq!(order, [0, 1, 2, 3]);
    assert_eq!(completed.load(Ordering::SeqCst), 4);

    // What was heard: the scheduled frames, give or take the time-pitch
    // unit's fade in and out.
    let scheduled = 4 * BLOCK as usize;
    assert!(
        audible > scheduled - 4_096 && audible <= scheduled + 4_096,
        "{audible} audible frames for {scheduled} scheduled"
    );

    // `tick()`: lastRenderTime → playerTime, in frames since play().
    let node_time = node.last_render_time().expect("lastRenderTime while running");
    assert!(node_time.is_sample_time_valid());
    let player_time = node.player_time(&node_time).expect("playerTime while playing");
    assert_eq!(player_time.sample_rate(), 48_000.0);
    // The player runs a little ahead of what has come out of the graph:
    // the time-pitch unit pulls its input early (observed: 3584 frames).
    assert!(
        player_time.sample_time() >= rendered && player_time.sample_time() <= rendered + 8_192,
        "player time {} after {rendered} rendered frames",
        player_time.sample_time()
    );
    eprintln!("player time {} after {rendered} rendered frames", player_time.sample_time());

    // pause(): the player time is gone (`tick()` then keeps the time it had).
    node.pause();
    assert!(!node.is_playing());
    assert!(node.last_render_time().and_then(|t| node.player_time(&t)).is_none());

    // stop() (a seek): what is scheduled is dropped, and its handlers run.
    for _ in 0..2 {
        let completed = completed.clone();
        let tx = tx.clone();
        node.schedule_buffer(block(&format, 0.25), move || {
            completed.fetch_add(1, Ordering::SeqCst);
            let _ = tx.send(99);
        })
        .unwrap();
    }
    node.schedule_buffer_without_completion(block(&format, 0.25)).unwrap();
    node.stop();
    for _ in 0..2 {
        assert_eq!(rx.recv_timeout(Duration::from_secs(10)).expect("handler after stop"), 99);
    }
    assert_eq!(completed.load(Ordering::SeqCst), 6);

    engine.stop();
    assert!(!engine.is_running());
}

#[test]
fn rate_changes_how_fast_the_player_consumes() {
    let format = AudioFormat::standard(48_000.0, 1).unwrap();
    let engine = AudioEngine::new();
    let node = PlayerNode::new();
    let time_pitch = TimePitch::new();
    engine.enable_manual_rendering_offline(&format, 4_096).unwrap();
    engine.attach(&node).unwrap();
    engine.attach(&time_pitch).unwrap();
    engine.connect(&node, &time_pitch, Some(&format)).unwrap();
    engine.connect(&time_pitch, &engine.main_mixer_node(), Some(&format)).unwrap();
    engine.start().unwrap();
    time_pitch.set_rate(2.0);
    assert_eq!(time_pitch.rate(), 2.0);

    for _ in 0..16 {
        node.schedule_buffer_without_completion(block(&format, 0.25)).unwrap();
    }
    node.play().unwrap();
    let mut out = PcmBuffer::new(&format, 4_096).unwrap();
    for _ in 0..8 {
        engine.render_offline(4_096, &mut out).unwrap();
    }
    // 32768 frames rendered at double speed: the player is about 65536
    // frames into its own timeline (what `tick()` adds to `startFrame`).
    let player_time = node.player_time(&node.last_render_time().unwrap()).unwrap().sample_time();
    assert!((60_000..=72_000).contains(&player_time), "player time {player_time}");
    engine.stop();
}

#[test]
fn starting_a_player_without_an_engine_is_an_error_not_a_crash() {
    let node = PlayerNode::new();
    let error = node.play().unwrap_err();
    assert!(error.ns_error().is_none(), "{error:?}");
    eprintln!("play() on a node outside an engine: {error}");
}
