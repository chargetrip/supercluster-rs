//! # Range module
//!
//! This module contains the range of the data for the `Cartesian` coordinate system.

#[cfg(feature = "serde")]
use serde::{Deserialize, Serialize};

/// The range of the incoming data for the `Cartesian` coordinate system.
/// Applicable for non-geospatial data (i.e. microscopy, etc.).
///
/// Each axis starts at its minimum, and both axes are scaled by the same factor, the width or the
/// height of the range, whichever is larger, so the data keeps its proportions and fills the tile
/// of zoom level 0 along its longer axis. The minimum Y is at the top of a tile, as the first row
/// of pixels is in an image.
#[derive(Clone, Copy, Debug, PartialEq)]
#[cfg_attr(feature = "serde", derive(Deserialize, Serialize))]
#[cfg_attr(feature = "serde", serde(deny_unknown_fields))]
#[non_exhaustive]
pub struct DataRange {
    /// The minimum X value.
    pub min_x: f64,

    /// The minimum Y value.
    pub min_y: f64,

    /// The maximum X value.
    pub max_x: f64,

    /// The maximum Y value.
    pub max_y: f64,
}

impl DataRange {
    /// Create a data range from the bounds of the data. Building the options checks it.
    ///
    /// # Examples
    ///
    /// ```
    /// use supercluster::{CoordinateSystem, DataRange, Options};
    ///
    /// // A microscope image of 2048 by 1024 pixels
    /// let range = DataRange::new(0.0, 0.0, 2048.0, 1024.0);
    /// let options = Options::builder()
    ///     .coordinate_system(CoordinateSystem::Cartesian { range })
    ///     .build()?;
    /// # Ok::<(), supercluster::Error>(())
    /// ```
    #[must_use]
    pub fn new(min_x: f64, min_y: f64, max_x: f64, max_y: f64) -> Self {
        DataRange {
            min_x,
            min_y,
            max_x,
            max_y,
        }
    }

    /// Normalize coordinates to the range `[0, 1]`, from the minimum of each axis.
    /// The formula is `(v - min) / scale`.
    pub(crate) fn normalize(&self, [x, y]: [f64; 2]) -> [f64; 2] {
        let scale = self.scale();

        [(x - self.min_x) / scale, (y - self.min_y) / scale]
    }

    /// Denormalize a position from the range `[0, 1]` to coordinates.
    /// The formula is `v * scale + min`.
    pub(crate) fn denormalize(&self, [x, y]: [f64; 2]) -> [f64; 2] {
        let scale = self.scale();

        [x * scale + self.min_x, y * scale + self.min_y]
    }

    /// Check whether the range can normalize coordinates: its bounds are finite, no maximum is below
    /// its minimum, and the scale is above 0 and finite. Finite bounds far apart, such as -1e308 and
    /// 1e308, have a scale too wide for an `f64`.
    pub(crate) fn is_valid(&self) -> bool {
        let scale = self.scale();

        [self.min_x, self.min_y, self.max_x, self.max_y]
            .iter()
            .all(|value| value.is_finite())
            && self.max_x >= self.min_x
            && self.max_y >= self.min_y
            && scale > 0.0
            && scale.is_finite()
    }

    /// Get the width or the height of the range, whichever is larger, which normalizes to 1 on
    /// both axes.
    fn scale(&self) -> f64 {
        f64::max(self.max_x - self.min_x, self.max_y - self.min_y)
    }
}

impl Default for DataRange {
    /// Create the range from 0 to 1 on both axes.
    fn default() -> Self {
        DataRange::new(0.0, 0.0, 1.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_data_range_default() {
        let data_range = DataRange::default();

        assert_eq!(data_range.min_x, 0.0);
        assert_eq!(data_range.min_y, 0.0);
        assert_eq!(data_range.max_x, 1.0);
        assert_eq!(data_range.max_y, 1.0);
    }

    #[test]
    fn test_data_range() {
        // 110 wide and 70 high, so both axes scale by 110
        let data_range = DataRange::new(-10.0, -20.0, 100.0, 50.0);

        assert_eq!(data_range.normalize([-10.0, -20.0]), [0.0, 0.0]);
        assert_eq!(data_range.normalize([45.0, 35.0]), [0.5, 0.5]);
        assert_eq!(data_range.normalize([100.0, 90.0]), [1.0, 1.0]);

        assert_eq!(data_range.denormalize([0.0, 0.0]), [-10.0, -20.0]);
        assert_eq!(data_range.denormalize([0.5, 0.5]), [45.0, 35.0]);
        assert_eq!(data_range.denormalize([1.0, 1.0]), [100.0, 90.0]);
    }

    #[test]
    fn test_data_range_with_axes_far_apart() {
        // Each axis starts at its own minimum, so data far from the origin on one axis still fills
        // the range along its longer axis
        let data_range = DataRange::new(0.0, 500.0, 100.0, 600.0);

        assert_eq!(data_range.normalize([0.0, 500.0]), [0.0, 0.0]);
        assert_eq!(data_range.normalize([100.0, 600.0]), [1.0, 1.0]);
    }

    #[test]
    fn test_is_valid() {
        assert!(DataRange::default().is_valid());

        // A single line of points still has a scale
        assert!(DataRange::new(0.0, 5.0, 10.0, 5.0).is_valid());

        assert!(!DataRange::new(5.0, 5.0, 5.0, 5.0).is_valid());
        assert!(!DataRange::new(10.0, 0.0, 0.0, 10.0).is_valid());
        assert!(!DataRange::new(0.0, 0.0, f64::INFINITY, 10.0).is_valid());
        assert!(!DataRange::new(f64::NAN, 0.0, 10.0, 10.0).is_valid());
        assert!(!DataRange::new(-1e308, -1e308, 1e308, 1e308).is_valid());
    }
}
