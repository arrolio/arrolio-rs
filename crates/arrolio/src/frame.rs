//! Paged layout frame mirroring Ruby `Arrolio::Frame`.
//!
//! A frame tracks how much vertical space on a page region has been
//! consumed so flowables can tell when the region is full and where the
//! next cursor sits.

/// A rectangular page region with a consumed-height cursor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub consumed: f64,
}

impl Frame {
    /// Builds a frame with nothing consumed yet.
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
            consumed: 0.0,
        }
    }

    /// Builds a frame with an explicit consumed height.
    pub fn with_consumed(mut self, consumed: f64) -> Self {
        self.consumed = consumed;
        self
    }

    /// Height still available in the frame.
    pub fn remaining_height(&self) -> f64 {
        self.height - self.consumed
    }

    /// Whether the frame is full (`remaining_height <= 0.5`, matching Ruby
    /// `Frame#full?`).
    pub fn is_full(&self) -> bool {
        self.remaining_height() <= 0.5
    }

    /// Consumes `h` points of height when `h` is positive (zero, negative
    /// and NaN values are ignored, matching Ruby `Float#positive?`).
    pub fn consume(&mut self, h: f64) -> &mut Self {
        if h > 0.0 {
            self.consumed += h;
        }
        self
    }

    /// Y coordinate of the cursor below the consumed space.
    pub fn cursor_y(&self) -> f64 {
        self.y + self.height - self.consumed
    }

    /// A copy of this frame with `consumed` reset to zero.
    pub fn clone_empty(&self) -> Self {
        Self::new(self.x, self.y, self.width, self.height)
    }
}
