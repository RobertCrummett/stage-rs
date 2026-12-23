//! Presents frames in one configuration and reports each one, so a wedge can
//! be attributed to a configuration rather than guessed at.
//!
//!     present_probe <flip|blt> <vsync|novsync> <visible|cloaked|offscreen> <frames> [adapter]
//!
//! One process per configuration, on purpose: a `Present` that never returns
//! leaves a thread the kernel cannot reap, and a process in that state can only
//! be abandoned. The driver script starts each configuration under a timeout
//! and reads the last line this printed to know how far it got.
//!
//! `cloaked` builds the window the way the watcher's `--reload` does -- shown
//! to Win32 and cloaked from the compositor -- draws thirty frames that way,
//! then reveals it, which is the runtime's own order of events. `offscreen`
//! puts the window a hundred thousand pixels to the right, which is the
//! rectangle a stale `resume:` line once replayed.

#[cfg(windows)]
use std::io::Write as _;
#[cfg(windows)]
use std::time::Instant;

#[cfg(windows)]
use stage_platform::{Window, WindowConfig};
#[cfg(windows)]
use stage_render_d3d11::{Presenter, sys};

/// Direct3D is Windows' alone, and so is this probe of it.
#[cfg(not(windows))]
fn main() {
    eprintln!("present_probe measures Direct3D, which only Windows has");
}

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let effect = match args.first().map(String::as_str) {
        Some("blt") => sys::DXGI_SWAP_EFFECT_DISCARD,
        _ => sys::DXGI_SWAP_EFFECT_FLIP_DISCARD,
    };
    let vsync = args.get(1).map(String::as_str) != Some("novsync");
    let placement = args.get(2).map(String::as_str).unwrap_or("visible");
    let frames: usize = args.get(3).and_then(|n| n.parse().ok()).unwrap_or(120);
    // A fifth argument names the adapter, as `--adapter` does: an index or a
    // piece of the name. Absent, the policy chooses.
    let adapter: Option<String> = args.get(4).cloned();

    let mut out = std::io::stdout().lock();
    // Also to a file, line by line, when `PROBE_LOG` names one: a process that
    // wedges never closes its stdout pipe, so a reader at the other end never
    // sees what it printed. A file survives that.
    let mut log = std::env::var_os("PROBE_LOG")
        .and_then(|path| std::fs::OpenOptions::new().create(true).append(true).open(path).ok());
    let mut say = |out: &mut std::io::StdoutLock<'_>, line: &str| {
        let _ = writeln!(out, "{line}");
        let _ = out.flush();
        if let Some(log) = log.as_mut() {
            let _ = writeln!(log, "{line}");
            let _ = log.flush();
        }
    };
    say(
        &mut out,
        &format!("probe effect={effect} vsync={vsync} placement={placement} frames={frames}"),
    );

    stage_platform::init_dpi_awareness();
    let mut window = Window::new(&WindowConfig {
        title: "present probe".into(),
        width: 960,
        height: 540,
        at: (placement == "offscreen").then_some((100_000, 100_000)),
        visible: placement != "cloaked",
    })
    .expect("a window");
    say(&mut out, "window up");

    let (width, height) = window.client_size();
    // SAFETY: the window outlives the presenter -- it is declared first and so
    // dropped last.
    let mut presenter = unsafe {
        Presenter::with_effect(
            window.raw_handle(),
            width.max(1),
            height.max(1),
            effect,
            adapter.as_deref(),
        )
    }
    .expect("a presenter");
    say(
        &mut out,
        &format!("presenter up: {:?}", presenter.device().adapter().map(|a| a.name.clone())),
    );

    let started = Instant::now();
    let mut worst_ms = 0.0f64;
    for frame in 0..frames {
        let _ = window.poll_events();
        if window.should_close() {
            say(&mut out, "closed by the user");
            break;
        }
        let shade = (frame % 60) as f32 / 60.0;
        presenter.clear([shade, 0.2, 1.0 - shade, 1.0]);
        let before = Instant::now();
        if let Err(error) = presenter.present(vsync) {
            say(&mut out, &format!("frame {frame}: present failed: {error}"));
            break;
        }
        let took = before.elapsed().as_secs_f64() * 1000.0;
        worst_ms = worst_ms.max(took);
        if frame % 10 == 0 || took > 100.0 {
            say(
                &mut out,
                &format!(
                    "frame {frame} present {took:.1} ms, worst {worst_ms:.1}, elapsed {:.0} ms",
                    started.elapsed().as_secs_f64() * 1000.0
                ),
            );
        }
        if placement == "cloaked" && frame == 30 {
            window.show();
            say(&mut out, "revealed");
        }
    }
    say(&mut out, &format!("done: worst present {worst_ms:.1} ms"));
    window.close();
    say(&mut out, "window closed");
}
