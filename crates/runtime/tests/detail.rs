//! When the runtime asks for a sharper window, and when it does not.
//!
//! The rule under test is ADR-0014's: a figure wants more pixels exactly when
//! the camera is putting more device pixels on it than the stored texture has
//! texels. Asking too eagerly re-decodes files for no visible gain; asking too
//! late leaves the presenter looking at a soft figure.

use stage_core::{Abs, Point, Rect, ResourceKind, Size, Span, Transform};
use stage_render::TextureCache;
use stage_runtime::Camera;
use stage_runtime::detail::wanted;
use stage_scene::{Image, Resources, Scene};

/// A 16 by 9 inch page in points, which is what a slide is.
fn page() -> Size {
    Size::new(Abs::inches(16.0), Abs::inches(9.0))
}

/// A scene with one figure filling most of the page, and a cache holding it
/// stored at `stored` pixels across out of `source`.
fn figure(source: u32, stored: u32) -> (Scene, TextureCache, stage_core::ResourceId) {
    let mut resources = Resources::new();
    let id = resources.register("Figures/map.png", ResourceKind::Image, Span::DETACHED);
    let mut scene = Scene::new();
    let root = scene.add_group(None);
    let node = scene
        .add_image(Some(root), Image::new(id, Size::new(Abs::inches(12.0), Abs::inches(6.75))));
    scene.set_transform(node, Transform::translate(Abs::inches(2.0), Abs::inches(1.0)));

    let mut textures = TextureCache::with_max_dimension(stored);
    let pixels = vec![128u8; (source as usize) * (source as usize * 9 / 16) * 4];
    textures
        .insert_rgba8(id, source, source * 9 / 16, &pixels)
        .expect("the figure goes into the cache");
    (scene, textures, id)
}

/// The camera's view transform for a viewport of `across` device pixels.
fn view(camera: &Camera, across: f64) -> (Transform, Size) {
    let viewport = Size::new(Abs::pt(across), Abs::pt(across * 9.0 / 16.0));
    // A slide is 16 inches wide; the viewport is `across` pixels wide.
    let scale = across / page().width.to_pt();
    (Transform::uniform_scale(scale).pre_concat(camera.view(page())), viewport)
}

#[test]
fn a_figure_shown_whole_at_its_stored_resolution_asks_for_nothing() {
    // Stored at 4096 across, shown 12 inches wide on a 1920-pixel viewport:
    // about 1440 device pixels against 3072 stored texels over that width.
    let (scene, textures, _) = figure(8000, 4096);
    let (transform, viewport) = view(&Camera::framing(page()), 1920.0);
    assert!(
        wanted(&scene, transform, viewport, &textures).is_empty(),
        "a figure with texels to spare needs no window"
    );
}

#[test]
fn zooming_in_far_enough_asks_for_a_window() {
    let (scene, textures, id) = figure(8000, 1024);
    let mut camera = Camera::framing(page());
    camera.zoom = 8.0;
    let (transform, viewport) = view(&camera, 1920.0);

    let requests = wanted(&scene, transform, viewport, &textures);
    assert_eq!(requests.len(), 1, "the one figure on screen wants a window");
    let request = requests[0];
    assert_eq!(request.resource, id);
    assert!(
        request.across > 1024,
        "a window must be finer than what is stored: {}",
        request.across
    );
    assert!(request.across <= 8000, "and never finer than the file itself: {}", request.across);
}

#[test]
fn the_region_asked_for_is_the_part_on_screen_not_the_whole_figure() {
    let (scene, textures, _) = figure(8000, 1024);
    let mut camera = Camera::framing(page());
    camera.zoom = 8.0;
    let (transform, viewport) = view(&camera, 1920.0);

    let request = wanted(&scene, transform, viewport, &textures)[0];
    let whole = Rect::from_corners(Point::ZERO, Point::new(Abs::pt(8000.0), Abs::pt(4500.0)));
    assert!(
        request.region.width() < whole.width() / 2.0,
        "zoomed eight times in, the visible part is a small fraction: {} of {}",
        request.region.width().to_pt(),
        whole.width().to_pt()
    );
    assert!(request.region.width() > Abs::ZERO);
    // And it stays inside the figure.
    assert!(request.region.min.x >= Abs::ZERO && request.region.min.y >= Abs::ZERO);
    assert!(request.region.max.x <= whole.max.x && request.region.max.y <= whole.max.y);
}

#[test]
fn a_window_already_held_is_not_asked_for_again() {
    let (scene, mut textures, id) = figure(8000, 1024);
    let mut camera = Camera::framing(page());
    camera.zoom = 8.0;
    let (transform, viewport) = view(&camera, 1920.0);

    let request = wanted(&scene, transform, viewport, &textures)[0];
    let across = request.across;
    let down = (f64::from(across) * request.region.height().to_pt()
        / request.region.width().to_pt()) as u32;
    let window = vec![200u8; (across as usize) * (down as usize) * 4];
    let texture = textures.get_mut(id).expect("the figure is cached");
    assert!(texture.set_detail(request.region, across, down.max(1), &window));

    assert!(
        wanted(&scene, transform, viewport, &textures).is_empty(),
        "the window that was just put on covers exactly what was asked for"
    );
}

#[test]
fn a_hidden_figure_is_never_asked_for() {
    let (mut scene, textures, _) = figure(8000, 1024);
    let node = scene
        .nodes()
        .iter()
        .find(|n| matches!(n.kind, stage_scene::NodeKind::Image(_)))
        .expect("the figure")
        .id;
    scene.set_visible(node, false);
    let mut camera = Camera::framing(page());
    camera.zoom = 8.0;
    let (transform, viewport) = view(&camera, 1920.0);
    assert!(wanted(&scene, transform, viewport, &textures).is_empty());
}

#[test]
fn a_figure_already_at_the_files_own_resolution_asks_for_nothing() {
    // Stored uncapped: there is nothing more in the file to fetch, however far
    // the camera goes in, and asking would re-decode for no gain.
    let (scene, textures, _) = figure(1024, 4096);
    let mut camera = Camera::framing(page());
    camera.zoom = 20.0;
    let (transform, viewport) = view(&camera, 1920.0);
    assert!(
        wanted(&scene, transform, viewport, &textures).is_empty(),
        "the file has no more pixels to give"
    );
}

#[test]
fn requests_come_back_softest_first() {
    // Two figures side by side, one stored four times coarser than the other.
    // With one decoder free, the softer one is the one worth fixing first.
    let mut resources = Resources::new();
    let sharp = resources.register("Figures/sharp.png", ResourceKind::Image, Span::DETACHED);
    let soft = resources.register("Figures/soft.png", ResourceKind::Image, Span::DETACHED);
    let mut scene = Scene::new();
    let root = scene.add_group(None);
    for (id, x) in [(sharp, 0.5), (soft, 8.5)] {
        let node = scene
            .add_image(Some(root), Image::new(id, Size::new(Abs::inches(7.0), Abs::inches(4.0))));
        scene.set_transform(node, Transform::translate(Abs::inches(x), Abs::inches(2.5)));
    }

    let mut textures = TextureCache::with_max_dimension(4096);
    let big = vec![128u8; 4000 * 2250 * 4];
    textures.insert_rgba8(sharp, 4000, 2250, &big).expect("cached");
    // Same file size, stored much coarser: a bigger shortfall at the same zoom.
    let mut coarse = TextureCache::with_max_dimension(500);
    coarse.insert_rgba8(soft, 4000, 2250, &big).expect("cached");
    let window = coarse.get(soft).expect("cached").clone();
    textures
        .absorb(stage_render::Loaded { id: soft, region: None, result: Ok(window), source: None })
        .ok();

    let mut camera = Camera::framing(page());
    camera.zoom = 6.0;
    let (transform, viewport) = view(&camera, 1920.0);
    let requests = wanted(&scene, transform, viewport, &textures);
    assert!(!requests.is_empty(), "at least the coarse figure wants a window");
    assert_eq!(requests[0].resource, soft, "the softest figure is asked for first");
}
