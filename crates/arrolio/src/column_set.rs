//! A multi-column frame splitting a region's width into N equal
//! columns, mirroring Ruby `Arrolio::ColumnSet`.

#[derive(Debug, Clone, PartialEq)]
pub struct ColumnSet {
    pub column_count: u32,
    pub gap: f64,
    pub total_width: f64,
    pub total_height: f64,
}

impl ColumnSet {
    pub fn new(column_count: u32, gap: f64, total_width: f64, total_height: f64) -> Self {
        Self {
            column_count,
            gap,
            total_width,
            total_height,
        }
    }

    /// Width of a single column: `(total - gaps) / count`.
    pub fn column_width(&self) -> f64 {
        if self.column_count <= 1 {
            return self.total_width;
        }
        (self.total_width - self.gap * f64::from(self.column_count - 1))
            / f64::from(self.column_count)
    }

    pub fn column_x(&self, index: u32) -> f64 {
        if self.column_count <= 1 {
            return 0.0;
        }
        f64::from(index) * (self.column_width() + self.gap)
    }

    pub fn each_column(&self) -> Vec<(f64, f64)> {
        (0..self.column_count)
            .map(|index| (self.column_x(index), self.column_width()))
            .collect()
    }

    pub fn single_column(&self) -> bool {
        self.column_count <= 1
    }
}
