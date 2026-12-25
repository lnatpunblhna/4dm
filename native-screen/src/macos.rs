//! ScreenCaptureKit capture for the existing JPEG compatibility stream.
//! Keep the display filter on the capture thread for the lifetime of a share.
use screencapturekit::{
    screenshot_manager::{CGImageExt, SCScreenshotManager},
    shareable_content::SCShareableContent,
    stream::{configuration::SCStreamConfiguration, content_filter::SCContentFilter},
};

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGMainDisplayID() -> u32;
}

pub struct Screen {
    filter: SCContentFilter,
    config: SCStreamConfiguration,
    rgba: Vec<u8>,
}
impl Screen {
    pub fn main() -> Option<Self> {
        // CoreGraphics returns the ID of the primary display without taking ownership.
        let id = unsafe { CGMainDisplayID() };
        let display = SCShareableContent::get()
            .ok()?
            .displays()
            .into_iter()
            .find(|d| d.display_id() == id)?;
        let filter = SCContentFilter::create()
            .with_display(&display)
            .with_excluding_windows(&[])
            .build()
            .ok()?;
        let (w, h) = (display.width(), display.height());
        let scale = (1280. / w as f64).min(720. / h as f64).min(1.);
        let width = (w as f64 * scale) as u32;
        let height = (h as f64 * scale) as u32;
        if width == 0 || height == 0 {
            return None;
        }
        let config = SCStreamConfiguration::new()
            .with_width(width)
            .with_height(height);
        Some(Self {
            filter,
            config,
            rgba: vec![0; (width * height * 4) as usize],
        })
    }
    pub fn frame(&mut self) -> Option<Vec<u8>> {
        let image = SCScreenshotManager::capture_image(&self.filter, &self.config).ok()?;
        if image.rgba_data_into(&mut self.rgba).ok()? != self.rgba.len() {
            return None;
        }
        let mut rgb = Vec::with_capacity(self.rgba.len() / 4 * 3);
        for pixel in self.rgba.chunks_exact(4) {
            rgb.extend_from_slice(&pixel[..3]);
        }
        let mut jpeg = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 74)
            .encode(
                &rgb,
                self.config.width(),
                self.config.height(),
                image::ExtendedColorType::Rgb8,
            )
            .ok()?;
        Some(jpeg)
    }
}
