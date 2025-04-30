// src/math/pixel_mapper.rs

/// Constants for consistent UI layout
pub const PRICE_PANEL_HEIGHT: f64 = 491.0;
pub const INDICATOR_PANEL_HEIGHT: f64 = 98.0;

/// A struct that holds the mapping parameters for a given panel.
/// It maps data values to vertical pixel coordinates.
pub struct PixelMapper {
    pub min_value: f64,
    pub max_value: f64,
    pub panel_height: f64,
}

impl PixelMapper {
    /// Create a new instance of PixelMapper.
    pub fn new(min_value: f64, max_value: f64, panel_height: f64) -> Self {
        Self {
            min_value,
            max_value,
            panel_height,
        }
    }

    /// Maps a data value to a pixel Y coordinate.
    /// Higher data values are mapped closer to the top of the panel (0).
    pub fn map_value_to_y(&self, value: f64) -> f64 {
        // Handle flat range: return midpoint
        if (self.max_value - self.min_value).abs() < std::f64::EPSILON {
            return self.panel_height / 2.0;
        }
        // Clamp value to [min_value, max_value]
        let clamped = if value < self.min_value {
            self.min_value
        } else if value > self.max_value {
            self.max_value
        } else {
            value
        };
        // Normalize to 0.0..1.0
        let normalized = (clamped - self.min_value) / (self.max_value - self.min_value);
        // Invert and scale to panel height
        self.panel_height * (1.0 - normalized)
    }
}

/// A group of pixel mappers, one for each panel (price, tape, oi, premium).
pub struct PixelMappers {
    pub price: Option<PixelMapper>,
    pub open_interest: Option<PixelMapper>,
    pub tape_speed: Option<PixelMapper>,
    pub premium: Option<PixelMapper>,
}

impl PixelMappers {
    /// Construct new pixel mappers from explicit ranges per panel.
    pub fn new(
        price_min: f64,
        price_max: f64,
        oi_min: f64,
        oi_max: f64,
        ts_min: f64,
        ts_max: f64,
        premium_min: f64,
        premium_max: f64,
    ) -> Self {
        Self {
            price: Some(PixelMapper::new(price_min, price_max, PRICE_PANEL_HEIGHT)),
            open_interest: Some(PixelMapper::new(oi_min, oi_max, INDICATOR_PANEL_HEIGHT)),
            tape_speed: Some(PixelMapper::new(ts_min, ts_max, INDICATOR_PANEL_HEIGHT)),
            premium: Some(PixelMapper::new(
                premium_min,
                premium_max,
                INDICATOR_PANEL_HEIGHT,
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pixel_mapper() {
        let mapper = PixelMapper::new(0.0, 100.0, 200.0);
        assert_eq!(mapper.map_value_to_y(0.0), 200.0); // bottom
        assert_eq!(mapper.map_value_to_y(100.0), 0.0); // top
        assert_eq!(mapper.map_value_to_y(50.0), 100.0); // center
    }

    #[test]
    fn test_pixel_mapper_flat_range() {
        let mapper = PixelMapper::new(50.0, 50.0, 200.0);
        assert_eq!(mapper.map_value_to_y(50.0), 100.0); // flat center
    }

    #[test]
    fn test_pixel_mapper_clamp_below() {
        let mapper = PixelMapper::new(10.0, 20.0, 100.0);
        assert_eq!(mapper.map_value_to_y(5.0), mapper.map_value_to_y(10.0));
    }

    #[test]
    fn test_pixel_mapper_clamp_above() {
        let mapper = PixelMapper::new(10.0, 20.0, 100.0);
        assert_eq!(mapper.map_value_to_y(25.0), mapper.map_value_to_y(20.0));
    }

    #[test]
    fn test_pixel_mappers_new() {
        let mappers = PixelMappers::new(10.0, 110.0, 20.0, 80.0, 5.0, 15.0, 0.9, 1.1);
        assert!(mappers.price.is_some());
        assert!(mappers.open_interest.is_some());
        assert!(mappers.tape_speed.is_some());
        assert!(mappers.premium.is_some());
    }
}
