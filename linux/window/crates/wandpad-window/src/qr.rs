//! Vector QR geometry for the Pair page.
//!
//! The core's offer URI is encoded with `qrcode` at medium error correction and
//! drawn as rectangles in a `GtkDrawingArea`, not as an image. The geometry
//! helper is pure Rust so the module matrix, quiet zone and device-pixel
//! layout are testable without a display.

/// The standard's quiet zone, in modules, on every side.
pub const QUIET_ZONE: usize = 4;

/// The square the Pair page asks for, in logical pixels.
pub const TARGET_SIZE: i32 = 240;

/// One encoded symbol: a square matrix of dark/light modules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrSymbol {
    /// The matrix width and height in modules, without the quiet zone.
    pub modules: usize,
    /// Row-major dark flags, `modules * modules` long.
    pub dark: Vec<bool>,
}

impl QrSymbol {
    /// The matrix plus the quiet zone on both sides.
    pub fn total_modules(&self) -> usize {
        self.modules + 2 * QUIET_ZONE
    }
}

/// Encode `text` into a module matrix, or `None` when it does not fit.
pub fn encode(text: &str) -> Option<QrSymbol> {
    let code = qrcode::QrCode::new(text.as_bytes()).ok()?;
    let modules = code.width();
    let dark = code
        .to_colors()
        .into_iter()
        .map(|color| color == qrcode::Color::Dark)
        .collect();
    Some(QrSymbol { modules, dark })
}

/// Where one symbol's modules go inside a drawing area.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct QrLayout {
    /// One module's edge in device pixels; always a whole number.
    pub module: f64,
    /// The whole symbol including the quiet zone, in device pixels.
    pub side: f64,
    pub origin_x: f64,
    pub origin_y: f64,
}

impl QrLayout {
    pub fn is_empty(&self) -> bool {
        self.side <= 0.0
    }
}

/// Fit `total_modules` inside a logical area at a device scale factor.
///
/// All arithmetic happens in device pixels so every module edge lands on the
/// device grid and stays crisp at 125%, 150% and 200% scaling. The symbol is
/// centred on the shorter side; a tiny area still gets one device pixel per
/// module rather than drawing nothing.
pub fn layout(
    logical_width: i32,
    logical_height: i32,
    scale_factor: i32,
    total_modules: usize,
) -> QrLayout {
    let scale = f64::from(scale_factor.max(1));
    let width = f64::from(logical_width.max(0)) * scale;
    let height = f64::from(logical_height.max(0)) * scale;
    if width <= 0.0 || height <= 0.0 {
        return QrLayout {
            module: 0.0,
            side: 0.0,
            origin_x: 0.0,
            origin_y: 0.0,
        };
    }
    let total = total_modules.max(1) as f64;
    let module = (width.min(height) / total).floor().max(1.0);
    let side = module * total;
    QrLayout {
        module,
        side,
        origin_x: ((width - side) / 2.0).max(0.0),
        origin_y: ((height - side) / 2.0).max(0.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OFFER: &str =
        "wandpad://pair?host=192.168.1.10&port=17321&fp=AABB&token=0123456789abcdef&name=wandpad";

    #[test]
    fn the_offer_encodes_to_a_square_matrix_with_a_quiet_zone() {
        let symbol = encode(OFFER).expect("the offer fits in one symbol");
        assert!(symbol.modules >= 21, "a real symbol, not a placeholder");
        assert_eq!(symbol.dark.len(), symbol.modules * symbol.modules);
        assert!(symbol.dark.iter().any(|dark| *dark));
        assert_eq!(
            symbol.total_modules(),
            symbol.modules + 2 * QUIET_ZONE,
            "the quiet zone is included at every scale"
        );
    }

    #[test]
    fn the_layout_uses_whole_device_pixel_modules_and_centres_the_symbol() {
        let symbol = encode(OFFER).expect("encoded");
        let total = symbol.total_modules();
        let layout = layout(240, 240, 1, total);

        assert_eq!(layout.module, layout.module.floor(), "whole device pixels");
        assert!(layout.module >= 1.0);
        assert!((layout.side - layout.module * total as f64).abs() < f64::EPSILON);
        assert!(layout.side <= 240.0);
        assert!((layout.origin_x * 2.0 + layout.side - 240.0).abs() < 0.000_001);
        assert!((layout.origin_y * 2.0 + layout.side - 240.0).abs() < 0.000_001);
    }

    #[test]
    fn the_layout_scales_with_the_device_factor_and_larger_window_sizes() {
        let symbol = encode(OFFER).expect("encoded");
        let total = symbol.total_modules();
        for (width, factor) in [(240, 1), (240, 2), (300, 1), (360, 2), (480, 2)] {
            let layout = layout(width, width, factor, total);
            assert_eq!(layout.module, layout.module.floor(), "{width} at {factor}x");
            assert!(layout.module >= 1.0, "{width} at {factor}x");
            assert!(
                layout.side <= width as f64 * factor as f64,
                "{width} at {factor}x must fit its area"
            );
        }

        let single = layout(TARGET_SIZE, TARGET_SIZE, 1, total);
        let double = layout(TARGET_SIZE, TARGET_SIZE, 2, total);
        assert!(
            double.module >= single.module * 2.0,
            "a HiDPI surface gets more device pixels per module"
        );
    }

    #[test]
    fn a_tiny_area_still_gets_one_device_pixel_per_module() {
        let layout = layout(8, 10, 1, 33);
        assert_eq!(layout.module, 1.0);
        assert_eq!(layout.side, 33.0);
        assert_eq!(layout.origin_x, 0.0);
        assert_eq!(layout.origin_y, 0.0);
    }

    #[test]
    fn an_empty_area_draws_nothing_instead_of_panicking() {
        assert!(layout(0, 0, 1, 33).is_empty());
        assert!(layout(-10, -10, 2, 33).is_empty());
    }
}
