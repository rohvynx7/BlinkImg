//! Zoom and pan arithmetic. Everything is in physical pixels.

const MAX_ZOOM: f32 = 32.0;

#[derive(Clone, Copy, Default)]
pub struct View {
    /// `None` keeps the image fitted to the window.
    zoom: Option<f32>,
    /// Offset of the image centre from the window centre.
    pan: (f32, f32),
}

pub type Size = (f32, f32);

fn fit_scale(image: Size, window: Size) -> f32 {
    (window.0 / image.0).min(window.1 / image.1).min(1.0)
}

impl View {
    pub fn scale(&self, image: Size, window: Size) -> f32 {
        self.zoom.unwrap_or_else(|| fit_scale(image, window))
    }

    pub fn is_fitted(&self) -> bool {
        self.zoom.is_none()
    }

    /// Left, top, width and height of the image on screen.
    pub fn rect(&self, image: Size, window: Size) -> (f32, f32, f32, f32) {
        let s = self.scale(image, window);
        let (w, h) = (image.0 * s, image.1 * s);
        let (px, py) = self.clamped(self.pan, (w, h), window);
        (
            ((window.0 - w) / 2.0 + px).round(),
            ((window.1 - h) / 2.0 + py).round(),
            w,
            h,
        )
    }

    fn clamped(&self, pan: (f32, f32), shown: Size, window: Size) -> (f32, f32) {
        let x = ((shown.0 - window.0) / 2.0).max(0.0);
        let y = ((shown.1 - window.1) / 2.0).max(0.0);
        (pan.0.clamp(-x, x), pan.1.clamp(-y, y))
    }

    /// Zooms so that the point under `cursor` stays put.
    pub fn zoom_to(&mut self, scale: f32, cursor: (f32, f32), image: Size, window: Size) {
        let old = self.scale(image, window);
        let new = scale.clamp(fit_scale(image, window).min(0.1), MAX_ZOOM);
        let cx = cursor.0 - window.0 / 2.0;
        let cy = cursor.1 - window.1 / 2.0;
        let k = new / old;
        let pan = (cx - (cx - self.pan.0) * k, cy - (cy - self.pan.1) * k);
        self.zoom = Some(new);
        self.pan = self.clamped(pan, (image.0 * new, image.1 * new), window);
    }

    pub fn drag(&mut self, dx: f32, dy: f32, image: Size, window: Size) {
        let s = self.scale(image, window);
        let pan = (self.pan.0 + dx, self.pan.1 + dy);
        self.pan = self.clamped(pan, (image.0 * s, image.1 * s), window);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOW: Size = (1000.0, 800.0);

    #[test]
    fn fits_large_images_and_leaves_small_ones() {
        let v = View::default();
        assert_eq!(
            v.rect((4000.0, 2000.0), WINDOW),
            (0.0, 150.0, 1000.0, 500.0)
        );
        assert_eq!(v.rect((100.0, 100.0), WINDOW), (450.0, 350.0, 100.0, 100.0));
    }

    #[test]
    fn zoom_keeps_the_point_under_the_cursor() {
        let image = (4000.0, 3200.0);
        let mut v = View::default();
        let cursor = (750.0, 600.0);
        v.zoom_to(0.5, cursor, image, WINDOW);
        let (x, y, w, h) = v.rect(image, WINDOW);
        assert_eq!((cursor.0 - x) / w, 0.75);
        assert_eq!((cursor.1 - y) / h, 0.75);
    }

    #[test]
    fn dragging_stops_at_the_edges() {
        let image = (2000.0, 1600.0);
        let mut v = View::default();
        v.zoom_to(1.0, (500.0, 400.0), image, WINDOW);
        v.drag(9999.0, 9999.0, image, WINDOW);
        let (x, y, ..) = v.rect(image, WINDOW);
        assert_eq!((x, y), (0.0, 0.0));
    }
}
