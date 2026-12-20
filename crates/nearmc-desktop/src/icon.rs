//! The window's icon and the application id the desktop matches it by.

/// The id of the `.desktop` file, the `AppStream` data and Flatpak
/// (`io.github.clusk.nearmc.desktop`); Wayland and X11 windows carry it.
pub const APP_ID: &str = "io.github.clusk.nearmc";

/// The icon in the title bar and the taskbar (Windows, X11; Wayland and
/// macOS take it from the `.desktop` file and the `.app`).
const PNG: &[u8] = include_bytes!("../../../packaging/icons/nearmc-64.png");

/// The icon as RGBA pixels with its width and height.
#[must_use]
pub fn rgba() -> Option<(Vec<u8>, u32, u32)> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(PNG));
    decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().ok()?;
    let mut pixels = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut pixels).ok()?;
    pixels.truncate(info.buffer_size());
    (info.color_type == png::ColorType::Rgba).then_some((pixels, info.width, info.height))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_icon_decodes() {
        let (pixels, width, height) = super::rgba().unwrap();
        assert_eq!((width, height), (64, 64));
        assert_eq!(pixels.len(), 64 * 64 * 4);
    }
}
