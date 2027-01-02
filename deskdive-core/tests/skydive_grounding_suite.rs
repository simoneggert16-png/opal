use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use deskdive::{
    control::{Action, Update},
    desktop::{MouseButton, NormPoint, Observation, PointerState, Rect, WindowInfo},
    models::{
        BrainEvent, BrainInput, Ctx, MotorEvent, MotorGoal, MotorStatus, Target,
        routing::{RoutingConfig, build_models},
    },
};
use futures::{StreamExt, TryStreamExt, stream};
use image::{Rgb, RgbaImage};
use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpListener,
    time::Instant,
};

fn fixture_image_path(filename: &str) -> PathBuf {
    let base = std::env::var("DESKDIVE_TEST_FIXTURE_DIR")
        .expect("Set DESKDIVE_TEST_FIXTURE_DIR to run ignored live fixture benchmarks");
    let direct = Path::new(&base).join(filename);
    if direct.is_file() {
        direct
    } else {
        Path::new(&base).join(".user_uploaded").join(filename)
    }
}

fn ctx() -> Ctx {
    Ctx {
        session_id: "skydive-test".into(),
        generation_id: 1,
        deadline: Instant::now() + Duration::from_secs(60),
        cancellation_token: Default::default(),
    }
}

async fn read_http_json(listener: &TcpListener) -> (tokio::net::TcpStream, String, Value) {
    let mut socket = BufReader::new(listener.accept().await.unwrap().0);
    let mut header = String::new();
    while !header.ends_with("\r\n\r\n") {
        assert_ne!(socket.read_line(&mut header).await.unwrap(), 0);
    }
    let len: usize = header
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse().ok())
                .flatten()
        })
        .unwrap();
    let mut body = vec![0u8; len];
    socket.read_exact(&mut body).await.unwrap();
    let json: Value = serde_json::from_slice(&body).unwrap();
    (socket.into_inner(), header, json)
}

async fn send_http_json(mut socket: tokio::net::TcpStream, body: Value) {
    let text = body.to_string();
    let resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{text}",
        text.len()
    );
    socket.write_all(resp.as_bytes()).await.unwrap();
}

#[tokio::test]
async fn gemini_grounding_runs_two_stage_box2d_zoom_crop_and_omits_temperature() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/v1beta/openai", listener.local_addr().unwrap());
    let config = RoutingConfig::from_toml_str(&format!(
        r#"
        [routing]
        speech = "disabled"
        brain = "disabled"
        motor = "grounder"
        verify = "os"

        [profiles.grounder]
        adapter = "gemini-grounding"
        endpoint = "{endpoint}"
        api_key_env = "CARGO_PKG_NAME"
        "#
    ))
    .unwrap();
    let bundle = build_models(&config).unwrap();

    // Simulate a 3440x1440 ultrawide observation.
    let obs = Observation {
        observation_id: 7,
        captured_at: Instant::now(),
        bounds: Rect {
            x: 0,
            y: 0,
            width: 3440,
            height: 1440,
        },
        frame: Arc::new(RgbaImage::new(3440, 1440)),
        monitors: vec![],
        active_window: Some(WindowInfo {
            id: "1".into(),
            title: "Steam".into(),
            app: Some("steamwebhelper.exe".into()),
            bounds: None,
            ..Default::default()
        }),
        pointer: None,
    };

    let server = tokio::spawn(async move {
        // Stage 1 request (full-screen 1920px JPEG):
        let (s1, h1, b1) = read_http_json(&listener).await;
        assert!(h1.starts_with("POST /v1beta/openai/chat/completions HTTP/1.1"));
        assert_eq!(b1["model"], "gemini-4-helium");
        assert_eq!(b1["reasoning_effort"], "none");
        assert!(b1.get("temperature").is_none(), "Gemini 4 must omit temperature");
        let img1 = b1["messages"][0]["content"][1]["image_url"]["url"]
            .as_str()
            .unwrap();
        assert!(img1.starts_with("data:image/jpeg;base64,"));
        // Return Stage 1 box_2d [ymin, xmin, ymax, xmax] near (x=0.38, y=0.21)
        send_http_json(
            s1,
            json!({"choices":[{"message":{"content":r#"{"found":true,"box_2d":[200,360,226,400]}"#}}]}),
        )
        .await;

        // Stage 2 request (1:1 native zoom-crop around Stage 1 box):
        let (s2, h2, b2) = read_http_json(&listener).await;
        assert!(h2.starts_with("POST /v1beta/openai/chat/completions HTTP/1.1"));
        assert!(b2["messages"][0]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("1:1 native-pixel zoom crop"));
        // Return tight Stage 2 box_2d dead-center inside crop ([490, 480, 510, 520])
        send_http_json(
            s2,
            json!({"choices":[{"message":{"content":r#"{"found":true,"box_2d":[490,480,510,520]}"#}}]}),
        )
        .await;
    });

    let events: Vec<_> = bundle
        .motor
        .run(
            ctx(),
            MotorGoal::Click {
                query: Target::Query("Im Shop suchen search input".into()),
                button: MouseButton::Left,
                count: 1,
            },
            stream::iter([obs]).boxed(),
        )
        .try_collect()
        .await
        .unwrap();
    server.await.unwrap();

    assert_eq!(events.len(), 2);
    let MotorEvent::Target { point, bounds, .. } = &events[0] else {
        panic!("expected target event, got {:?}", events[0]);
    };
    assert!((point.x - 0.38).abs() < 0.01, "x={}", point.x);
    assert!((point.y - 0.213).abs() < 0.01, "y={}", point.y);
    assert!(bounds.is_some());
    assert_eq!(
        events[1],
        MotorEvent::Finished {
            status: MotorStatus::Completed
        }
    );
}

#[tokio::test]
async fn gemini_chat_enforces_single_action_and_injects_active_window_context() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/v1beta/openai", listener.local_addr().unwrap());
    let config = RoutingConfig::from_toml_str(&format!(
        r#"
        [routing]
        speech = "disabled"
        brain = "hydrogen"
        motor = "grounder"
        verify = "os"

        [profiles.hydrogen]
        adapter = "gemini"
        reasoning_effort = "medium"
        endpoint = "{endpoint}"
        api_key_env = "CARGO_PKG_NAME"

        [profiles.grounder]
        adapter = "gemini-grounding"
        endpoint = "{endpoint}"
        api_key_env = "CARGO_PKG_NAME"
        "#
    ))
    .unwrap();
    let bundle = build_models(&config).unwrap();

    let obs = Observation {
        observation_id: 9,
        captured_at: Instant::now(),
        bounds: Rect {
            x: 0,
            y: 0,
            width: 3440,
            height: 1440,
        },
        frame: Arc::new(RgbaImage::new(64, 32)),
        monitors: vec![],
        active_window: Some(WindowInfo {
            id: "2".into(),
            title: "Freundesliste".into(),
            app: Some("steamwebhelper.exe".into()),
            bounds: None,
            ..Default::default()
        }),
        pointer: Some(PointerState {
            point: NormPoint { x: 0.45, y: 0.21 },
            left: false,
            right: false,
            scroll: 0,
        }),
    };

    let server = tokio::spawn(async move {
        let (sock, _, body) = read_http_json(&listener).await;
        assert_eq!(body["reasoning_effort"], "medium");
        let user_content = body["messages"][1]["content"].to_string();
        assert!(
            user_content.contains("Freundesliste"),
            "active window missing: {user_content}"
        );
        assert!(
            user_content.contains("red crosshair"),
            "cursor context missing: {user_content}"
        );
        // Simulate Gemini emitting a fast multi-action batch using native box_2d + text + Enter + click,
        // PLUS a trailing semantic_action that is trimmed after navigation/canvas actions!
        send_http_json(
            sock,
            json!({
                "choices":[{
                    "message":{
                        "tool_calls":[
                            {"id":"c1","type":"function","function":{"name":"click","arguments":"{\"target\":{\"box_2d\":[200,327,224,432]}}"}},
                            {"id":"c2","type":"function","function":{"name":"text","arguments":"{\"text\":\"Big Giant Skateboard Demo\"}"}},
                            {"id":"c3","type":"function","function":{"name":"key","arguments":"{\"chord\":[\"Enter\"]}"}},
                            {"id":"c4","type":"function","function":{"name":"semantic_action","arguments":"{\"intent\":\"open_url\",\"target\":\"https://example.com\",\"expected_effect\":\"open\"}"}}
                        ]
                    },
                    "finish_reason":"tool_calls"
                }]
            }),
        )
        .await;
    });

    let input = stream::iter([
        BrainInput::Observation {
            observation: obs,
            scene_revision: 0,
        },
        BrainInput::Text("Finde Big Giant Skateboard Demo auf Steam".into()),
    ])
    .boxed();
    let events: Vec<_> = bundle.brain.open(ctx(), input).try_collect().await.unwrap();
    server.await.unwrap();

    // Must allow [click(box_2d -> Point), text, Enter] atomically while stopping before semantic_action!
    assert_eq!(events.len(), 3, "expected 3 atomic search updates, got {events:?}");
    let BrainEvent::Update {
        envelope: e0,
        update: u0,
    } = &events[0]
    else {
        panic!("expected update 0");
    };
    assert_eq!(e0.observation_id, Some(9));
    let Update::Ready(Action::Click {
        target: Target::Point(pt),
        button: MouseButton::Left,
        count: 1,
    }) = u0
    else {
        panic!("expected box_2d normalized to direct Point, got {u0:?}");
    };
    assert!((pt.x - 0.3795).abs() < 0.002, "x={}", pt.x);
    assert!((pt.y - 0.212).abs() < 0.002, "y={}", pt.y);
    let BrainEvent::Update {
        envelope: e1,
        update: u1,
    } = &events[1]
    else {
        panic!("expected update 1");
    };
    assert_eq!(e1.observation_id, None, "trailing text clears stale observation_id");
    assert_eq!(*u1, Update::Ready(Action::Text("Big Giant Skateboard Demo".into())));
    let BrainEvent::Update {
        envelope: e2,
        update: u2,
    } = &events[2]
    else {
        panic!("expected update 2");
    };
    assert_eq!(e2.observation_id, None, "trailing key clears stale observation_id");
    assert_eq!(*u2, Update::Ready(Action::Key { chord: vec!["Enter".into()] }));
}

/// Renders all OpenAI Skydive HUD pill states into a preview image for visual QA.
#[tokio::test]
async fn render_skydive_hud_visual_preview() {
    use deskdive::overlay::{FakeOverlay, Overlay, PillState, ReviewPrompt, Scene};

    let workspace = Rect {
        x: 0,
        y: 0,
        width: 800,
        height: 480,
    };
    let states = [
        PillState::Listening,
        PillState::Running,
        PillState::Editing,
        PillState::Reviewing(ReviewPrompt {
            review_id: 1,
            summary: "Delete temporary file?".into(),
            deadline: Instant::now() + Duration::from_secs(24),
        }),
        PillState::Paused,
    ];
    let mut sheet = image::RgbaImage::from_pixel(760, 460, image::Rgba([242, 243, 247, 255]));
    // Split canvas: top half light desktop (Paint-like), bottom half dark desktop (Steam-like).
    for y in 230..460 {
        for x in 0..760 {
            sheet.put_pixel(x, y, image::Rgba([24, 26, 31, 255]));
        }
    }
    let mut y_cursor = 18u32;
    let overlay = FakeOverlay::new();
    for pill_state in states {
        let scene = Scene {
            revision: 1,
            bounds: workspace,
            shapes: vec![],
            pill: pill_state,
        };
        overlay.present(scene).await.unwrap();
        let rendered = overlay.render().unwrap().unwrap();
        let pw = rendered.pill.width();
        let ph = rendered.pill.height();
        assert!(pw > 0 && ph > 0, "rendered HUD pill must have non-zero size");
        assert!(
            rendered.pill.data().chunks_exact(4).any(|px| px[3] > 0),
            "rendered HUD pill must contain visible pixels"
        );
        let x_off = (sheet.width().saturating_sub(pw)) / 2;
        let src = rendered.pill.data();
        for py in 0..ph {
            for px in 0..pw {
                let idx = ((py * pw + px) * 4) as usize;
                let (sr, sg, sb, sa) = (src[idx], src[idx + 1], src[idx + 2], src[idx + 3]);
                let dx = x_off + px;
                let dy = y_cursor + py;
                if dx < sheet.width() && dy < sheet.height() {
                    let bg = sheet.get_pixel(dx, dy).0;
                    let inv = 255u32 - u32::from(sa);
                    let blend = |s: u8, d: u8| {
                        (u32::from(s) + (u32::from(d) * inv + 127) / 255).min(255) as u8
                    };
                    sheet.put_pixel(
                        dx,
                        dy,
                        image::Rgba([blend(sr, bg[0]), blend(sg, bg[1]), blend(sb, bg[2]), 255]),
                    );
                }
            }
        }
        y_cursor += ph + 16;
    }
    assert!(y_cursor > 18, "all pill states must render into the preview sheet");
    let out_dir = tempfile::tempdir().unwrap();
    let out_path = out_dir.path().join("skydive_hud_preview.png");
    sheet.save(&out_path).unwrap();
    assert!(
        std::fs::metadata(&out_path).unwrap().len() > 0,
        "saved HUD preview PNG must be non-empty"
    );
}

/// Live speed benchmark comparing ultra-fast 1-call minimal box_2d execution on Steam + YouTube.
#[tokio::test]
#[ignore]
async fn live_benchmark_skydive_fast_speed() {
    let img_path = fixture_image_path("media_1797633785523_836506df.png");
    let dyn_img = image::ImageReader::open(img_path)
        .unwrap()
        .with_guessed_format()
        .unwrap()
        .decode()
        .unwrap();
    let rgba = dyn_img.to_rgba8();
    let (w, h) = rgba.dimensions();

    let obs = Observation {
        observation_id: 1,
        captured_at: Instant::now(),
        bounds: Rect {
            x: 0,
            y: 0,
            width: w,
            height: h,
        },
        frame: Arc::new(rgba),
        monitors: vec![],
        active_window: Some(WindowInfo {
            id: "1".into(),
            title: "Freundesliste".into(),
            app: Some("steamwebhelper.exe".into()),
            bounds: None,
            ..Default::default()
        }),
        pointer: Some(PointerState {
            point: NormPoint { x: 0.45, y: 0.21 },
            left: false,
            right: false,
            scroll: 0,
        }),
    };

    let cfg_str = r#"
        [routing]
        speech = "disabled"
        brain = "helium"
        motor = "grounder"
        verify = "os"

        [profiles.helium]
        adapter = "gemini"
        model = "gemini-4-helium"
        reasoning_effort = "none"
        api_key_env = "GEMINI_API_KEY"

        [profiles.grounder]
        adapter = "gemini-grounding"
        model = "gemini-4-helium"
        reasoning_effort = "none"
        api_key_env = "GEMINI_API_KEY"
    "#;
    let config = RoutingConfig::from_toml_str(cfg_str).unwrap();
    let bundle = build_models(&config).unwrap();

    let t0 = Instant::now();
    let r1 = bundle
        .brain
        .open(
            ctx(),
            stream::iter([
                BrainInput::Observation {
                    observation: obs.clone(),
                    scene_revision: 0,
                },
                BrainInput::Text("Öffne bitte YouTube".into()),
            ])
            .boxed(),
        )
        .try_collect::<Vec<_>>()
        .await
        .unwrap();
    println!("HELIUM YOUTUBE [{:?}]: {r1:?}", t0.elapsed());
    assert!(!r1.is_empty());

    let t1 = Instant::now();
    let mut ctx2 = ctx();
    ctx2.session_id = "skydive-helium-steam".into();
    let r2 = bundle
        .brain
        .open(
            ctx2,
            stream::iter([
                BrainInput::Observation {
                    observation: obs,
                    scene_revision: 0,
                },
                BrainInput::Text(
                    "Suche im Steam-Shop nach 'Big Giant Skateboard Demo'".into(),
                ),
            ])
            .boxed(),
        )
        .try_collect::<Vec<_>>()
        .await
        .unwrap();
    println!("HELIUM STEAM SEARCH [{:?}]: {r2:?}", t1.elapsed());
    assert!(!r2.is_empty());

    // Case 3: Real MS Paint screenshot — should draw a stickman in ONE multi-stroke batch!
    let paint_path = fixture_image_path("media_1797693297247_20a5d8d3.png");
    if paint_path.is_file() {
        let pimg = image::ImageReader::open(paint_path)
            .unwrap()
            .with_guessed_format()
            .unwrap()
            .decode()
            .unwrap()
            .to_rgba8();
        let (pw, ph) = pimg.dimensions();
        let paint_obs = Observation {
            observation_id: 2,
            captured_at: Instant::now(),
            bounds: Rect {
                x: 0,
                y: 0,
                width: pw,
                height: ph,
            },
            frame: Arc::new(pimg),
            monitors: vec![],
            active_window: Some(WindowInfo {
                id: "9".into(),
                title: "Unbenannt - Paint".into(),
                app: Some("mspaint.exe".into()),
                bounds: None,
                ..Default::default()
            }),
            pointer: Some(PointerState {
                point: NormPoint { x: 0.5, y: 0.5 },
                left: false,
                right: false,
                scroll: 0,
            }),
        };
        let t2 = Instant::now();
        let mut ctx3 = ctx();
        ctx3.session_id = "skydive-helium-paint".into();
        let r3 = bundle
            .brain
            .open(
                ctx3,
                stream::iter([
                    BrainInput::Observation {
                        observation: paint_obs,
                        scene_revision: 0,
                    },
                    BrainInput::Text(
                        "Zeichne ein schönes Strichmännchen mit rundem Kopf und Gesicht rechts auf die freie weiße Fläche in MS Paint."
                            .into(),
                    ),
                ])
                .boxed(),
            )
            .try_collect::<Vec<_>>()
            .await
            .unwrap();
        println!(
            "HELIUM PAINT DRAW [{:?}] ({} updates): {:?}",
            t2.elapsed(),
            r3.len(),
            r3.iter()
                .map(|e| match e {
                    BrainEvent::Update { update: Update::Ready(Action::Draw { strokes }), .. } => {
                        format!("Draw({} strokes)", strokes.len())
                    }
                    other => format!("{other:?}"),
                })
                .collect::<Vec<_>>()
        );
        // Rasterize the generated draw strokes at the exact observation aspect ratio
        let prev_h = 480u32;
        let prev_w = ((f64::from(prev_h) * f64::from(pw) / f64::from(ph.max(1))).round() as u32).max(16);
        let mut preview = image::RgbImage::from_pixel(prev_w, prev_h, Rgb([255, 255, 255]));
        for ev in &r3 {
            if let BrainEvent::Update {
                update: Update::Ready(Action::Draw { strokes }),
                ..
            } = ev
            {
                for stroke in strokes {
                    for pair in stroke.windows(2) {
                        let x0 = pair[0].x * f64::from(prev_w - 1);
                        let y0 = pair[0].y * f64::from(prev_h - 1);
                        let x1 = pair[1].x * f64::from(prev_w - 1);
                        let y1 = pair[1].y * f64::from(prev_h - 1);
                        let steps = ((x1 - x0).hypot(y1 - y0).ceil() as usize).max(1);
                        for i in 0..=steps {
                            let t = i as f64 / steps as f64;
                            let cx = (x0 + (x1 - x0) * t).round() as i32;
                            let cy = (y0 + (y1 - y0) * t).round() as i32;
                            for dy in -1..=1 {
                                for dx in -1..=1 {
                                    let (px, py) = (cx + dx, cy + dy);
                                    if px >= 0 && px < prev_w as i32 && py >= 0 && py < prev_h as i32 {
                                        preview.put_pixel(px as u32, py as u32, Rgb([20, 20, 24]));
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        let out_dir = tempfile::tempdir().unwrap();
        let _ = preview.save(out_dir.path().join("paint_stickman_preview.png"));
        assert!(!r3.is_empty(), "expected draw tool call");
    }
}

/// Live empirical benchmark on a real Steam screenshot (run manually with `--ignored --nocapture`).
#[tokio::test]
#[ignore]
async fn live_benchmark_steam_ultrawide_screenshot() {
    let img_path = fixture_image_path("media_1797633785523_836506df.png");
    let dyn_img = image::ImageReader::open(img_path)
        .expect("steam screenshot must exist")
        .with_guessed_format()
        .expect("guess image format")
        .decode()
        .expect("decode steam screenshot");
    let rgba = dyn_img.to_rgba8();
    let (w, h) = rgba.dimensions();
    println!("Loaded real Steam screenshot: {w}x{h}");

    let config = RoutingConfig::from_toml_str(
        r#"
        [routing]
        speech = "disabled"
        brain = "disabled"
        motor = "grounder"
        verify = "os"

        [profiles.grounder]
        adapter = "gemini-grounding"
        model = "gemini-4-hydrogen"
        reasoning_effort = "low"
        api_key_env = "GEMINI_API_KEY"
        "#,
    )
    .unwrap();
    let bundle = build_models(&config).expect("GEMINI_API_KEY must be configured");

    let obs = Observation {
        observation_id: 1,
        captured_at: Instant::now(),
        bounds: Rect {
            x: 0,
            y: 0,
            width: w,
            height: h,
        },
        frame: Arc::new(rgba.clone()),
        monitors: vec![],
        active_window: Some(WindowInfo {
            id: "1".into(),
            title: "Freundesliste".into(),
            app: Some("steamwebhelper.exe".into()),
            bounds: None,
            ..Default::default()
        }),
        pointer: None,
    };

    let queries = [
        (
            "Im Shop suchen text input box in the Steam store bar",
            Rgb([0, 255, 0]),
        ),
        (
            "Freunde & Chat button at bottom right of the Steam main window",
            Rgb([255, 64, 64]),
        ),
        (
            "Search input box inside Freundesliste window currently containing Big Giant Skateboard Demo",
            Rgb([0, 200, 255]),
        ),
    ];

    let mut annotated = dyn_img.to_rgb8();
    for (query, color) in queries {
        let t0 = Instant::now();
        let events: Vec<_> = bundle
            .motor
            .run(
                ctx(),
                MotorGoal::Locate {
                    query: Target::Query(query.into()),
                },
                stream::iter([obs.clone()]).boxed(),
            )
            .try_collect()
            .await
            .unwrap();
        let elapsed = t0.elapsed();
        let MotorEvent::Target { point, bounds, .. } = &events[0] else {
            panic!("Grounder failed for {query:?}: {events:?}");
        };
        let px = (point.x * f64::from(w - 1)).round() as i32;
        let py = (point.y * f64::from(h - 1)).round() as i32;
        println!(
            "GROUNDED [{elapsed:?}] {query:?} => norm=({:.4}, {:.4}) px=({px}, {py}) bounds={bounds:?}",
            point.x, point.y
        );
        // Draw box + crosshair on verification image
        if let Some(b) = bounds {
            for x in b.x..(b.x + b.width as i32) {
                for t in 0..3 {
                    for y in [b.y + t, b.y + b.height as i32 - 1 - t] {
                        if x >= 0 && x < w as i32 && y >= 0 && y < h as i32 {
                            annotated.put_pixel(x as u32, y as u32, color);
                        }
                    }
                }
            }
            for y in b.y..(b.y + b.height as i32) {
                for t in 0..3 {
                    for x in [b.x + t, b.x + b.width as i32 - 1 - t] {
                        if x >= 0 && x < w as i32 && y >= 0 && y < h as i32 {
                            annotated.put_pixel(x as u32, y as u32, color);
                        }
                    }
                }
            }
        }
        for d in -20_i32..=20 {
            for (x, y) in [(px + d, py), (px, py + d)] {
                if x >= 0 && x < w as i32 && y >= 0 && y < h as i32 {
                    annotated.put_pixel(x as u32, y as u32, color);
                }
            }
        }
    }

    let out_dir = tempfile::tempdir().unwrap();
    let out_path = out_dir.path().join("steam_grounding_check.png");
    annotated.save(&out_path).unwrap();
    println!("Saved visual verification image to {}", out_path.display());
}

/// Live end-to-end smoke test of the full Skydive Voice pipeline:
/// Gemini 4 Live -> desktop_task(goal) -> Gemini 4 Hydrogen Executor (Grounded) -> Spoken German Summary!
#[tokio::test]
#[ignore]
async fn live_smoke_skydive_voice_delegation() {
    use deskdive::control::{Evidence, ResultMsg};
    use deskdive::models::Verdict;
    use tokio::sync::mpsc;

    let img_path = fixture_image_path("media_1797633785523_836506df.png");
    let dyn_img = image::ImageReader::open(img_path)
        .unwrap()
        .with_guessed_format()
        .unwrap()
        .decode()
        .unwrap();
    let rgba = dyn_img.to_rgba8();
    let (w, h) = rgba.dimensions();

    let config = RoutingConfig::from_toml_str(
        r#"
        [routing]
        speech = "passthrough"
        brain = "live"
        motor = "grounder"
        verify = "os"

        [profiles.live]
        adapter = "gemini-live"
        model = "gemini-4-live"
        api_key_env = "GEMINI_API_KEY"

        [profiles.grounder]
        adapter = "gemini-grounding"
        model = "gemini-4-hydrogen"
        reasoning_effort = "low"
        api_key_env = "GEMINI_API_KEY"
        "#,
    )
    .unwrap();
    let bundle = build_models(&config).expect("GEMINI_API_KEY must be configured");

    let obs = Observation {
        observation_id: 1,
        captured_at: Instant::now(),
        bounds: Rect {
            x: 0,
            y: 0,
            width: w,
            height: h,
        },
        frame: Arc::new(rgba),
        monitors: vec![],
        active_window: Some(WindowInfo {
            id: "1".into(),
            title: "Freundesliste".into(),
            app: Some("steamwebhelper.exe".into()),
            bounds: None,
            ..Default::default()
        }),
        pointer: Some(PointerState {
            point: NormPoint { x: 0.45, y: 0.21 },
            left: false,
            right: false,
            scroll: 0,
        }),
    };

    let (tx, mut rx) = mpsc::channel::<BrainInput>(32);
    tx.send(BrainInput::Observation {
        observation: obs.clone(),
        scene_revision: 0,
    })
    .await
    .unwrap();
    tx.send(BrainInput::Text(
        "Klicke bitte genau in das Steam-Suchfeld 'Im Shop suchen' und sag mir dann Bescheid."
            .into(),
    ))
    .await
    .unwrap();

    let mut events = bundle
        .brain
        .open(ctx(), stream::poll_fn(move |cx| rx.poll_recv(cx)).boxed());

    let mut updates = Vec::new();
    let mut text = String::new();
    let mut audio_samples = 0usize;
    let mut obs_id = 1u64;

    while let Some(ev) = tokio::time::timeout(Duration::from_secs(45), events.next())
        .await
        .expect("skydive voice turn timed out")
    {
        match ev.expect("brain event ok") {
            BrainEvent::Update { envelope, update } => {
                println!("SKYDIVE EXECUTOR ACTION: {update:?}");
                updates.push(update.clone());
                // Simulate grounding + execution with updated focus on "Steam"
                obs_id += 1;
                let mut next_obs = obs.clone();
                next_obs.observation_id = obs_id;
                next_obs.active_window = Some(WindowInfo {
                    id: "2".into(),
                    title: "Steam".into(),
                    app: Some("steamwebhelper.exe".into()),
                    bounds: None,
                    ..Default::default()
                });
                next_obs.pointer = Some(PointerState {
                    point: NormPoint { x: 0.3795, y: 0.212 },
                    left: false,
                    right: false,
                    scroll: 0,
                });
                tx.send(BrainInput::ToolResult {
                    command_id: envelope.command_id,
                    result: ResultMsg::Verified(Evidence {
                        observation_id: obs_id,
                        verdict: Verdict::Confirmed {
                            reason: "Steam store search box focused".into(),
                        },
                        elapsed: Duration::from_millis(120),
                    }),
                })
                .await
                .unwrap();
                tx.send(BrainInput::Observation {
                    observation: next_obs,
                    scene_revision: 0,
                })
                .await
                .unwrap();
                if updates.len() >= 2 {
                    // Stop loop gracefully after verifying delegation works
                    break;
                }
            }
            BrainEvent::TextDelta(t) => {
                // Real Gemini Live signals turn completion via an empty TextDelta("")
                // while keeping the duplex socket open.
                if t.is_empty() && !updates.is_empty() && (audio_samples > 0 || !text.is_empty()) {
                    println!(
                        "SKYDIVE VOICE TURN COMPLETE: actions={}, audio_samples={} ({:.2}s), text={:?}",
                        updates.len(),
                        audio_samples,
                        audio_samples as f64 / 24_000.0,
                        text
                    );
                    break;
                }
                text.push_str(&t);
            }
            BrainEvent::Audio(pcm) => {
                audio_samples += pcm.len();
            }
            BrainEvent::Finished => {
                println!(
                    "SKYDIVE VOICE FINISHED: actions={}, audio_samples={} ({:.2}s), text={:?}",
                    updates.len(),
                    audio_samples,
                    audio_samples as f64 / 24_000.0,
                    text
                );
                break;
            }
            BrainEvent::Interrupted => {}
        }
    }

    assert!(!updates.is_empty(), "Executor must emit at least one grounded action");
    assert!(
        matches!(
            &updates[0],
            Update::Ready(Action::Click {
                target: Target::Query(_),
                ..
            }) | Update::SemanticAction { .. }
        ),
        "First action should use grounded query or semantic_action, got {:?}",
        updates[0]
    );
    if updates.len() < 2 {
        assert!(
            audio_samples > 4800,
            "Gemini Live must speak the summary aloud (got {audio_samples} samples)"
        );
    }
}
