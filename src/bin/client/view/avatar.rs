use super::*;
use crate::avatars::media::{FRAME, Picture, Source, TREE_TEXTURE};

impl Client {
    pub(super) fn picture(&self, pic: &Picture, side: f32, round: bool) -> Div {
        let image = pic.image.clone();
        let tree = pic.tree.clone();
        let index = pic.index(self.avatars.elapsed, self.avatars.tick);
        let radius = px(if round { side / 2. } else { side / 4. });
        div()
            .size(px(side))
            .flex_shrink_0()
            .rounded(radius)
            .bg(rgb(SURFACE))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, w, _| {
                        let image = if side <= TREE_SERVER
                            && side * w.scale_factor() <= TREE_TEXTURE as f32
                        {
                            tree.unwrap_or(image)
                        } else {
                            image
                        };
                        let _ = w.paint_image(bounds, Corners::all(radius), image, index, false);
                    },
                )
                .size_full(),
            )
    }

    pub(super) fn bookmark_avatar(&self, b: &Bookmark, color: u32) -> Div {
        if let Some(pic) = b.avatar.as_ref().and_then(|h| self.avatars.images.get(h)) {
            self.picture(pic, 34., false)
        } else {
            tile("server", 34., SURFACE, color)
        }
    }

    pub(super) fn avatar_image(&self, user: Option<&User>, side: f32) -> Div {
        let hash = match user {
            Some(u) => &u.avatar,
            None => &self.world.avatar,
        };
        if let Some(pic) = hash.as_ref().and_then(|h| self.avatars.images.get(h)) {
            return self.picture(pic, side, user.is_some());
        }
        let Some(user) = user else {
            return tile("server", side, SEL, BLUE);
        };
        const COLORS: [u32; 8] = [
            0x465dc4, 0x9462bd, 0xb85178, 0x187c85, 0x2874af, 0x477b52, 0xa05c3c, 0x7b5bbe,
        ];
        let seed = user
            .identity
            .bytes()
            .fold(0usize, |h, c| h.wrapping_mul(31).wrapping_add(c as usize));
        let initial = user
            .name
            .chars()
            .next()
            .unwrap_or('?')
            .to_uppercase()
            .to_string();
        row()
            .size(px(side))
            .flex_shrink_0()
            .justify_center()
            .rounded_full()
            .bg(gpui::rgb(COLORS[seed % COLORS.len()]))
            .child(
                aligned_label(initial, (side * 0.51).round(), 0xffffff)
                    .font_weight(FontWeight::SEMIBOLD)
                    .h_full(),
            )
    }

    pub(super) fn avatar_link(id: Id, picture: Div, cx: &Ctx) -> Stateful<Div> {
        picture
            .id(("avatar", id as usize))
            .cursor_pointer()
            .on_click(cx.listener(move |t, _, w, c| {
                c.stop_propagation();
                t.open(Panel::Avatar(id), w, c);
                c.notify();
            }))
    }

    fn crop_area(&self, source: &Source, round: bool, cx: &Ctx) -> Stateful<Div> {
        let crop = self.avatars.editor.crop;
        let preview = source.preview.image.clone();
        let index = source
            .preview
            .index(self.avatars.elapsed, self.avatars.tick);
        let ratio = FRAME / crop.side(source.size);
        let dimensions = size(
            px(source.size.0 as f32 * ratio),
            px(source.size.1 as f32 * ratio),
        );
        div()
            .id("avatar-crop")
            .relative()
            .size(px(FRAME))
            .flex_shrink_0()
            .overflow_hidden()
            .bg(rgb(BASE))
            .cursor_move()
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, w, cx| {
                        let center = bounds.center();
                        let origin = point(
                            center.x - dimensions.width * crop.x,
                            center.y - dimensions.height * crop.y,
                        );
                        let _ = w.paint_image(
                            Bounds::new(origin, dimensions),
                            Corners::all(px(0.)),
                            preview,
                            index,
                            false,
                        );
                        if round {
                            let _ = w.paint_svg(
                                bounds,
                                "avatar-mask".into(),
                                Default::default(),
                                rgb(SIDE).into(),
                                cx,
                            );
                        }
                    },
                )
                .size_full(),
            )
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .border_1()
                    .border_color(rgb(BLUE))
                    .when(round, Styled::rounded_full),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|t, e: &MouseDownEvent, _, c| {
                    t.avatars.editor.drag = Some(e.position);
                    c.stop_propagation();
                }),
            )
            .on_mouse_move(cx.listener(|t, e: &MouseMoveEvent, _, c| {
                if e.pressed_button != Some(MouseButton::Left) {
                    t.avatars.editor.drag = None;
                    return;
                }
                if let Some(last) = t.avatars.editor.drag {
                    t.avatars.editor.drag = Some(e.position);
                    let d = e.position - last;
                    t.avatars.adjust(1., d.x.into(), d.y.into());
                    c.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|t, _, _, _| t.avatars.editor.drag = None),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|t, _, _, _| t.avatars.editor.drag = None),
            )
            .on_scroll_wheel(cx.listener(|t, e: &ScrollWheelEvent, _, c| {
                let delta = f32::from(e.delta.pixel_delta(px(32.)).y);
                t.avatars
                    .adjust(1.12f32.powf((delta / 32.).clamp(-5., 5.)), 0., 0.);
                c.stop_propagation();
                c.notify();
            }))
    }

    pub(super) fn avatar_editor(&self, id: Id, cx: &Ctx) -> Div {
        let editor = &self.avatars.editor;
        let mine = id == self.id;
        let edit = mine || (id == 0 && self.is_admin());
        let removable = (mine || self.is_admin()) && self.world.avatar(id).is_some();
        let user = self.world.user(id);
        let name = user.map_or(&self.world.name, |u| &u.name).clone();
        let mut body = col().items_center().gap_3();
        if let Some(source) = &editor.source {
            body = body
                .child(self.crop_area(source, id != 0, cx))
                .child(label(tr("拖动调整位置，滚轮缩放"), 12., DIM))
                .child(
                    row()
                        .gap_2()
                        .child(button(cx, "crop-out", "minus", "", SECOND, |t, _, _| {
                            t.avatars.adjust(1. / 1.2, 0., 0.)
                        }))
                        .child(
                            aligned_label(format!("{:.0}%", editor.crop.zoom * 100.), 13., FG)
                                .w(px(64.))
                                .justify_center(),
                        )
                        .child(button(cx, "crop-in", "plus", "", SECOND, |t, _, _| {
                            t.avatars.adjust(1.2, 0., 0.)
                        }))
                        .child(button(
                            cx,
                            "crop-reset",
                            "",
                            tr("重置"),
                            SECOND,
                            |t, _, _| t.avatars.editor.crop = Default::default(),
                        )),
                );
        } else {
            body = body
                .child(self.avatar_image(user, 168.))
                .child(aligned_title(name, 16.).max_w(px(295.)));
        }
        if !self.validation.is_empty() {
            body = body.child(label(i18n::message(&self.validation), 12., RED));
        }
        if editor.busy {
            return body.child(label(tr("正在处理头像…"), 13., BLUE));
        }
        if editor.source.is_some() {
            return body.child(
                row()
                    .gap_2()
                    .child(button(
                        cx,
                        "pick-again",
                        "",
                        tr("重新选择"),
                        SECOND,
                        |t, _, c| t.choose_avatar(c),
                    ))
                    .child(button(
                        cx,
                        "save-avatar",
                        "check",
                        tr("保存头像"),
                        ACCENT,
                        move |t, _, c| t.save_avatar(id, c),
                    )),
            );
        }
        if editor.deleting {
            return body.child(label(tr("确定删除这个头像？"), 14., FG)).child(
                row()
                    .gap_2()
                    .child(button(
                        cx,
                        "keep-avatar",
                        "",
                        tr("取消"),
                        SECOND,
                        |t, _, _| t.avatars.editor.deleting = false,
                    ))
                    .child(button(
                        cx,
                        "confirm-avatar-delete",
                        "trash",
                        tr("删除"),
                        RED,
                        move |t, _, c| t.save_avatar(id, c),
                    )),
            );
        }
        body.when(edit, |s| {
            s.child(label(
                tr("PNG · JPG · WebP · GIF   /   最大 5 MB"),
                12.,
                DIM,
            ))
        })
        .when(edit || removable, |s| {
            s.child(
                row()
                    .gap_2()
                    .when(removable, |r| {
                        r.child(button(
                            cx,
                            "remove-avatar",
                            "trash",
                            tr("删除头像"),
                            RED,
                            |t, _, _| {
                                t.validation.clear();
                                t.avatars.editor.deleting = true;
                            },
                        ))
                    })
                    .when(edit, |r| {
                        r.child(button(
                            cx,
                            "pick-avatar",
                            "edit",
                            if removable {
                                tr("更换头像")
                            } else {
                                tr("上传头像")
                            },
                            ACCENT,
                            |t, _, c| t.choose_avatar(c),
                        ))
                    }),
            )
        })
    }
}
