//! Tiles kept on disk (#716): a restarted daemon answers with the tile it already rendered, and
//! never with one that no longer matches the effect.

use crate::common::{FakeAdapter, FakeEngine};

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use canvas_daemon::api;
use canvas_daemon::state::App;
use canvas_proto::props::PropertySchema;
use canvas_proto::traits::{Canvas, Effect, Inputs};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tower::ServiceExt as _;

const TOKEN: &str = "test-token";

/// Paints one colour, taken from the effect file's first line, so an edited file draws a
/// different tile.
struct Paint {
    id: String,
    level: f32,
}

impl Effect for Paint {
    fn schema(&self) -> PropertySchema {
        PropertySchema {
            id: self.id.clone(),
            name: self.id.clone(),
            description: String::new(),
            needs: Default::default(),
            properties: Vec::new(),
            presets: Vec::new(),
            thumbnail: None,
        }
    }
    fn init(&mut self, _props: &canvas_proto::props::Props) {}
    fn update(&mut self, _dt: f32, canvas: &mut Canvas, _inputs: &Inputs) {
        for pixel in canvas.pixels.iter_mut() {
            *pixel = [self.level, 0.0, 0.0];
        }
    }
}

/// A daemon's user directory with an effects folder, removed when dropped.
struct Home(PathBuf);

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Home {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!("canvas-rgb-tiles-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(path.join("effects")).expect("the effects folder");
        Home(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn effect(&self, level: u8) {
        std::fs::write(self.path().join("effects/paint.html"), format!("{level}\n<canvas></canvas>"))
            .expect("the effect file is written");
    }

    fn tiles(&self) -> Vec<PathBuf> {
        std::fs::read_dir(self.path().join("thumbnails"))
            .map(|entries| entries.flatten().map(|e| e.path()).collect())
            .unwrap_or_default()
    }
}

/// One daemon start over `home`, and the count of effects it has built since the folder scan.
/// `fails` makes every build after the scan fail.
fn start(home: &Home, fails: bool) -> (axum::Router, Arc<AtomicUsize>) {
    let builds = Arc::new(AtomicUsize::new(0));
    let scanned = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let builder: canvas_daemon::user_effects::Builder = {
        let builds = builds.clone();
        let scanned = scanned.clone();
        Arc::new(move |id: &str, source: &str| {
            builds.fetch_add(1, Ordering::SeqCst);
            if fails && scanned.load(Ordering::SeqCst) {
                return Err("the effect could not be built".to_string());
            }
            let level = source.lines().next().and_then(|l| l.parse::<u8>().ok()).unwrap_or(0);
            Ok(Box::new(Paint { id: id.to_string(), level: f32::from(level) / 255.0 }) as Box<dyn Effect>)
        })
    };
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut app = App::new(
        canvas_daemon::storage::Store::at(home.path()),
        Arc::new(FakeEngine::default()),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    );
    app.user_effects = Arc::new(canvas_daemon::user_effects::UserEffects::new(builder));
    app.user_effects.rescan(&home.path().join("effects"));
    scanned.store(true, Ordering::SeqCst);
    builds.store(0, Ordering::SeqCst);
    (api::router(Arc::new(app)), builds)
}

async fn tile(router: &axum::Router, id: &str) -> (StatusCode, Vec<u8>) {
    let request = Request::builder()
        .uri(format!("/api/v1/effects/{id}/thumbnail"))
        .header(header::HOST, "127.0.0.1:9430")
        .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
        .body(Body::empty())
        .expect("a request");
    let response = router.clone().oneshot(request).await.expect("the router answers");
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 1 << 20).await.expect("a body");
    (status, body.to_vec())
}

/// The red of the first pixel of the first frame.
fn red(body: &[u8]) -> u8 {
    body[6]
}

#[tokio::test]
async fn a_restarted_daemon_answers_without_rendering_again() {
    let home = Home::new();
    home.effect(200);
    let (first, builds) = start(&home, false);
    let (status, rendered) = tile(&first, "html:paint").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(builds.load(Ordering::SeqCst), 1);

    let (second, builds) = start(&home, false);
    let (status, kept) = tile(&second, "html:paint").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(builds.load(Ordering::SeqCst), 0, "the restarted daemon rendered the tile again");
    assert_eq!(kept, rendered);
}

#[tokio::test]
async fn an_edited_effect_never_shows_its_old_picture() {
    let home = Home::new();
    home.effect(200);
    let (first, _) = start(&home, false);
    assert_eq!(red(&tile(&first, "html:paint").await.1), 200);

    home.effect(90);
    let (second, _) = start(&home, false);
    assert_eq!(red(&tile(&second, "html:paint").await.1), 90);
}

#[tokio::test]
async fn a_damaged_tile_file_is_rendered_again() {
    let home = Home::new();
    home.effect(200);
    let (first, _) = start(&home, false);
    let rendered = tile(&first, "html:paint").await.1;
    let file = home.tiles().pop().expect("one tile is kept");
    let whole = std::fs::read(&file).expect("the tile reads");
    let mut flipped = whole.clone();
    *flipped.last_mut().expect("a byte") ^= 0xff;

    for damaged in [Vec::new(), b"not a tile".to_vec(), whole[..whole.len() / 2].to_vec(), flipped] {
        std::fs::write(&file, &damaged).expect("the tile is damaged");
        let (router, builds) = start(&home, false);
        let (status, body) = tile(&router, "html:paint").await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body, rendered, "{} damaged bytes reached the person", damaged.len());
        assert_eq!(builds.load(Ordering::SeqCst), 1);
        assert_eq!(std::fs::read(&file).expect("the tile reads"), whole, "the file is mended");
    }
}

#[tokio::test]
async fn a_folder_that_cannot_be_written_still_gives_a_tile() {
    let home = Home::new();
    home.effect(200);
    // A file where the folder belongs: nothing can be read or written under it.
    std::fs::write(home.path().join("thumbnails"), b"in the way").expect("the file is written");
    let (router, _) = start(&home, false);
    let (status, body) = tile(&router, "html:paint").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(red(&body), 200);
}

#[tokio::test]
async fn a_failed_render_is_not_kept() {
    let home = Home::new();
    home.effect(200);
    let (first, _) = start(&home, true);
    assert_eq!(tile(&first, "html:paint").await.0, StatusCode::SERVICE_UNAVAILABLE);
    assert!(home.tiles().is_empty(), "a failed render was kept: {:?}", home.tiles());

    let (second, _) = start(&home, false);
    assert_eq!(tile(&second, "html:paint").await.0, StatusCode::OK);
}

/// An HTML effect that paints itself from `new Date()`, which reads the PC's clock and not the
/// effect's.
const CLOCK_EFFECT: &str = "<canvas id=c width=320 height=200></canvas><script>
const c = document.getElementById('c').getContext('2d');
function draw() {
  c.fillStyle = 'rgb(' + (new Date().getTime() % 256) + ',0,0)';
  c.fillRect(0, 0, 320, 200);
  requestAnimationFrame(draw);
}
requestAnimationFrame(draw);
</script>";

/// One daemon start over `home` with the real HTML engine.
fn start_real(home: &Home) -> axum::Router {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let app = App::new(
        canvas_daemon::storage::Store::at(home.path()),
        Arc::new(FakeEngine::default()),
        Box::new(FakeAdapter::default()),
        TOKEN.to_string(),
        "0.1.0-test".to_string(),
        tx,
    );
    app.user_effects.rescan(&home.path().join("effects"));
    api::router(Arc::new(app))
}

#[tokio::test]
async fn an_effect_that_reads_the_clock_is_rendered_again_after_a_restart() {
    let home = Home::new();
    std::fs::write(home.path().join("effects/clock.html"), CLOCK_EFFECT).expect("written");
    let (status, first) = tile(&start_real(&home), "html:clock").await;
    assert_eq!(status, StatusCode::OK);
    assert!(home.tiles().is_empty(), "a clock tile was kept: {:?}", home.tiles());
    let (status, second) = tile(&start_real(&home), "html:clock").await;
    assert_eq!(status, StatusCode::OK);
    assert_ne!(first, second, "the restarted daemon showed the clock of the earlier run");
}

#[tokio::test]
async fn an_ordinary_html_effect_is_kept() {
    let home = Home::new();
    let source = CLOCK_EFFECT.replace("new Date().getTime() % 256", "Date.now() % 256");
    std::fs::write(home.path().join("effects/plain.html"), source).expect("written");
    let (status, first) = tile(&start_real(&home), "html:plain").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(home.tiles().len(), 1, "the tile is kept");
    assert_eq!(tile(&start_real(&home), "html:plain").await.1, first);
}

/// The engine itself: with nothing kept, two runs of that effect draw different pictures.
#[tokio::test]
async fn the_engine_gives_new_date_the_time_of_day() {
    let mut tiles = Vec::new();
    for _ in 0..2 {
        let home = Home::new();
        std::fs::write(home.path().join("effects/clock.html"), CLOCK_EFFECT).expect("written");
        tiles.push(tile(&start_real(&home), "html:clock").await.1);
    }
    assert_ne!(tiles[0], tiles[1]);
}

/// A stack's layers are held to a time limit while they draw, so its picture can depend on how
/// busy the PC was: it is never kept.
#[tokio::test]
async fn a_stack_tile_is_not_kept() {
    let home = Home::new();
    std::fs::write(
        home.path().join("stacks.json"),
        r#"{"schema_version":1,"stacks":[{"id":"stack:two","layers":[{"id":"a","effect":"solid"}]}]}"#,
    )
    .expect("the stacks file is written");
    let (router, _) = start(&home, false);
    assert_eq!(tile(&router, "stack:two").await.0, StatusCode::OK);
    assert!(home.tiles().is_empty(), "a stack tile was kept: {:?}", home.tiles());
}
