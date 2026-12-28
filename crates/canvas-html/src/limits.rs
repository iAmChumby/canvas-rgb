//! What one effect may hold and ask for, in one place.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

/// The most memory one effect may hold in Rust beside its pixel and clip budgets: its canvases,
/// their paths and saved states, and the colors of its gradients. The script's own heap has its
/// own limit, which does not see these.
pub const MAX_HELD_BYTES: usize = 64 * 1024 * 1024;

/// What one canvas costs before anything is drawn on it.
pub const CANVAS_BYTES: usize = 8 * 1024;

/// The most one path segment costs.
pub const SEGMENT_BYTES: usize = 32;

/// The farthest from the canvas, in device pixels, a shape, a shadow or an image may be placed
/// and still be painted. The rasterizer walks every row from a shape's top, so a farther one
/// takes seconds, and its arithmetic breaks down past about a billion.
pub const MAX_REACH: f32 = 1e6;

/// Whether a number from the script is a place or a size the rasterizer may be given.
pub fn in_reach(value: f32) -> bool {
    value.abs() <= MAX_REACH
}

#[derive(Debug, Default)]
struct Inner {
    bytes: AtomicUsize,
    broken: AtomicBool,
}

/// The shared count of what one effect holds.
#[derive(Debug, Clone, Default)]
pub struct Held(Arc<Inner>);

impl Held {
    pub fn add(&self, bytes: usize) {
        self.0.bytes.fetch_add(bytes, Ordering::Relaxed);
    }

    pub fn sub(&self, bytes: usize) {
        self.0.bytes.fetch_sub(bytes, Ordering::Relaxed);
    }

    pub fn used(&self) -> usize {
        self.0.bytes.load(Ordering::Relaxed)
    }

    /// Whether `bytes` more stay within [`MAX_HELD_BYTES`].
    pub fn has_room(&self, bytes: usize) -> bool {
        self.used().saturating_add(bytes) <= MAX_HELD_BYTES
    }

    /// Records that a panic left a canvas unusable.
    pub fn set_broken(&self) {
        self.0.broken.store(true, Ordering::Relaxed);
    }

    pub fn broken(&self) -> bool {
        self.0.broken.load(Ordering::Relaxed)
    }
}
