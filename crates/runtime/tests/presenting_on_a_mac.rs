//! A slide presented in a Mac window is the slide `render` draws.
//!
//! `render` already draws the same pixels on a Mac as on Windows (the example
//! decks' references). What this adds is the path a talk takes: the runtime's
//! software renderer drawing into a real window's surface, the window server
//! compositing it, and the window read back off the screen -- compared with
//! the headless render of the same scene at the same size, pixel for pixel.
//!
//! A program of its own (`harness = false`), because a Mac allows a window
//! only on the main thread. Run from a logged-in session:
//! `cargo test -p stage-runtime --test presenting_on_a_mac`.

#[cfg(not(target_os = "macos"))]
fn main() {}

#[cfg(target_os = "macos")]
fn main() {
    mac::run();
}

#[cfg(target_os = "macos")]
mod mac {
    use std::path::Path;

    use stage_core::{Abs, Color, Transform};
    use stage_deck::prelude::*;
    use stage_doc::{Page, TextStyle};
    use stage_platform::{Window, WindowConfig};
    use stage_render::Canvas;
    use stage_render::scene_render::{self, Frame};
    use stage_runtime::deck::{Compiled, FontRequest};
    use stage_runtime::{Renderer, SoftwareRenderer};

    /// How far in, in points, the window server rounds a window's corners off.
    const CORNER: f64 = 24.0;

    pub(super) fn run() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/assets");
        let request = FontRequest {
            directories: vec![Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/fonts")],
            ..FontRequest::default()
        };
        // A grey page. Black would hide a dark line drawn over the slide's edge,
        // and with none at all this was white on white: the type and the
        // equation were compared without ever being visible.
        let page = Page {
            fill: Some(Color::rgb(90, 100, 110)),
            text: TextStyle {
                fill: Some(Color::WHITE),
                size: Some(Abs::pt(60.0)),
                ..TextStyle::default()
            },
            ..Page::default()
        };
        // Type, prose, a photograph and an equation: what a slide has.
        let slide = content![
            place(Top + Left)
                .at(inches(1.0), inches(0.8))
                .body(text("Radon, presented").size(pt(96.0))),
            place(Top + Left)
                .at(inches(1.0), inches(2.6))
                .body(text("Shape from the weather; level from the data.").size(pt(44.0))),
            place(Top + Right)
                .at(inches(-1.0), inches(2.4))
                .body(image("mars.jpg").width(inches(6.5))),
            place(Bottom + Left).at(inches(1.0), inches(-1.0)).body(math("d = G m + a r")),
        ];
        let deck = Compiled::compile_content(&slide, page, &root, &request);
        assert!(deck.diagnostics.items().is_empty(), "{:?}", deck.diagnostics);
        let scene = deck.slide(0).expect("a slide");

        let mut window = Window::new(&WindowConfig {
            title: "presenting on a Mac".into(),
            width: 800,
            height: 450,
            at: None,
            visible: true,
        })
        .expect("a window; is there a logged-in session?");
        settle(&mut window);
        let (width, height) = window.client_size();
        let cores = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        let camera = Transform::uniform_scale(f64::from(width) / deck.page.width.to_pt());

        // The talk's path: the renderer the frame loop uses, into the window.
        let mut renderer = SoftwareRenderer::new(&window, width, height, cores);
        renderer.begin(Color::BLACK);
        let started = std::time::Instant::now();
        renderer.draw(scene, camera, &Frame::new(&deck.textures)).expect("drawn");
        renderer.present().expect("presented");
        let took = started.elapsed();
        settle(&mut window);

        // `render`'s path: the same scene, headless, at the same size.
        let mut canvas = Canvas::filled(width, height, Color::BLACK);
        scene_render::render_across(scene, &mut canvas, camera, None, &deck.textures, cores);
        let mut expected = vec![0u8; width as usize * height as usize * 4];
        canvas.write_bgra8_into(&mut expected, cores);

        let (captured_width, captured_height, captured) =
            window.composited().expect("the system reads a program its own window");
        assert_eq!(captured_width, width);
        let top = (captured_height - height) as usize;
        let corner = (CORNER * window.scale_factor()) as usize;
        let (w, h) = (width as usize, height as usize);
        let (mut worst, mut differing, mut compared) = (0u8, 0usize, 0usize);
        for y in 0..h {
            for x in 0..w {
                if y + corner >= h && (x < corner || x + corner >= w) {
                    continue;
                }
                let got = &captured[((top + y) * w + x) * 4..][..3];
                let want = &expected[(y * w + x) * 4..][..3];
                let d = got.iter().zip(want).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
                worst = worst.max(d);
                differing += usize::from(d > 0);
                compared += 1;
            }
        }
        println!(
            "{width}x{height} at scale {}: drawn and presented in {:.1} ms; on screen, {differing} of {compared} \
             pixels differ from `render`, worst by {worst}",
            window.scale_factor(),
            took.as_secs_f64() * 1e3
        );
        assert!(worst <= 2, "the window does not show what `render` draws: {worst} apart");
        println!("presenting_on_a_mac: ok");
    }

    /// A moment of pumping, so the window is on screen and has composited.
    fn settle(window: &mut Window) {
        for _ in 0..30 {
            window.poll_events();
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}
