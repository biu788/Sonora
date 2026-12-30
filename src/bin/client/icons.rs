use gpui::*;
use std::{borrow::Cow, cell::RefCell, collections::HashMap};

#[derive(IntoElement)]
pub(super) struct Logo(pub u16);

impl RenderOnce for Logo {
    fn render(self, w: &mut Window, _: &mut App) -> impl IntoElement {
        let size = self.0;
        let pixels = (size as f32 * w.scale_factor()).round() as u32;
        let key = format!("client/{pixels}");
        img(ImageSource::Resource(Resource::Embedded(key.into())))
            .size(px(size as f32))
            .flex_shrink_0()
    }
}

pub(super) struct Icons;
impl AssetSource for Icons {
    fn list(&self, _: &str) -> Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
    fn load(&self, name: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if name == "avatar-mask" {
            return Ok(Some(Cow::Borrowed(br#"<svg xmlns="http://www.w3.org/2000/svg" width="244" height="244" viewBox="0 0 244 244"><path fill-rule="evenodd" d="M0 0H244V244H0Z M0 122a122 122 0 1 0 244 0a122 122 0 1 0-244 0Z"/></svg>"#)));
        }
        if let Some(pixels) = name.strip_prefix("client/") {
            return Ok(sonora::windows_icon::logo_png(pixels.parse()?).map(Cow::Borrowed));
        }
        let d = match name {
            "sun" => {
                "M16 12a4 4 0 1 1-8 0 4 4 0 0 1 8 0ZM12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.5 1.5m11 11L19 19M5 19l1.5-1.5m11-11L19 5"
            }
            "moon" => "M20.5 14A9 9 0 0 1 10 3.5a9 9 0 1 0 10.5 10.5Z",
            "minimize" => "M4 12h16",
            "maximize" => "M5 5h14v14H5Z",
            "restore" => "M8 8h12v12H8ZM4 16V4h12",
            "grip" => "M9 5h.2M15 5h.2M9 12h.2M15 12h.2M9 19h.2M15 19h.2",
            "info" => "M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0ZM12 11v5M12 7.5v.25",
            "server" => {
                "M5 4h14q2 0 2 2v2q0 2-2 2H5q-2 0-2-2V6q0-2 2-2ZM5 14h14q2 0 2 2v2q0 2-2 2H5q-2 0-2-2v-2q0-2 2-2ZM7 7h.1M7 17h.1"
            }
            "mic" => "M9 5a3 3 0 0 1 6 0v7a3 3 0 0 1-6 0ZM5 11a7 7 0 0 0 14 0M12 18v4M9 22h6",
            "mute" => {
                "M9 5a3 3 0 0 1 6 0v6M9 9v3a3 3 0 0 0 5 2M5 11a7 7 0 0 0 11 6M19 11l-.4 2M12 18v4M9 22h6M2 2l20 20"
            }
            "phones" => "M3 15v-3a9 9 0 0 1 18 0v3M3 14h5v7H5q-2 0-2-2ZM21 14h-5v7h3q2 0 2-2Z",
            "blocked" => "M22 12a10 10 0 1 1-20 0 10 10 0 1 1 20 0ZM5 5l14 14",
            "deaf" => {
                "M3 15v-3q0-3 2-5M9 3.5A9 9 0 0 1 21 12v4M3 14h5v7H5q-2 0-2-2ZM16 16v5h3M2 2l20 20"
            }

            "gear" => {
                "M4 7h6m4 0h6M4 17h10m4 0h2M12 5a2 2 0 1 0 0 4 2 2 0 1 0 0-4M16 15a2 2 0 1 0 0 4 2 2 0 1 0 0-4"
            }
            "logout" => "M10 4H5a2 2 0 0 0-2 2v12a2 2 0 0 0 2 2h5M10 12h11m-4-4 4 4-4 4",
            "go" => "M4 12h16m-6-6 6 6-6 6",
            "room" => "M3 9h4l5-5v16l-5-5H3ZM16 8q4 4 0 8M19 5q7 7 0 14",
            "user" => "M8 8a4 4 0 1 0 8 0 4 4 0 1 0-8 0M4 21a8 7 0 0 1 16 0",
            "people" => {
                "M7 8a3 3 0 1 0 6 0 3 3 0 1 0-6 0M3 19a7 5 0 0 1 14 0M16 5q5 3 0 6M18 14q3 1 3 5"
            }
            "chat" => "M5.5 3.5h12q3 0 3 3v8q0 3-3 3H8.5l-5 3V6.5q0-3 2-3ZM7.5 8.5h9M7.5 12.5h6",
            "send" => "M3 4l18 8-18 8 3-8ZM6 12h15",
            "signal" => "M4 19v-2M9 19v-6M14 19V9M19 19V5",
            "bookmark" => "M6 3h12q1 0 1 1v17l-7-4-7 4V4q0-1 1-1Z",
            "up" => "M6 15l6-6 6 6",
            "down" => "M6 9l6 6 6-6",
            "right" => "M9 6l6 6-6 6",
            "plus" => "M12 5v14M5 12h14",
            "minus" => "M5 12h14",
            "close" => "M6 6l12 12M6 18 18 6",
            "star" => "M12 3.4l2.8 5.6 6.2 1-4.5 4.4 1 6.2-5.5-3-5.5 3 1-6.2L3 10l6.2-1Z",
            "lock" => "M5 10h14v11H5ZM8 10V7a4 4 0 1 1 8 0v3M12 14v3",
            "edit" => "M4 20l4-1L20 7l-3-3L5 16ZM14 7l3 3",
            "copy" => "M9 9h12v12H9ZM15 6V3H3v12h3",
            "trash" => "M3 6h18M9 6V3h6v3M5 6l1 15h12l1-15M10 10v7M14 10v7",
            "check" => "M4 12l5 5L20 6",
            _ => return Ok(None),
        };
        let stroke = match name {
            "grip" => 3.,
            "minimize" | "maximize" | "restore" => 1.55,
            _ => 1.8,
        };
        Ok(Some(format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24"><path d="{d}" fill="none" stroke="black" stroke-width="{stroke}" stroke-linecap="round" stroke-linejoin="round"/></svg>"#).into_bytes().into()))
    }
}
// Toolbar layout uses the drawn width (including strokes), not the viewBox.
// Assets are immutable, so parse each icon once on the UI thread.
pub(super) fn visible_width_ratio(name: &'static str) -> f32 {
    thread_local! {
        static WIDTHS: RefCell<HashMap<&'static str, f32>> = RefCell::default();
    }
    WIDTHS.with_borrow_mut(|widths| {
        *widths.entry(name).or_insert_with(|| {
            let Some(svg) = Icons.load(name).ok().flatten() else {
                return 1.;
            };
            let Ok(tree) = resvg::usvg::Tree::from_data(&svg, &Default::default()) else {
                return 1.;
            };
            tree.root().abs_stroke_bounding_box().width() / tree.size().width()
        })
    })
}
pub(super) fn icon(name: &'static str, size: f32, color: u32) -> impl IntoElement {
    svg()
        .path(name)
        .size(px(size))
        .flex_shrink_0()
        .text_color(rgb(super::view::tone(color)))
}

#[cfg(test)]
mod tests {
    use super::Icons;
    use gpui::AssetSource;

    #[test]
    fn toolbar_and_member_icons_match_their_visible_bounds() {
        for name in [
            "server", "logout", "mic", "mute", "phones", "deaf", "star", "bookmark", "gear",
            "chat", "go", "edit", "blocked",
        ] {
            let svg = Icons.load(name).unwrap().unwrap();
            let tree = resvg::usvg::Tree::from_data(&svg, &Default::default()).unwrap();
            let bounds = tree.root().abs_stroke_bounding_box();
            let ratio = super::visible_width_ratio(name);
            assert!(ratio > 0. && ratio <= 1., "{name} {ratio}");
            assert!(
                (bounds.left() + bounds.right() - tree.size().width()).abs() < 0.2,
                "{name} {bounds:?}"
            );
            assert!(
                (bounds.top() + bounds.bottom() - tree.size().height()).abs() < 0.2,
                "{name} {bounds:?}"
            );
        }
    }

    #[test]
    fn logo_resources_match_every_source_png() {
        let ico = std::fs::read("assets/client.ico").unwrap();
        let count = u16::from_le_bytes([ico[4], ico[5]]) as usize;
        assert!(count > 0);
        for entry in ico[6..6 + count * 16].as_chunks::<16>().0 {
            let size = if entry[0] == 0 {
                256
            } else {
                u32::from(entry[0])
            };
            let len = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
            let start = u32::from_le_bytes(entry[12..16].try_into().unwrap()) as usize;
            let png = Icons.load(&format!("client/{size}")).unwrap().unwrap();
            assert!(
                png.as_ref() == &ico[start..start + len],
                "different PNG at {size}px"
            );
        }
        for (requested, expected) in [(12, 16), (25, 24), (47, 48), (300, 256)] {
            let png = Icons.load(&format!("client/{requested}")).unwrap().unwrap();
            assert_eq!(
                u32::from_be_bytes(png[16..20].try_into().unwrap()),
                expected
            );
        }
    }

    #[test]
    fn logos_match_display_pixels() {
        for size in [24, 48] {
            for scale in [100u32, 125, 150, 175, 200] {
                let pixels = size * scale / 100;
                let key = format!("client/{pixels}");
                let png = Icons.load(&key).unwrap().unwrap();
                assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
                assert_eq!(&png[16..20], &pixels.to_be_bytes(), "{key}");
                assert_eq!(&png[20..24], &pixels.to_be_bytes(), "{key}");
            }
        }
    }

    #[test]
    fn server_symbol_is_a_themeable_svg() {
        let symbol = Icons.load("server").unwrap().unwrap();
        assert!(symbol.starts_with(b"<svg"));
        assert!(Icons.load("server/48").unwrap().is_none());
    }
}
