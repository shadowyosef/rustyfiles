//! QR code of the share address, drawn as the app's own image.

use std::sync::Arc;

use gpui_kit::*;

/// The QR code of `url`, black on white, or None if the text is too long for one.
pub fn image(url: &str) -> Option<Arc<RenderImage>> {
    let code = qrcode::QrCode::new(url.as_bytes()).ok()?;
    let picture = code
        .render::<image::Rgba<u8>>()
        .min_dimensions(240, 240)
        .quiet_zone(true)
        .dark_color(image::Rgba([0, 0, 0, 255]))
        .light_color(image::Rgba([255, 255, 255, 255]))
        .build();
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(picture)])))
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_url_makes_a_code() {
        assert!(super::image("http://192.168.1.5:8080/").is_some());
    }
}
