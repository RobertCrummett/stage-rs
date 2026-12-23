//! Scene introspection.
//!
//! AGENTS.md §41 asks that a developer be able to point at an object and ask
//! *"Why is this object here?"*, and get back its source location, node type,
//! bounds, transform, parent, children and resources. §58 wants a scene
//! inspector in the developer tooling.
//!
//! This module is that answer in text form. The eventual interactive inspector
//! is a different presentation of the same data, so the data is assembled here
//! rather than inside a UI.

use crate::{NodeKind, Scene};
use stage_core::{NodeId, Rect};
use std::fmt::Write;

/// Deepest indentation the tree dump renders literally.
const MAX_INDENT: usize = 32;

/// Formats a handle as its scene-local number.
///
/// A raw [`NodeId`] carries its scene tag in the high bits and prints as an
/// eleven-digit number, which is useless to read.
fn short(scene: &Scene, id: NodeId) -> String {
    match scene.local_index(id) {
        Some(index) => format!("#{index}"),
        None => "#<foreign>".into(),
    }
}

/// Describes one node in detail.
///
/// Returns an explanatory message rather than an empty string for an unknown
/// handle — a debugging tool that silently returns nothing about a stale handle
/// wastes more time than it saves.
pub fn explain(scene: &Scene, id: NodeId) -> String {
    let Some(node) = scene.get(id) else {
        return format!("{id:?} is not a node in this scene");
    };

    let mut out = String::new();
    let _ = writeln!(out, "{} {}", short(scene, node.id), node.kind.label());

    if let Some(name) = &node.name {
        let _ = writeln!(out, "  name       {name}");
    }
    // The deck's own source location, which is what a person asking "why is
    // this here?" wants (§41, §66). `#[track_caller]` on `place` and `tag` is
    // where it comes from; a node built by hand has none.
    match (&node.origin, node.span.is_detached()) {
        (Some(origin), _) => {
            let _ = writeln!(out, "  source     {}:{}:{}", origin.file, origin.line, origin.column);
        }
        (None, false) => {
            let _ = writeln!(
                out,
                "  source     file {} bytes {}..{}",
                node.span.source.0, node.span.start, node.span.end
            );
        }
        (None, true) => {
            let _ = writeln!(out, "  source     <synthesised>");
        }
    }

    if let Some(placement) = &node.placement {
        // The arithmetic an author wrote, not its result.
        let _ = writeln!(
            out,
            "  placed     anchor ({:.2}, {:.2}) in  offset ({:+.2}, {:+.2}) in",
            placement.anchor.x.to_inches(),
            placement.anchor.y.to_inches(),
            placement.offset.0.to_inches(),
            placement.offset.1.to_inches(),
        );
    }

    // The plane a figure declared, if it declared one (§19b). Both ends of each
    // axis, in the order the figure holds them, because "top" and "bottom" is
    // the question a reader has — whether north is up is a property of this
    // figure and not of the plane.
    if let Some(plane) = &node.plane {
        let _ = writeln!(out, "  plane      {}", plane.name);
        let _ = writeln!(
            out,
            "  extent     x {} .. {}   y {} .. {}  (left to right, top to bottom)",
            plane.extent.left, plane.extent.right, plane.extent.top, plane.extent.bottom,
        );
    }

    // What a plot is showing (§25), which is the question once somebody has
    // zoomed into one: the ranges on screen are not the ones in the source, and
    // these are the numbers a step would have to say to get here again.
    if let Some(plot) = &node.plot {
        if plot.is_drawn() {
            let axis = |log: bool| if log { ", logarithmic" } else { "" };
            let _ = writeln!(
                out,
                "  showing    x {} .. {}{}   y {} .. {}{}",
                plot.x.0,
                plot.x.1,
                axis(plot.log.0),
                plot.y.0,
                plot.y.1,
                axis(plot.log.1),
            );
            if (plot.x, plot.y) != plot.home {
                let ((x0, x1), (y0, y1)) = plot.home;
                let _ = writeln!(out, "  whole      x {x0} .. {x1}   y {y0} .. {y1}");
            }
        } else {
            let _ = writeln!(out, "  showing    nothing: no data to fit, or no room to draw in");
        }
        if plot.fixed {
            let _ = writeln!(out, "  fixed      the wheel and a drag go to the slide");
        }
    }

    // Typography, which the reference decks fiddle with more than anything
    // else and which nothing reported. The font is an *index* into the chain
    // the scene was laid out with, because that is what a shaped run carries;
    // whoever holds the chain resolves it to a name, and the runtime does.
    if let Some(run) = &node.text {
        let _ = writeln!(out, "  text       \"{}\"", shorten(&run.text, 48));
        let _ = writeln!(
            out,
            "  set in     font #{} at {:.1} pt in {}",
            run.font,
            run.size,
            hex(run.fill)
        );
        let _ = writeln!(out, "  glyphs     {}", run.glyphs.len());
    } else if let Some(summary) = typography(scene, id) {
        // A tag is a group, and the question "what is this text?" is asked of
        // the tag rather than of the run three levels below it.
        let _ = writeln!(out, "  set in     {summary}");
    }

    let _ = writeln!(out, "  transform  {:?}", node.transform);
    let _ = writeln!(out, "  world      {:?}", scene.world_transform(id));
    let _ = writeln!(out, "  local bnds {}", describe_rect(scene.local_bounds(id)));
    let _ = writeln!(out, "  world bnds {}", describe_rect(scene.world_bounds(id)));
    let _ = writeln!(out, "  opacity    {}", node.opacity);
    let _ = writeln!(out, "  visible    {}", node.visible);

    match &node.parent {
        Some(parent) => {
            let ancestors = scene.ancestors(id);
            let chain: Vec<String> = ancestors.iter().map(|&a| short(scene, a)).collect();
            let _ = writeln!(out, "  parent     {}", short(scene, *parent));
            let _ = writeln!(out, "  ancestors  {}", chain.join(" -> "));
        }
        None => {
            let _ = writeln!(out, "  parent     <root>");
        }
    }

    if node.children.is_empty() {
        let _ = writeln!(out, "  children   none");
    } else {
        let kids: Vec<String> = node
            .children
            .iter()
            .map(|&c| {
                let label = scene.get(c).map_or("?", |n| n.kind.label());
                format!("{}:{label}", short(scene, c))
            })
            .collect();
        let _ = writeln!(out, "  children   {}", kids.join(", "));
    }

    if let NodeKind::Shape(shape) = &node.kind {
        let _ = writeln!(out, "  verbs      {}", shape.path.verbs().len());
        let _ = writeln!(
            out,
            "  fill       {}",
            shape.fill.map_or("none".into(), |p| format!("{:?}", p.color))
        );
        let _ = writeln!(
            out,
            "  stroke     {}",
            shape.stroke.map_or("none".into(), |s| format!(
                "{:?} wide {:?}",
                s.stroke.width, s.paint.color
            ))
        );
    }

    out
}

/// Renders the whole scene as an indented tree.
///
/// Draw order top to bottom, which is also z-order: later lines are drawn over
/// earlier ones (§12).
pub fn tree(scene: &Scene) -> String {
    let mut out = String::new();
    for &root in scene.roots() {
        write_subtree(scene, root, 0, &mut out);
    }
    out
}

/// Writes a node and its subtree, iteratively.
///
/// A debugging tool that overflows the stack on the very structure you are
/// trying to debug would be worse than useless.
fn write_subtree(scene: &Scene, id: NodeId, depth: usize, out: &mut String) {
    let mut stack = vec![(id, depth)];
    while let Some((id, depth)) = stack.pop() {
        let Some(node) = scene.get(id) else { continue };
        // Indentation is capped. Past a few dozen levels it conveys nothing,
        // and building it per line is quadratic in depth: a 200,000-deep scene
        // spent minutes assembling gigabytes of spaces before printing a line.
        let indent = "  ".repeat(depth.min(MAX_INDENT));
        let depth_note =
            if depth > MAX_INDENT { format!("(depth {depth}) ") } else { String::new() };
        let name = node.name.as_ref().map_or(String::new(), |n| format!(" {n}"));

        let mut flags = Vec::new();
        if !node.visible {
            flags.push("hidden".to_string());
        }
        if node.opacity < 1.0 {
            flags.push(format!("opacity {}", node.opacity));
        }
        if !node.transform.is_identity(1e-9) {
            flags.push(format!("{:?}", node.transform));
        }
        let suffix =
            if flags.is_empty() { String::new() } else { format!("  [{}]", flags.join(", ")) };

        let _ = writeln!(
            out,
            "{indent}{depth_note}{} {}{name}{suffix}",
            short(scene, node.id),
            node.kind.label()
        );
        for &child in node.children.iter().rev() {
            stack.push((child, depth + 1));
        }
    }
}

/// The distinct sizes and colours of the text under a node.
///
/// `None` when there is none. A summary rather than a list of every run,
/// because a paragraph is dozens of runs and three of them differing is the
/// only interesting fact: "44.0 pt in #ffffff" answers the question, and
/// forty identical lines do not.
fn typography(scene: &Scene, id: NodeId) -> Option<String> {
    let mut seen: Vec<(u16, u64, [u8; 4])> = Vec::new();
    let mut described: Vec<String> = Vec::new();
    let mut stack = vec![id];
    while let Some(current) = stack.pop() {
        let Some(node) = scene.get(current) else { continue };
        if let Some(run) = &node.text {
            // Sizes are compared at a tenth of a point: two runs that differ in
            // the twelfth decimal place are one size to anybody reading this.
            let [r, g, b, a] = run.fill.to_rgba8();
            let key = (run.font, (run.size * 10.0).round() as u64, [r, g, b, a]);
            if !seen.contains(&key) {
                seen.push(key);
                described.push(format!(
                    "font #{} at {:.1} pt in {}",
                    run.font,
                    run.size,
                    hex(run.fill)
                ));
            }
        }
        stack.extend(node.children.iter().copied());
    }
    match described.len() {
        0 => None,
        1..=3 => Some(described.join(", ")),
        n => Some(format!("{}, and {} more", described[..2].join(", "), n - 2)),
    }
}

/// A colour as `#rrggbb`, or `#rrggbbaa` when it is not opaque.
fn hex(colour: stage_core::Color) -> String {
    let [r, g, b, a] = colour.to_rgba8();
    if a == 255 {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
    }
}

/// The first `most` characters, with an ellipsis if there were more.
fn shorten(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_string();
    }
    text.chars().take(most).collect::<String>() + "..."
}

/// A rectangle in the form the rest of this reads.
fn describe_rect(rect: Rect) -> String {
    if rect.is_empty() {
        return "empty".into();
    }
    format!(
        "{:.1},{:.1} .. {:.1},{:.1} ({:.1} x {:.1})",
        rect.min.x.to_pt(),
        rect.min.y.to_pt(),
        rect.max.x.to_pt(),
        rect.max.y.to_pt(),
        rect.width().to_pt(),
        rect.height().to_pt()
    )
}
