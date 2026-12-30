mod avatar;
mod layout;

use super::*;
use super::{
    audio::Mode,
    icons::{Logo, icon},
};
use crate::avatars::media::{TREE_MEMBER, TREE_SERVER};
use gpui::{div, prelude::FluentBuilder};
use gpui_component::{
    input::Input,
    resizable::{h_resizable, resizable_panel, v_resizable},
    slider::Slider,
};
use layout::{
    ACTION_ICON, ButtonContent, ButtonLayout, TOOLBAR_WIDTH, aligned_label, icon_label, tree_label,
};

const BASE: u32 = 0x10141d;
const SIDE: u32 = 0x161c28;
const HEADER: u32 = 0x1b2231;
const LINE: u32 = 0x293245;
const SURFACE: u32 = 0x222c3e;
const SEL: u32 = 0x28375c;
const FG: u32 = 0xf1f5ff;
const SECOND: u32 = 0xb3bfd4;
const DIM: u32 = 0x8998b1;
const BLUE: u32 = 0x91afff;
const ACCENT: u32 = 0x506eea;
const MINT: u32 = 0x57d8b0;
const RED: u32 = 0xff8997;
const GOLD: u32 = 0xe9bb73;
const COMPACT_WIDTH: f32 = 720.;
const TITLE_HEIGHT: f32 = 40.;
const TITLE_LOGO: u16 = 24;

pub(super) fn visible_details(width: Pixels, panel: Option<Panel>, selected: Pick) -> Option<Pick> {
    (width >= px(COMPACT_WIDTH) || panel == Some(Panel::Details)).then_some(selected)
}

pub(super) fn watched_member(
    width: Pixels,
    panel: Option<Panel>,
    selected: Pick,
    me: Id,
) -> Option<Id> {
    match visible_details(width, panel, selected) {
        Some(Pick::Person(id)) if id != me => Some(id),
        _ => None,
    }
}

pub(super) fn connection_changed(
    details: Option<Pick>,
    me: Id,
    elapsed_changed: bool,
    old: Option<sonora::Network>,
    new: Option<sonora::Network>,
) -> bool {
    match details {
        Some(Pick::Person(id)) if id != me => {
            old.filter(|n| n.id == id) != new.filter(|n| n.id == id)
        }
        // The server uptime clock also uses the one-second connection tick.
        Some(Pick::Server | Pick::None | Pick::Person(_)) => elapsed_changed,
        Some(Pick::Room(_)) | None => false,
    }
}

// GPUI renders all views of this single-window client on the UI thread.
thread_local! {static LIGHT:std::cell::Cell<bool>=const{std::cell::Cell::new(false)};}
pub(super) fn apply_theme(light: bool, w: &mut Window, cx: &mut App) {
    LIGHT.set(light);
    Theme::change(
        if light {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        },
        Some(w),
        cx,
    );
    let t = Theme::global_mut(cx);
    t.font_family = "Microsoft YaHei UI".into();
    t.background = gpui::rgb(if light { 0xffffff } else { 0x181f2d }).into();
    t.input = gpui::rgb(if light { 0xcbd5e5 } else { 0x35415a }).into();
    t.ring = gpui::rgb(0x6686ed).into();
    t.muted_foreground = gpui::rgb(if light { 0x6c798d } else { 0x8796af }).into();
}
pub(super) fn tone(color: u32) -> u32 {
    if !LIGHT.get() {
        return color;
    }
    match color {
        BASE => 0xffffff,
        SIDE => 0xf5f7fc,
        HEADER => 0xf0f4fb,
        LINE => 0xd9e1ef,
        SURFACE => 0xe4ebf7,
        SEL => 0xdce7ff,
        FG => 0x152237,
        SECOND => 0x324661,
        DIM => 0x5b6c86,
        BLUE => 0x305ecc,
        MINT => 0x00795b,
        RED => 0xb92742,
        GOLD => 0x945300,
        0x402634 => 0xffe6ec,
        0x623241 => 0xffd3dd,
        0x32405a => 0xd3e1f8,
        0x25314a => 0xe3eafa,
        0x362930 => 0xfff2df,
        _ => color,
    }
}
fn rgb(c: u32) -> Rgba {
    gpui::rgb(tone(c))
}
fn row() -> Div {
    div().flex().flex_row().items_center()
}
fn col() -> Div {
    div().flex().flex_col()
}
fn spacer() -> Div {
    div().flex_1()
}
fn label(s: impl Into<SharedString>, size: f32, c: u32) -> Div {
    div().text_size(px(size)).text_color(rgb(c)).child(s.into())
}
fn title(s: impl Into<SharedString>, size: f32) -> Div {
    label(s, size, FG).font_weight(FontWeight::SEMIBOLD)
}

fn aligned_title(text: impl Into<SharedString>, size: f32) -> Div {
    aligned_label(text, size, FG).font_weight(FontWeight::SEMIBOLD)
}
fn name_tooltip(text: SharedString) -> impl Fn(&mut Window, &mut App) -> AnyView {
    move |w, cx| gpui_component::tooltip::Tooltip::new(text.clone()).build(w, cx)
}
fn icon_row(glyph: &'static str, color: u32, caption: Div) -> Div {
    row()
        .gap_2()
        .min_w_0()
        .child(icon(glyph, 16., color))
        .child(caption)
}
fn brand(size: u16, font: f32) -> Div {
    let height = px(size as f32);
    row()
        .h(height)
        .gap(px((size as f32 * 0.3).round()))
        .child(Logo(size))
        .child(aligned_title("Sonora", font).h(height))
}
fn voice_modes() -> [(Mode, &'static str); 3] {
    [
        (Mode::Push, tr("按键说话")),
        (Mode::Auto, tr("语音激活")),
        (Mode::Open, tr("持续发言")),
    ]
}
fn quality_colors(quality: sonora::Quality) -> (u32, u32) {
    let delay = match quality.ms {
        Some(0..=50) => MINT,
        Some(51..=100) => GOLD,
        Some(_) => RED,
        None => DIM,
    };
    let loss = match quality.loss_tenths {
        Some(0..=9) => MINT,
        Some(10..=29) => GOLD,
        Some(_) => RED,
        None => DIM,
    };
    (delay, loss)
}

fn quality_text(quality: sonora::Quality) -> (String, String) {
    let delay = quality
        .ms
        .map_or_else(|| "—".into(), |ms| format!("{ms} ms"));
    let loss = quality
        .loss_tenths
        .map_or_else(|| "—".into(), |n| format!("{}.{}%", n / 10, n % 10));
    (delay, format!("{} {loss}", tr("丢包")))
}

fn network_label(quality: sonora::Quality, signal_gap: Option<Rems>) -> Div {
    let (delay, loss) = quality_text(quality);
    let (delay_color, loss_color) = quality_colors(quality);
    let size = if signal_gap.is_some() { 12. } else { 14. };
    let latency = match signal_gap {
        Some(gap) => icon_label(
            "signal",
            px(15.),
            delay_color,
            gap,
            delay,
            size,
            delay_color,
        ),
        None => aligned_label(delay, size, delay_color),
    };
    row()
        .min_w_0()
        .child(latency)
        .child(aligned_label("   ·   ", size, SECOND))
        .child(aligned_label(loss, size, loss_color))
}
fn format_uptime(secs: u64) -> String {
    let clock = format!(
        "{:02}:{:02}:{:02}",
        secs / 3600 % 24,
        secs / 60 % 60,
        secs % 60
    );
    if secs >= 86400 {
        format!("{} {} {clock}", secs / 86400, tr("天"))
    } else {
        clock
    }
}
fn voice_wave(talking: bool, size: f32, heights: &[f32; 5]) -> Div {
    if talking {
        return row()
            .size(px(size))
            .flex_shrink_0()
            .justify_center()
            .gap(px(size * 0.075))
            .children(heights.iter().map(|&amplitude| {
                div()
                    .w(px(size * 0.125))
                    .h(px(size * amplitude))
                    .rounded_full()
                    .bg(rgb(MINT))
            }));
    }
    row().size(px(size)).flex_shrink_0()
}
fn dot(c: u32) -> Div {
    div().size(px(7.)).flex_shrink_0().rounded_full().bg(rgb(c))
}
fn tile(img: &'static str, size: f32, bg: u32, fg: u32) -> Div {
    // Symmetric, integral insets keep the glyph centered in its background.
    let inset = (size * 0.2).round();
    row()
        .size(px(size))
        .flex_shrink_0()
        .rounded(px(size * 0.25))
        .justify_center()
        .bg(rgb(bg))
        .child(icon(img, size - 2. * inset, fg))
}
fn pill(s: impl Into<SharedString>, color: u32) -> Div {
    label(s, 12., color)
        .bg(rgba((tone(color) << 8) | 28))
        .rounded(px(5.))
        .px_2()
        .py(px(3.))
        .flex_shrink_0()
}
fn action_button(
    cx: &Ctx,
    id: impl Into<ElementId>,
    mut content: ButtonContent,
    action: impl Fn(&mut Client, &mut Window, &mut Ctx) + 'static,
) -> Stateful<Div> {
    let color = content.color;
    let primary = color == ACCENT;
    if primary {
        content.color = 0xffffff;
    }
    let frame = row()
        .id(id)
        .h(px(34.))
        .text_color(rgb(content.color))
        .rounded(px(7.))
        .justify_center()
        .flex_shrink_0()
        .bg(rgb(if primary {
            ACCENT
        } else if color == RED {
            0x402634
        } else {
            SURFACE
        }))
        .hover(move |s| {
            s.bg(rgb(if primary {
                0x627ff7
            } else if color == RED {
                0x623241
            } else {
                0x32405a
            }))
        })
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, w, cx| {
            action(this, w, cx);
            cx.notify()
        }));
    let frame = match content.mode {
        ButtonLayout::Fit => frame.px(px(11.)),
        ButtonLayout::Fixed => frame.w(px(if i18n::english() { 104. } else { TOOLBAR_WIDTH })),
        ButtonLayout::Stacked => frame.flex_1().h(px(46.)),
    };
    frame.child(content)
}

fn button(
    cx: &Ctx,
    id: impl Into<ElementId>,
    img: &'static str,
    text: impl Into<SharedString>,
    color: u32,
    action: impl Fn(&mut Client, &mut Window, &mut Ctx) + 'static,
) -> Stateful<Div> {
    action_button(cx, id, ButtonContent::new(img, text, color), action)
}

fn toolbar_button(
    compact: bool,
    cx: &Ctx,
    id: &'static str,
    content: ButtonContent,
    action: impl Fn(&mut Client, &mut Window, &mut Ctx) + 'static,
) -> Stateful<Div> {
    action_button(cx, id, content.toolbar(compact), action)
}
fn field(name: &'static str, input: &Field, index: isize) -> Div {
    col()
        .gap(px(7.))
        .child(label(name, 13., SECOND))
        .child(Input::new(input).h(px(37.)).tab_index(index))
}
fn info_row(name: &'static str) -> Div {
    row().gap_4().child(
        label(name, 13., DIM)
            .w(px(if i18n::english() { 104. } else { 76. }))
            .flex_shrink_0(),
    )
}
fn info(name: &'static str, value: impl Into<SharedString>) -> Div {
    info_row(name).child(label(value, 14., SECOND).flex_1().truncate())
}
fn divider() -> Div {
    div().w_full().h(px(1.)).bg(rgb(LINE)).flex_shrink_0()
}
fn with_description(body: Div, text: &str) -> Div {
    body.when(!text.trim().is_empty(), |s| {
        s.child(label(text.to_owned(), 14., SECOND).min_w_0())
    })
    .child(divider())
}
#[derive(Clone)]
struct DragUser(Id, SharedString);
#[derive(Clone)]
struct DragRoom {
    id: Id,
    parent: Option<Id>,
    name: SharedString,
}
impl Render for DragRoom {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        icon_row(
            "room",
            BLUE,
            aligned_label(self.name.clone(), 13., FG).max_w(px(180.)),
        )
        .bg(rgb(SEL))
        .border_1()
        .border_color(rgb(BLUE))
        .shadow_md()
        .px_3()
        .h(px(32.))
        .rounded_md()
    }
}
impl Render for DragUser {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        label(self.1.clone(), 14., 0xffffff)
            .bg(rgb(ACCENT))
            .px_3()
            .py_2()
            .rounded_md()
    }
}
// Keep the server's ordering within each parent, including the waiting area.
#[derive(Default)]
pub(super) struct TreeIndex {
    // Keep positions only. Names, avatars and status come from the live state.
    rooms: HashMap<Option<Id>, Vec<usize>>,
    members: HashMap<Id, Vec<usize>>,
    blocked: HashSet<Id>,
    pub(super) current: Id,
    pub(super) admin: bool,
}
impl TreeIndex {
    pub(super) fn affected_by(state: &State, change: &Change) -> bool {
        match change {
            Change::Joined(_)
            | Change::Left(_)
            | Change::Moved { .. }
            | Change::RoomDeleted(_)
            | Change::RoomReordered { .. } => true,
            Change::RoomSaved(room) => state
                .room(room.id)
                .is_none_or(|old| old.parent != room.parent),
            Change::Avatar { .. }
            | Change::Address { .. }
            | Change::Server { .. }
            | Change::Renamed { .. }
            | Change::Status { .. } => false,
        }
    }

    pub(super) fn set_blocked(&mut self, id: Id, blocked: bool) {
        if blocked {
            self.blocked.insert(id);
        } else {
            self.blocked.remove(&id);
        }
    }

    fn new(state: &State, id: Id) -> Self {
        let mut tree = Self::default();
        for (index, room) in state.rooms.iter().enumerate() {
            tree.rooms.entry(room.parent).or_default().push(index);
        }
        for (index, user) in state.users.iter().enumerate() {
            tree.members.entry(user.room).or_default().push(index);
            if user.id == id {
                tree.current = user.room;
                tree.admin = user.admin;
            }
        }
        tree
    }
}

impl Client {
    fn checkbox(
        cx: &Ctx,
        id: impl Into<ElementId>,
        caption: &'static str,
        checked: bool,
        action: impl Fn(&mut Client) + 'static,
    ) -> Stateful<Div> {
        row()
            .id(id)
            .gap_2()
            .cursor_pointer()
            .py_1()
            .child(
                row()
                    .size(px(17.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(rgb(if checked { ACCENT } else { DIM }))
                    .justify_center()
                    .when(checked, |s| {
                        s.bg(rgb(ACCENT)).child(icon("check", 14., 0xffffff))
                    }),
            )
            .child(label(caption, 13., SECOND))
            .on_click(cx.listener(move |t, _, _, c| {
                action(t);
                c.stop_propagation();
                c.notify()
            }))
    }
    fn auto_check(&self, address: String, id: usize, cx: &Ctx) -> Stateful<Div> {
        Self::checkbox(
            cx,
            ("auto", id),
            tr("启动时自动加入"),
            self.prefs.auto_connect.as_ref() == Some(&address),
            move |t| t.toggle_auto(address.clone()),
        )
    }
    fn set_light(&mut self, light: bool, w: &mut Window, cx: &mut Ctx) {
        if self.prefs.light != light {
            self.prefs.light = light;
            apply_theme(light, w, cx);
            self.refresh_messages(cx);
            self.persist();
            cx.notify();
        }
    }
    fn title_bar(&self, w: &Window, cx: &Ctx) -> Div {
        let control = |name, action: fn(&Window)| {
            row()
                .id(name)
                .w(px(40.))
                .h(px(29.))
                .justify_center()
                .rounded(px(7.))
                .on_click(move |_, w, _| action(w))
                .hover(move |s| s.bg(rgb(if name == "close" { 0x402634 } else { 0x32405a })))
                .child(icon(name, 16., SECOND))
        };
        row()
            .h(px(TITLE_HEIGHT))
            .flex_shrink_0()
            .bg(rgb(HEADER))
            .pr(px(6.))
            .gap(px(2.))
            .child(
                row()
                    .id("title-drag")
                    .relative()
                    .h_full()
                    .flex_1()
                    .pl(px((TITLE_HEIGHT - TITLE_LOGO as f32) / 2.))
                    .child(brand(TITLE_LOGO, 15.))
                    .child(
                        canvas(
                            |bounds, w, _| native::set_caption(bounds, w.scale_factor()),
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0()
                        .size_full(),
                    ),
            )
            .child(
                row()
                    .id("theme-switch")
                    .size(px(29.))
                    .justify_center()
                    .rounded(px(7.))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(0x32405a)))
                    .child(if self.prefs.light {
                        icon("moon", 17., BLUE)
                    } else {
                        icon("sun", 17., GOLD)
                    })
                    .on_click(cx.listener(|t, _, w, cx| {
                        t.set_light(!t.prefs.light, w, cx);
                    })),
            )
            .child(div().mx(px(6.)).w(px(1.)).h(px(14.)).bg(rgb(LINE)))
            .child(control("minimize", Window::minimize_window))
            .child(control(
                if w.is_maximized() {
                    "restore"
                } else {
                    "maximize"
                },
                native::toggle_maximize,
            ))
            .child(control("close", native::close))
    }
    fn toolbar(&self, compact: bool, cx: &Ctx) -> Div {
        let muted = self.prefs.muted;
        let deaf = self.prefs.deaf;
        let linked = self.link.is_some();
        let connect = ButtonContent::new("server", tr("连接"), BLUE).active_if(
            linked,
            "logout",
            if self.id != 0 {
                tr("断开")
            } else {
                tr("取消")
            },
            RED,
        );

        row()
            .h(px(if compact { 58. } else { 52. }))
            .pb(px(6.))
            .flex_shrink_0()
            .px(px(if compact { 10. } else { 20. }))
            .gap(px(if compact { 6. } else { 9. }))
            .bg(rgb(HEADER))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(toolbar_button(
                compact,
                cx,
                if linked { "disconnect" } else { "connect" },
                connect,
                |this, w, cx| {
                    if this.link.is_some() {
                        this.disconnect("已断开连接".into(), w, cx);
                    } else {
                        this.connect(cx);
                    }
                },
            ))
            .child(toolbar_button(
                compact,
                cx,
                "mute",
                ButtonContent::new("mic", tr("闭麦"), SECOND).active_if(
                    muted,
                    "mute",
                    tr("已闭麦"),
                    RED,
                ),
                |this, _, _| {
                    this.prefs.muted = !this.prefs.muted;
                    this.sync_mute_status();
                    this.play_cue(if this.prefs.muted {
                        Cue::MicOff
                    } else {
                        Cue::MicOn
                    });
                },
            ))
            .child(toolbar_button(
                compact,
                cx,
                "deaf",
                ButtonContent::new("phones", tr("静音"), SECOND).active_if(
                    deaf,
                    "deaf",
                    tr("已静音"),
                    RED,
                ),
                |this, _, _| {
                    this.prefs.deaf = !this.prefs.deaf;
                    this.sync_mute_status();
                    this.play_cue(if this.prefs.deaf {
                        Cue::Deaf
                    } else {
                        Cue::Undeaf
                    });
                },
            ))
            .when(self.id != 0, |s| {
                let saved = self
                    .prefs
                    .bookmarks
                    .iter()
                    .any(|b| b.address == self.prefs.address);
                s.child(toolbar_button(
                    compact,
                    cx,
                    "bookmark",
                    ButtonContent::new("star", tr("收藏"), SECOND).active_if(
                        saved,
                        "star",
                        tr("已收藏"),
                        GOLD,
                    ),
                    |this, _, _| this.bookmark(),
                ))
            })
            .child(toolbar_button(
                compact,
                cx,
                "bookmarks",
                ButtonContent::new("bookmark", tr("书签"), SECOND),
                |t, w, c| t.open(Panel::Bookmarks, w, c),
            ))
            .when(!compact, |s| s.child(spacer()))
            .child(toolbar_button(
                compact,
                cx,
                "settings",
                ButtonContent::new("gear", tr("设置"), SECOND),
                |t, w, c| t.open(Panel::Settings(SettingsTab::General), w, c),
            ))
    }
    fn footer(&self, compact: bool, cx: &Ctx) -> Div {
        let icon_gap = rems(if compact { 0.25 } else { 0.5 });
        let (status, c) = if self.id != 0 {
            (tr("已连接"), MINT)
        } else if self.link.is_some() {
            (tr("连接中"), GOLD)
        } else {
            (tr("未连接"), DIM)
        };
        row()
            .h(px(35.))
            .flex_shrink_0()
            .px_5()
            .gap_2()
            .when(compact, |s| s.px_2().gap_1())
            .border_t_1()
            .border_color(rgb(LINE))
            .bg(rgb(HEADER))
            .when(self.id != 0, |s| {
                let off = self.prefs.deaf || self.prefs.muted;
                let hint = if self.testing {
                    tr("本地麦克风测试").into()
                } else if self.room() == 0 {
                    format!("{}  ·  {}", self.prefs.sound.description(), tr("等候中"))
                } else {
                    self.prefs.sound.description()
                };
                s.child(
                    row()
                        .id("voice-mode")
                        .h(px(28.))
                        .px_2()
                        .gap_2()
                        .min_w_0()
                        .when(compact, |s| s.px_1().gap_1())
                        .rounded_md()
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(SURFACE)))
                        .child(icon_label(
                            if off { "mute" } else { "mic" },
                            px(15.),
                            if off {
                                RED
                            } else if self.speaking.contains_key(&self.id) {
                                MINT
                            } else {
                                DIM
                            },
                            icon_gap,
                            hint,
                            12.,
                            SECOND,
                        ))
                        .child(icon("down", 13., DIM))
                        .on_click(cx.listener(|t, _, w, c| t.open(Panel::Mode, w, c))),
                )
            })
            .child(spacer())
            .when(self.id != 0, |s| {
                s.child(network_label(self.local_quality, Some(icon_gap)).flex_shrink_0())
                    .child(
                        div()
                            .w(px(1.))
                            .h(px(14.))
                            .mx_2()
                            .when(compact, Styled::mx_1)
                            .bg(rgb(LINE)),
                    )
            })
            .child(dot(c))
            .child(aligned_label(status, 12., c).flex_shrink_0())
    }
    fn saved(&self, compact: bool, cx: &Ctx) -> Div {
        col()
            .bg(rgb(SIDE))
            .when(!compact, |s| s.w(relative(0.32)).border_r_1())
            .when(compact, |s| s.w_full().border_t_1())
            .flex_shrink_0()
            .border_color(rgb(LINE))
            .child(
                row()
                    .gap_2()
                    .px_6()
                    .pt_6()
                    .pb_3()
                    .min_h(px(60.))
                    .when(compact, |s| s.min_h(px(38.)).pt_3().pb_1().px_4())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(FG))
                    .child(icon("star", ACTION_ICON, BLUE))
                    .child(aligned_label(tr("服务器书签"), 15., FG)),
            )
            .child(
                col()
                    .id("saved")
                    .px_3()
                    .when(!compact, |s| s.flex_1().overflow_y_scroll())
                    .when(compact, Styled::pb_2)
                    .when(self.prefs.bookmarks.is_empty(), |s| {
                        s.child(label(tr("暂无书签"), 13., DIM).mx_3().mt_2())
                    })
                    .children(self.prefs.bookmarks.iter().enumerate().map(|(i, b)| {
                        let host = b.address.clone();
                        let name = SharedString::from(b.name.clone());
                        col()
                            .on_mouse_down(MouseButton::Right, cx.listener(move |t, e: &MouseDownEvent, w, cx| {
                                if t.link.is_none() {
                                    t.menu = Some((e.position, MenuTarget::Bookmark(i)));
                                    t.focus.focus(w);
                                    cx.notify();
                                }
                            }))
                            .flex_shrink_0()
                            .pb_2()
                            .mb_1()
                            .when(compact, |s| s.flex_row().items_center().gap_2().pb_1())
                            .border_b_1()
                            .border_color(rgb(LINE))
                            .child(
                                row()
                                    .id(("saved-server", i))
                                    .tooltip(name_tooltip(name.clone()))
                                    .cursor_pointer()
                                    .gap_3()
                                    .px_3()
                                    .py_3()
                                    .when(compact, |s| s.flex_1().min_w_0().p_1().gap_2())
                                    .rounded_md()
                                    .when(matches!(self.menu,Some((_,MenuTarget::Bookmark(j))) if j==i),|s|s.bg(rgb(SEL)))
                                    .hover(|s| s.bg(rgb(SURFACE)))
                                    .child(self.bookmark_avatar(b, BLUE))
                                    .child(aligned_title(name, 14.).flex_1())
                                    .child(icon("right", 15., DIM))
                                    .on_click(cx.listener(move |t, _, w, cx| {
                                        if t.link.is_none() {
                                            t.choose(host.clone(), w, cx);
                                            cx.notify()
                                        }
                                    })),
                            )
                            .child(self.auto_check(b.address.clone(), i, cx).when(!compact, |s| s.ml(px(58.))))
                    })),
            )
    }
    fn copy_unconfirmed(&self, cx: &Ctx) -> Stateful<Div> {
        button(
            cx,
            "copy-unconfirmed",
            "copy",
            format!(
                "{} ({})",
                tr("复制未确认消息"),
                self.outbox.unconfirmed.len()
            ),
            GOLD,
            |this, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(
                    this.outbox.unconfirmed.join("\n"),
                ));
                this.outbox.unconfirmed.clear();
            },
        )
        .h(px(28.))
    }
    fn login(&self, compact: bool, cx: &Ctx) -> Div {
        let busy = self.link.is_some();
        let password_error = self.message.contains("服务器密码错误");
        let address = net::address(&self.addr.read(cx).value());
        let stored = self.prefs.admin_keys.contains_key(&address);
        let entered = !self.advanced && !self.admin.read(cx).value().trim().is_empty();
        let form = col()
            .w_full()
            .max_w(px(420.))
            .gap(px(if compact { 12. } else { 18. }))
            .child(title(tr("连接到服务器"), if compact { 20. } else { 23. }).mb_1())
            .child(field(tr("服务器地址"), &self.addr, 1))
            .child(
                row()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(field(tr("昵称"), &self.nick, 2)),
                    )
                    .child(div().flex_1().min_w_0().child(field(
                        if self.prefs.password_blob(&address).is_some() {
                            tr("服务器密码（已保存）")
                        } else {
                            tr("服务器密码")
                        },
                        &self.password,
                        3,
                    ))),
            )
            .when(password_error, |s| {
                s.child(label(tr("服务器密码错误，请重新输入"), 13., RED))
            })
            .child(
                row()
                    .gap_2()
                    .child(
                        row()
                            .id("advanced")
                            .gap_1()
                            .cursor_pointer()
                            .child(icon(
                                if self.advanced { "down" } else { "right" },
                                14.,
                                BLUE,
                            ))
                            .child(label(tr("管理员连接"), 13., BLUE))
                            .on_click(cx.listener(|t, _, w, cx| {
                                t.advanced = !t.advanced;
                                if t.advanced {
                                    focus(&t.admin, w, cx)
                                }
                                cx.notify()
                            })),
                    )
                    .when(entered || stored, |s| {
                        s.child(pill(
                            if entered {
                                tr("已填写密钥")
                            } else {
                                tr("已记住密钥")
                            },
                            MINT,
                        ))
                    })
                    .when(stored, |s| {
                        s.child(spacer()).child(
                            button(
                                cx,
                                "forget",
                                "",
                                tr("忘记密钥"),
                                SECOND,
                                move |t, w, cx| {
                                    t.prefs.admin_keys.remove(&address);
                                    set(&t.admin, String::new(), w, cx);
                                    t.persist()
                                },
                            )
                            .h(px(27.)),
                        )
                    }),
            )
            .when(self.advanced, |s| {
                s.child(field(tr("管理密钥"), &self.admin, 4))
            })
            .when(!self.outbox.unconfirmed.is_empty(), |s| {
                s.child(self.copy_unconfirmed(cx))
            })
            .when(!self.message.is_empty() && !password_error, |s| {
                s.child(label(
                    i18n::message(&self.message),
                    13.,
                    if self.message.starts_with("已") {
                        DIM
                    } else {
                        RED
                    },
                ))
            })
            .child(
                button(
                    cx,
                    "start",
                    "",
                    if busy {
                        tr("取消连接")
                    } else {
                        tr("连接")
                    },
                    ACCENT,
                    |t, w, cx| {
                        if t.link.is_some() {
                            t.disconnect("已取消连接".into(), w, cx)
                        } else {
                            t.connect(cx)
                        }
                    },
                )
                .h(px(41.))
                .child(icon(if busy { "close" } else { "go" }, 17., 0xffffff)),
            );
        if compact {
            return col().flex_1().min_h_0().child(
                col()
                    .id("compact-login")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(col().items_center().p_5().flex_shrink_0().child(form))
                    .when(!self.prefs.bookmarks.is_empty(), |s| {
                        s.child(self.saved(true, cx))
                    }),
            );
        }
        div()
            .flex()
            .flex_row()
            .flex_1()
            .min_h_0()
            .child(self.saved(false, cx))
            .child(
                col()
                    .id("form")
                    .flex_1()
                    .items_center()
                    .overflow_y_scroll()
                    .py_6()
                    .px_6()
                    .child(spacer())
                    .child(form.flex_shrink_0())
                    .child(spacer()),
            )
    }
    fn detail_button(cx: &Ctx) -> Stateful<Div> {
        icon_row("info", BLUE, aligned_label(tr("信息"), 12., BLUE))
            .id("show-details")
            .h(px(26.))
            .px_2()
            .gap_1()
            .rounded_md()
            .flex_shrink_0()
            .cursor_pointer()
            .hover(|s| s.bg(rgb(SURFACE)))
            .on_click(cx.listener(|this, _, w, cx| {
                cx.stop_propagation();
                this.open(Panel::Details, w, cx);
                cx.notify();
            }))
    }
    fn toggle_collapsed(&mut self, id: Id) {
        if !self.collapsed.remove(&id) {
            self.collapsed.insert(id);
        }
    }
    fn tree_index(&self) -> &TreeIndex {
        self.tree_index.get_or_init(|| {
            let mut tree = TreeIndex::new(&self.world, self.id);
            if let Some(link) = &self.link {
                tree.blocked
                    .extend(link.playback.lock().unwrap().blocked_ids());
            }
            tree
        })
    }
    fn tree(&self, compact: bool, cx: &Ctx) -> Div {
        let root = self.selected == Pick::Server;
        let server_name = SharedString::from(self.world.name.clone());
        let tree = self.tree_index();
        let server_image = self
            .world
            .avatar
            .as_ref()
            .and_then(|h| self.avatars.images.get(h));
        let mut nodes = Vec::with_capacity(1 + self.world.rooms.len() + self.world.users.len());
        nodes.push(
            icon_row(
                "people",
                DIM,
                aligned_label(
                    tr("等候区"),
                    13.,
                    if tree.current == 0 { BLUE } else { SECOND },
                ),
            )
            .id("waiting")
            .pl(px(33.))
            .pr_3()
            .h(px(34.))
            .flex_shrink_0()
            .rounded_md()
            .cursor_pointer()
            .hover(|s| s.bg(rgb(SURFACE)))
            .on_click(cx.listener(|t, e: &ClickEvent, w, c| {
                c.stop_propagation();
                if e.click_count() == 2 {
                    t.selected = Pick::Server;
                    t.join(0, w, c);
                }
                c.notify()
            }))
            .into_any_element(),
        );
        self.member_nodes(tree, 0, 9., compact, &mut nodes, cx);
        self.nodes(tree, None, 0, compact, &mut nodes, cx);
        col()
            .size_full()
            .bg(rgb(SIDE))
            .border_r_1()
            .border_color(rgb(LINE))
            .flex_shrink_0()
            .child(
                col()
                    .id("tree")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.selected = Pick::None;
                        cx.notify();
                    }))
                    .w_full()
                    .min_w_0()
                    .gap(px(3.))
                    .px_2()
                    .pt_3()
                    .pb_3()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(
                        row()
                            .gap_2()
                            .min_w_0()
                            .when_some(server_image, |s, pic| {
                                s.pl(px((38. - TREE_SERVER) / 2.))
                                    .child(Self::avatar_link(
                                        0,
                                        self.picture(pic, TREE_SERVER, false),
                                        cx,
                                    ))
                                    .child(
                                        aligned_title(server_name.clone(), 14.).flex_1().h_full(),
                                    )
                            })
                            .when(server_image.is_none(), |s| {
                                s.pl_2().child(
                                    tree_label(
                                        "server",
                                        px(20.),
                                        BLUE,
                                        rems(0.5),
                                        server_name.clone(),
                                        FG,
                                    )
                                    .font_weight(FontWeight::SEMIBOLD),
                                )
                            })
                            .id("root")
                            .w_full()
                            .tooltip(name_tooltip(server_name))
                            .h(px(38.))
                            .flex_shrink_0()
                            .pr_3()
                            .cursor_pointer()
                            .rounded_md()
                            .when(root, |s| s.bg(rgb(SEL)))
                            .when(root && compact, |s| s.child(Self::detail_button(cx)))
                            .hover(|s| s.bg(rgb(SURFACE)))
                            .on_mouse_down(
                                MouseButton::Right,
                                cx.listener(|this, e: &MouseDownEvent, w, cx| {
                                    this.selected = Pick::Server;
                                    this.menu = this
                                        .is_admin()
                                        .then_some((e.position, MenuTarget::Selection));
                                    this.focus.focus(w);
                                    cx.notify()
                                }),
                            )
                            .on_click(cx.listener(|this, _, w, cx| {
                                cx.stop_propagation();
                                this.selected = Pick::Server;
                                this.switch(Target::Server, w, cx);
                                cx.notify()
                            })),
                    )
                    .children(nodes),
            )
    }
    fn room_drop_zone(target: Id, parent: Option<Id>, after: bool, cx: &Ctx) -> Div {
        div()
            .absolute()
            .left_0()
            .right_0()
            .h(relative(0.5))
            .when(after, |s| s.bottom_0().border_b_2())
            .when(!after, |s| s.top_0().border_t_2())
            .border_color(transparent_black())
            .drag_over::<DragRoom>(move |s, drag, _, _| {
                if drag.id != target && drag.parent == parent {
                    s.border_color(rgb(BLUE))
                } else {
                    s
                }
            })
            .on_drop(cx.listener(move |this, drag: &DragRoom, _, cx| {
                if this.is_admin() && drag.id != target && drag.parent == parent {
                    this.send(Command::ReorderRoom {
                        id: drag.id,
                        target,
                        after,
                    });
                    cx.notify();
                }
            }))
    }
    fn nodes(
        &self,
        tree: &TreeIndex,
        parent: Option<Id>,
        depth: usize,
        compact: bool,
        nodes: &mut Vec<AnyElement>,
        cx: &Ctx,
    ) {
        if depth >= 4 {
            return;
        }
        for &index in tree.rooms.get(&parent).into_iter().flatten() {
            let room = &self.world.rooms[index];
            let name = SharedString::from(room.name.clone());
            let id = room.id;
            let selected = self.selected == Pick::Room(id);
            let highlight = if id == tree.current {
                Some(MINT)
            } else if selected {
                Some(BLUE)
            } else {
                None
            };
            let closed = self.collapsed.contains(&id);
            let can_fold = tree.members.contains_key(&id) || tree.rooms.contains_key(&Some(id));
            let indent = 9. + depth as f32 * 19.;
            let fold = row()
                .id(("collapse", id as usize))
                .size(px(17.))
                .flex_shrink_0()
                .justify_center()
                .when(can_fold, |s| {
                    s.child(icon(if closed { "right" } else { "down" }, 14., DIM))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_collapsed(id);
                            cx.stop_propagation();
                            cx.notify()
                        }))
                });
            let line = row()
                .id(("room", id as usize))
                .relative()
                .group("room-row")
                .gap(px(7.))
                .pl(px(indent))
                .pr_3()
                .h(px(36.))
                .flex_shrink_0()
                .cursor_pointer()
                .rounded_md()
                .when(selected, |s| s.bg(rgb(SEL)))
                .hover(|s| s.bg(rgb(0x25314a)))
                .child(fold)
                .child(tree_label(
                    "room",
                    px(16.),
                    highlight.unwrap_or(DIM),
                    px(7.),
                    name.clone(),
                    highlight.unwrap_or(FG),
                ))
                .when(room.locked, |s| s.child(icon("lock", 14., GOLD)))
                .when(selected && compact, |s| s.child(Self::detail_button(cx)))
                .when(tree.admin, |s| {
                    s.child(
                        row()
                            .invisible()
                            .group_hover("room-row", Styled::visible)
                            .child(icon("grip", 16., DIM)),
                    )
                    .on_drag(DragRoom { id, parent, name }, |data, _, _, cx| {
                        cx.new(|_| data.clone())
                    })
                    .child(Self::room_drop_zone(id, parent, false, cx))
                    .child(Self::room_drop_zone(id, parent, true, cx))
                })
                .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                    cx.stop_propagation();
                    this.selected = Pick::Room(id);
                    if e.click_count() == 2 {
                        this.join(id, w, cx);
                    }
                    cx.notify();
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                        this.selected = Pick::Room(id);
                        this.menu = Some((e.position, MenuTarget::Selection));
                        this.focus.focus(w);
                        cx.notify()
                    }),
                )
                .on_drop(cx.listener(move |this, u: &DragUser, w, cx| {
                    if this.id == u.0 {
                        this.join(id, w, cx);
                    } else if this.is_admin() && this.can_move(u.0) {
                        this.send(Command::Move(u.0, id));
                    }
                    cx.notify();
                }));
            nodes.push(line.into_any_element());
            if closed {
                continue;
            }
            self.member_nodes(tree, id, indent, compact, nodes, cx);
            self.nodes(tree, Some(id), depth + 1, compact, nodes, cx)
        }
    }
    fn member_nodes(
        &self,
        tree: &TreeIndex,
        id: Id,
        indent: f32,
        compact: bool,
        nodes: &mut Vec<AnyElement>,
        cx: &Ctx,
    ) {
        for &index in tree.members.get(&id).into_iter().flatten() {
            let u = &self.world.users[index];
            let name = SharedString::from(u.name.clone());
            let uid = u.id;
            let me = uid == self.id;
            let talking = id != 0 && self.speaking.contains_key(&uid);
            let node = row()
                .id(("member", uid as usize))
                .pl(px(indent + 66. - TREE_MEMBER))
                .pr_3()
                .gap_2()
                .h(px(32.))
                .flex_shrink_0()
                .cursor_pointer()
                .rounded_md()
                .when(self.selected == Pick::Person(uid), |s| s.bg(rgb(SEL)))
                .hover(|s| s.bg(rgb(SURFACE)))
                .child(Self::avatar_link(
                    uid,
                    self.avatar_image(Some(u), TREE_MEMBER),
                    cx,
                ))
                .child(
                    row()
                        .flex_1()
                        .min_w_0()
                        .gap(px(4.))
                        .child(
                            aligned_label(name.clone(), 13., if talking { MINT } else { SECOND })
                                .h(px(16.)),
                        )
                        .child(voice_wave(talking, 16., &self.wave_heights)),
                )
                .when(tree.blocked.contains(&uid), |s| {
                    s.child(
                        div()
                            .id(("blocked", uid as usize))
                            .tooltip(name_tooltip(tr("已屏蔽语音").into()))
                            .flex()
                            .flex_shrink_0()
                            .child(icon("blocked", 15., RED)),
                    )
                })
                .when(u.deaf, |s| s.child(icon("deaf", 14., RED)))
                .when(u.muted, |s| s.child(icon("mute", 14., RED)))
                .when(compact && self.selected == Pick::Person(uid), |s| {
                    s.child(Self::detail_button(cx))
                })
                .on_click(cx.listener(move |this, e: &ClickEvent, w, cx| {
                    cx.stop_propagation();
                    this.selected = Pick::Person(uid);
                    if e.click_count() == 2 {
                        if me {
                            this.open(Panel::Nickname, w, cx)
                        } else {
                            this.chat_with(uid, w, cx)
                        }
                    }
                    cx.notify();
                }))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, e: &MouseDownEvent, w, cx| {
                        this.selected = Pick::Person(uid);
                        this.menu = Some((e.position, MenuTarget::Selection));
                        if !me {
                            let percent = this.member_volume(uid);
                            this.volume_slider
                                .update(cx, |s, cx| s.set_value(percent as f32, w, cx));
                            // The slider measures its track during the first frame.
                            cx.on_next_frame(w, |_, _, cx| cx.notify());
                        }
                        this.focus.focus(w);
                        cx.notify()
                    }),
                )
                .when(me || (tree.admin && id != 0), |s| {
                    s.on_drag(DragUser(uid, name), |data, _, _, cx| {
                        cx.new(|_| data.clone())
                    })
                });
            nodes.push(node.into_any_element());
        }
    }
    fn detail_heading(&self) -> &'static str {
        match self.selected {
            Pick::None | Pick::Server => tr("服务器信息"),
            Pick::Room(_) => tr("频道信息"),
            Pick::Person(_) => tr("成员信息"),
        }
    }
    fn detail_body(&self, cx: &Ctx) -> Div {
        let mut body = col().gap_3().flex_shrink_0();
        match self.selected {
            Pick::Room(id) => {
                if let Some(r) = self.world.room(id) {
                    let here = id == self.room();
                    let count = self.tree_index().members.get(&id).map_or(0, Vec::len);
                    body = body.child(
                        row()
                            .gap_3()
                            .child(tile("room", 44., SEL, BLUE))
                            .child(aligned_title(r.name.clone(), 21.))
                            .when(here, |s| s.child(pill(tr("当前频道"), MINT)))
                            .child(spacer())
                            .when(!here, |s| {
                                s.child(button(
                                    cx,
                                    "join",
                                    "go",
                                    tr("加入频道"),
                                    ACCENT,
                                    move |this, w, cx| this.join(id, w, cx),
                                ))
                            }),
                    );
                    body = with_description(body, &r.topic)
                        .child(info(
                            tr("频道人数"),
                            if r.limit == 0 {
                                format!("{count} {}", tr("人  ·  不限人数"))
                            } else {
                                format!(
                                    "{} / {}{}",
                                    count,
                                    r.limit,
                                    if i18n::english() { "" } else { " 人" }
                                )
                            },
                        ))
                        .child(info(
                            tr("音频编码"),
                            format!("Opus   ·   {} kbps", r.bitrate),
                        ))
                        .when_some(r.parent.and_then(|i| self.world.room(i)), |s, p| {
                            s.child(info(tr("上级频道"), p.name.clone()))
                        })
                        .when(r.locked, |s| s.child(info(tr("频道密码"), tr("已设置"))));
                    if self.is_admin() {
                        body = body.child(
                            row()
                                .gap_2()
                                .flex_wrap()
                                .child(button(
                                    cx,
                                    "rename",
                                    "edit",
                                    tr("编辑频道"),
                                    SECOND,
                                    move |this, w, cx| this.open(Panel::Edit(id), w, cx),
                                ))
                                .child(button(
                                    cx,
                                    "sub",
                                    "",
                                    tr("创建子频道"),
                                    BLUE,
                                    move |this, w, cx| this.open(Panel::New(Some(id)), w, cx),
                                ))
                                .child(button(
                                    cx,
                                    "delete",
                                    "close",
                                    tr("删除"),
                                    RED,
                                    move |t, w, c| t.open(Panel::Delete(id), w, c),
                                )),
                        );
                    }
                }
            }
            Pick::Person(id) => {
                if let Some(u) = self.world.user(id) {
                    let me = id == self.id;
                    let blocked = self.tree_index().blocked.contains(&id);
                    let (quality, seconds) = if me {
                        (self.local_quality, self.online_seconds)
                    } else {
                        self.watched_network
                            .filter(|n| n.id == id)
                            .map(|n| (n.quality, Some(n.seconds)))
                            .unwrap_or_default()
                    };
                    let talking = u.room != 0 && self.speaking.contains_key(&id);
                    let status = if u.deaf {
                        tr("已静音")
                    } else if u.muted {
                        tr("已闭麦")
                    } else if talking {
                        tr("正在发言")
                    } else {
                        tr("在线")
                    };
                    body = body
                        .child(
                            row()
                                .gap_3()
                                .child(Self::avatar_link(id, self.avatar_image(Some(u), 48.), cx))
                                .child(aligned_title(u.name.clone(), 20.).min_w_0())
                                .child(voice_wave(talking, 18., &self.wave_heights))
                                .child(pill(status, MINT))
                                .when(blocked, |s| s.child(icon("blocked", 15., RED))),
                        )
                        .child(info_row(tr("网络状态")).child(network_label(quality, None)))
                        .when_some(seconds, |s, sec| {
                            s.child(info(
                                tr("在线时长"),
                                format!("{:02}:{:02}:{:02}", sec / 3600, sec / 60 % 60, sec % 60),
                            ))
                        })
                        .when_some(u.ip.filter(|_| self.is_admin()), |s, ip| {
                            let copied = self.copied_ip.is_some_and(|(user, _)| user == id);
                            s.child(
                                info_row(tr("IP 地址"))
                                    .child(label(ip.to_string(), 14., SECOND).min_w_0().truncate())
                                    .child(
                                        button(
                                            cx,
                                            "copy-ip",
                                            if copied { "check" } else { "copy" },
                                            if copied {
                                                tr("已复制")
                                            } else {
                                                tr("复制")
                                            },
                                            if copied { MINT } else { BLUE },
                                            move |this, _, cx| {
                                                cx.write_to_clipboard(ClipboardItem::new_string(
                                                    ip.to_string(),
                                                ));
                                                this.copied_ip = Some((id, Instant::now()));
                                            },
                                        )
                                        .h(px(28.))
                                        .px(px(7.)),
                                    ),
                            )
                        })
                        .child(info(
                            tr("身份"),
                            if u.admin {
                                tr("服务器管理员")
                            } else {
                                tr("普通成员")
                            },
                        ))
                        .when(!me, |s| {
                            s.child(row().gap_2().child(button(
                                cx,
                                "silence",
                                if blocked { "blocked" } else { "" },
                                if blocked {
                                    tr("取消屏蔽")
                                } else {
                                    tr("屏蔽语音")
                                },
                                SECOND,
                                move |this, _, _| {
                                    this.change_volume(id, MemberVolume::toggle_block);
                                },
                            )))
                        })
                        .child(
                            row()
                                .gap_2()
                                .flex_wrap()
                                .when(me, |s| {
                                    s.child(button(
                                        cx,
                                        "nick",
                                        "edit",
                                        tr("修改昵称"),
                                        BLUE,
                                        |this, w, cx| this.open(Panel::Nickname, w, cx),
                                    ))
                                })
                                .when(!me, |s| {
                                    s.child(button(
                                        cx,
                                        "pm",
                                        "chat",
                                        tr("私聊"),
                                        ACCENT,
                                        move |this, w, cx| this.chat_with(id, w, cx),
                                    ))
                                })
                                .when(!me && self.is_admin() && self.can_move(id), |s| {
                                    s.child(button(
                                        cx,
                                        "move",
                                        "go",
                                        tr("移动"),
                                        SECOND,
                                        move |this, w, cx| this.open(Panel::Move(id), w, cx),
                                    ))
                                })
                                .when(!me && self.is_admin(), |s| {
                                    s.child(button(
                                        cx,
                                        "kick",
                                        "logout",
                                        tr("移出服务器"),
                                        RED,
                                        move |this, w, cx| this.open(Panel::Kick(id), w, cx),
                                    ))
                                }),
                        );
                }
            }
            Pick::None | Pick::Server => {
                let name = SharedString::from(self.world.name.clone());
                body = body.child(
                    row()
                        .gap_3()
                        .child(Self::avatar_link(0, self.avatar_image(None, 48.), cx))
                        .child(
                            aligned_title(name.clone(), 21.)
                                .flex_1()
                                .id("server-name")
                                .tooltip(name_tooltip(name)),
                        ),
                );
                body = with_description(body, &self.world.description)
                    .child(info(tr("地址"), self.prefs.address.clone()))
                    .child(info(
                        tr("运行时长"),
                        format_uptime(
                            self.world
                                .uptime_secs
                                .saturating_add(self.snapshot_at.elapsed().as_secs()),
                        ),
                    ))
                    .child(info(
                        tr("在线成员"),
                        format!(
                            "{} / {}{}",
                            self.world.users.len(),
                            self.world.capacity,
                            if i18n::english() { "" } else { " 人" }
                        ),
                    ))
                    .child(info(tr("频道数量"), self.world.rooms.len().to_string()))
                    .when(self.is_admin(), |s| {
                        s.child(
                            row()
                                .gap_2()
                                .child(button(
                                    cx,
                                    "edit-server",
                                    "edit",
                                    tr("编辑服务器"),
                                    BLUE,
                                    |t, w, c| t.open(Panel::Server, w, c),
                                ))
                                .child(button(
                                    cx,
                                    "create",
                                    "plus",
                                    tr("新建频道"),
                                    BLUE,
                                    |this, w, cx| this.open(Panel::New(None), w, cx),
                                )),
                        )
                    });
            }
        }
        body
    }
    fn details(&self, cx: &Ctx) -> Div {
        col()
            .size_full()
            .min_w_0()
            .child(row().h(px(50.)).px_6().flex_shrink_0().child(label(
                self.detail_heading(),
                13.,
                DIM,
            )))
            .child(
                col()
                    .id("details")
                    .px_6()
                    .pb_4()
                    .overflow_y_scroll()
                    .flex_1()
                    .min_h_0()
                    .child(self.detail_body(cx)),
            )
    }
    fn message_list(&self, compact: bool) -> impl IntoElement {
        let translate_notices = i18n::english();
        col()
            .id("messages")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .px_5()
            .py_3()
            .gap(px(6.))
            .children(self.lines.iter().filter(|l| l.target == self.tab).map(
                |Line {
                     time, author, text, ..
                 }| {
                    let notice = author.is_empty();
                    div()
                        .flex()
                        .flex_row()
                        .w_full()
                        .min_w_0()
                        .gap_3()
                        .flex_shrink_0()
                        .child(
                            label(time.clone(), 12., DIM)
                                .font_family("Consolas")
                                .pt(px(2.))
                                .flex_shrink_0(),
                        )
                        .when(!notice, |s| {
                            s.child(
                                label(
                                    author.clone(),
                                    13.,
                                    if author.as_ref() == self.prefs.nickname.as_str() {
                                        MINT
                                    } else {
                                        BLUE
                                    },
                                )
                                .max_w(relative(0.28))
                                .when(!compact, |s| s.max_w(px(180.)))
                                .truncate(),
                            )
                        })
                        .child(
                            label(
                                if notice && translate_notices {
                                    i18n::message(text).into()
                                } else {
                                    text.clone()
                                },
                                13.,
                                if notice { DIM } else { FG },
                            )
                            .flex_1()
                            .min_w_0(),
                        )
                },
            ))
    }
    fn chat(&self, width: Pixels, cx: &Ctx) -> Div {
        let channel = match self.room() {
            sonora::WAITING => None,
            id => self.world.room(id),
        }
        .map(|r| (Target::Channel(r.id), "room", r.name.clone()));
        let private = self
            .private
            .iter()
            .map(|chat| (Target::Private(chat.key), "chat", chat.name.clone()));
        let tabs = std::iter::once((Target::Server, "server", tr("服务器").to_owned()))
            .chain(channel)
            .chain(private);
        let bar = row()
            .id("tabs")
            .w_full()
            .min_w_0()
            .overflow_x_scroll()
            .h(px(42.))
            .flex_shrink_0()
            .px_3()
            .bg(rgb(SIDE))
            .children(tabs.enumerate().map(|(i, (target, img, name))| {
                let selected = self.tab == target;
                let color = if selected { BLUE } else { SECOND };
                icon_row(img, color, aligned_label(name, 13., color).max_w(px(170.)))
                    .id(("tab", i))
                    .px_3()
                    .h_full()
                    .flex_shrink_0()
                    .border_b_2()
                    .border_color(rgb(if selected { BLUE } else { SIDE }))
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(SURFACE)))
                    .when(!selected && self.unread.contains(&target), |s| {
                        s.child(dot(MINT))
                    })
                    .when(matches!(target, Target::Private(_)), |s| {
                        s.child(
                            row()
                                .id(("close-tab", i))
                                .size(px(17.))
                                .justify_center()
                                .hover(|s| s.bg(rgb(LINE)))
                                .child(icon("close", 14., DIM))
                                .on_click(cx.listener(move |this, _, w, cx| {
                                    this.private
                                        .retain(|chat| Target::Private(chat.key) != target);
                                    if this.tab == target {
                                        this.switch(this.room_tab(), w, cx)
                                    }
                                    cx.stop_propagation();
                                    cx.notify();
                                })),
                        )
                    })
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.switch(target, w, cx);
                        focus(&this.draft, w, cx);
                        cx.notify()
                    }))
            }));
        let messages = AnyView::from(self.messages.clone()).cached(
            StyleRefinement::default()
                .w_full()
                .min_w_0()
                .flex_1()
                .min_h_0(),
        );
        col()
            .w(width)
            .h_full()
            .flex_shrink_0()
            .border_t_1()
            .border_color(rgb(LINE))
            .child(bar)
            .child(messages)
            .when(!self.outbox.unconfirmed.is_empty(), |s| {
                s.child(
                    row()
                        .px_4()
                        .pb_1()
                        .flex_shrink_0()
                        .child(self.copy_unconfirmed(cx)),
                )
            })
            .child(
                row()
                    .w_full()
                    .min_w_0()
                    .px_4()
                    .pb_3()
                    .gap_3()
                    .flex_shrink_0()
                    .child(Input::new(&self.draft).flex_1().min_w_0().h(px(36.)))
                    .child(
                        button(cx, "send", "send", tr("发送"), ACCENT, |this, w, cx| {
                            this.send_chat(w, cx)
                        })
                        .h(px(36.)),
                    ),
            )
    }
    fn general(&self, cx: &Ctx) -> Div {
        col()
            .gap_2()
            .child(label(tr("语言"), 13., DIM))
            .child(
                row().gap_2().children(
                    [
                        ("lang-zh", "简体中文", Language::Chinese),
                        ("lang-en", "English", Language::English),
                    ]
                    .map(|(id, label, lang)| {
                        button(
                            cx,
                            id,
                            "",
                            label,
                            if self.prefs.language == lang {
                                ACCENT
                            } else {
                                SECOND
                            },
                            move |this, w, cx| {
                                if this.prefs.language == lang {
                                    return;
                                }
                                this.prefs.language = lang;
                                i18n::apply(lang);
                                this.refresh_messages(cx);
                                for (input, label) in &this.placeholders {
                                    input.update(cx, |state, cx| {
                                        state.set_placeholder(tr(label), w, cx)
                                    });
                                }
                                this.persist();
                                cx.notify();
                            },
                        )
                        .w(px(94.))
                    }),
                ),
            )
            .child(divider())
            .child(label(tr("外观"), 13., DIM))
            .child(
                row().gap_2().children(
                    [
                        ("theme-light", "sun", tr("浅色"), true),
                        ("theme-dark", "moon", tr("深色"), false),
                    ]
                    .map(|(id, icon, name, light)| {
                        button(
                            cx,
                            id,
                            icon,
                            name,
                            if self.prefs.light == light {
                                ACCENT
                            } else {
                                SECOND
                            },
                            move |t, w, cx| t.set_light(light, w, cx),
                        )
                        .w(px(94.))
                    }),
                ),
            )
            .child(divider())
            .child(label(tr("窗口行为"), 13., DIM))
            .child(Self::checkbox(
                cx,
                "tray",
                tr("关闭到托盘"),
                self.prefs.close_to_tray,
                |t| {
                    t.prefs.close_to_tray = !t.prefs.close_to_tray;
                    t.persist()
                },
            ))
            .child(divider())
            .child(label(tr("头像缓存"), 13., DIM))
            .child(
                row()
                    .gap_2()
                    .flex_wrap()
                    .child(button(
                        cx,
                        "clear-avatars",
                        "trash",
                        tr("清理缓存"),
                        SECOND,
                        |t, _, c| t.clear_avatar_cache(c),
                    ))
                    .child(label(i18n::message(&self.avatars.cache_message), 12., DIM)),
            )
    }
    fn device_row(&self, input: bool, cx: &Ctx) -> Div {
        let label_width = px(52.);
        let gap = px(12.);
        let height = px(35.);
        let (name, img, current) = if input {
            (tr("输入设备"), "mic", &self.prefs.sound.input)
        } else {
            (tr("输出设备"), "phones", &self.prefs.sound.output)
        };
        let display = |v: &String| {
            if v.is_empty() {
                tr("系统默认").to_string()
            } else {
                v.clone()
            }
        };
        let list = self
            .devices_open
            .as_ref()
            .filter(|(kind, _)| *kind == input);
        let expanded = list.is_some();
        row()
            .relative()
            .h(height)
            .flex_shrink_0()
            .gap(gap)
            .child(
                aligned_label(name, 13., DIM)
                    .w(label_width)
                    .flex_shrink_0()
                    .justify_center(),
            )
            .child(
                icon_row(img, BLUE, aligned_label(display(current), 13., FG).flex_1())
                    .id(name)
                    .cursor_pointer()
                    .h_full()
                    .bg(rgb(SURFACE))
                    .rounded_md()
                    .px_3()
                    .flex_1()
                    .child(icon("down", 14., DIM))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |t, _, _, cx| {
                            t.devices_open = (!expanded).then(|| (input, audio::names(input)));
                            cx.notify()
                        }),
                    ),
            )
            .when_some(list, |s, (_, list)| {
                // Keep the list attached to the field, above the scrollable page.
                s.child(deferred(
                    col()
                        .id(("choices", input as usize))
                        .absolute()
                        .left(label_width + gap)
                        .right_0()
                        .top(height + px(4.))
                        .bg(rgb(HEADER))
                        .border_1()
                        .border_color(rgb(LINE))
                        .rounded_md()
                        .shadow_lg()
                        .p_1()
                        .occlude()
                        .on_mouse_down_out(cx.listener(|t, _, _, cx| {
                            t.devices_open = None;
                            cx.notify();
                        }))
                        .overflow_y_scroll()
                        .max_h(px(112.))
                        .gap(px(2.))
                        .children(list.iter().enumerate().map(|(i, device)| {
                            let value = device.clone();
                            row()
                                .id(("device", i))
                                .h(px(33.))
                                .flex_shrink_0()
                                .gap_2()
                                .cursor_pointer()
                                .rounded_md()
                                .px_2()
                                .hover(|s| s.bg(rgb(SEL)))
                                .child(
                                    aligned_label(
                                        display(device),
                                        13.,
                                        if device == current { BLUE } else { SECOND },
                                    )
                                    .flex_1(),
                                )
                                .when(device == current, |s| s.child(icon("check", 15., BLUE)))
                                .on_click(cx.listener(move |t, _, _, cx| {
                                    let selected = if input {
                                        &mut t.prefs.sound.input
                                    } else {
                                        &mut t.prefs.sound.output
                                    };
                                    if selected != &value {
                                        selected.clone_from(&value);
                                        t.devices_changed();
                                    } else {
                                        t.devices_open = None;
                                    }
                                    cx.notify()
                                }))
                        })),
                ))
            })
    }
    fn about() -> Div {
        col()
            .gap_4()
            .child(
                row()
                    .gap_3()
                    .h(px(48.))
                    .child(Logo(48))
                    .child(aligned_title("Sonora", 24.))
                    .child(
                        row()
                            .h(px(26.))
                            .px(px(9.))
                            .rounded(px(6.))
                            .bg(rgba((tone(BLUE) << 8) | 28))
                            .child(aligned_label(
                                concat!("v", env!("CARGO_PKG_VERSION")),
                                14.,
                                BLUE,
                            )),
                    ),
            )
            .child(divider())
            .child(info(tr("作者"), env!("CARGO_PKG_AUTHORS")))
            .child(info(tr("通信协议"), format!("Sonora v{PROTOCOL}")))
            .child(info(tr("传输加密"), "QUIC  ·  TLS 1.3"))
            .child(info(tr("语音编码"), "Opus"))
            .child(info(tr("技术栈"), "Rust  ·  GPUI"))
            .child(
                info_row(tr("许可证"))
                    .child(
                        label("AGPLv3", 14., BLUE)
                            .id("license")
                            .cursor_pointer()
                            .on_click(|_, _, cx| {
                                cx.open_url(concat!(
                                    env!("CARGO_PKG_REPOSITORY"),
                                    "/blob/v",
                                    env!("CARGO_PKG_VERSION"),
                                    "/LICENSE"
                                ))
                            }),
                    )
                    .child(
                        label(tr("源码"), 14., BLUE)
                            .id("source")
                            .cursor_pointer()
                            .on_click(|_, _, cx| {
                                cx.open_url(concat!(
                                    env!("CARGO_PKG_REPOSITORY"),
                                    "/tree/v",
                                    env!("CARGO_PKG_VERSION")
                                ))
                            }),
                    ),
            )
    }
    fn voice_settings(&self, cx: &Ctx) -> Div {
        let sound = &self.prefs.sound;
        let mode = sound.mode;
        let (level, device_errors) = &self.voice_readout;
        col()
            .gap_3()
            .child(self.device_row(true, cx))
            .child(self.device_row(false, cx))
            .child(
                row()
                    .gap_3()
                    .child(button(
                        cx,
                        "test",
                        "mic",
                        if self.testing {
                            tr("停止测试")
                        } else {
                            tr("测试麦克风")
                        },
                        if self.testing { RED } else { BLUE },
                        |t, _, _| t.toggle_test(),
                    ))
                    .child(
                        col()
                            .gap_1()
                            .flex_1()
                            .child(
                                row()
                                    .child(label(
                                        if self.testing {
                                            tr("仅本地回听")
                                        } else {
                                            tr("麦克风电平")
                                        },
                                        12.,
                                        DIM,
                                    ))
                                    .child(spacer())
                                    .when(self.testing || self.id != 0, |s| {
                                        s.child(label(format!("{level} dB"), 12., SECOND))
                                    }),
                            )
                            .child(
                                div().bg(rgb(LINE)).h(px(5.)).rounded_full().child(
                                    div()
                                        .h_full()
                                        .rounded_full()
                                        .w(relative(((*level + 70) as f32 / 70.).clamp(0., 1.)))
                                        .bg(rgb(MINT)),
                                ),
                            ),
                    ),
            )
            .children(
                device_errors
                    .iter()
                    .flatten()
                    .map(|error| label(i18n::message(error), 12., RED)),
            )
            .when(!self.audio_error.is_empty(), |s| {
                s.child(label(i18n::message(&self.audio_error), 12., RED))
            })
            .child(divider())
            .child(label(tr("发言方式"), 13., DIM))
            .child(
                row()
                    .gap_2()
                    .children(
                        voice_modes()
                            .into_iter()
                            .enumerate()
                            .map(|(i, (value, name))| {
                                button(
                                    cx,
                                    ("mode", i),
                                    "",
                                    name,
                                    if mode == value { ACCENT } else { SECOND },
                                    move |t, _, _| {
                                        t.end_binding();
                                        t.set_voice_mode(value)
                                    },
                                )
                                .when(i18n::english(), Styled::px_1)
                                .flex_1()
                            }),
                    ),
            )
            .when(mode == Mode::Push, |s| {
                s.child(
                    row()
                        .child(label(tr("全局发言键"), 13., SECOND))
                        .child(spacer())
                        .child(button(
                            cx,
                            "key",
                            "",
                            if self.binding {
                                tr("请按下按键 · Esc 取消").into()
                            } else {
                                sound.key_name()
                            },
                            if self.binding { ACCENT } else { BLUE },
                            |t, _, _| t.start_binding(),
                        )),
                )
            })
            .when(mode == Mode::Auto, |s| {
                s.child(
                    row()
                        .gap_2()
                        .child(label(tr("激活阈值"), 13., SECOND))
                        .child(spacer())
                        .child(button(cx, "down", "minus", "", SECOND, |t, _, _| {
                            t.adjust_threshold(-1)
                        }))
                        .child(
                            label(format!("{} dB", sound.threshold), 13., FG)
                                .w(px(55.))
                                .text_center(),
                        )
                        .child(button(cx, "up", "plus", "", SECOND, |t, _, _| {
                            t.adjust_threshold(1)
                        })),
                )
            })
    }
    fn edit_form(&self, server: bool, cx: &Ctx) -> Div {
        let locked = if server {
            self.world.password_required
        } else {
            matches!(self.panel,Some(Panel::Edit(id)) if self.world.room(id).is_some_and(|r|r.locked))
        };
        col()
            .gap_3()
            .child(
                row()
                    .gap_3()
                    .child(div().flex_1().min_w_0().child(field(
                        if server {
                            tr("服务器名称")
                        } else {
                            tr("频道名称")
                        },
                        &self.edit,
                        1,
                    )))
                    .child(div().w(px(144.)).child(field(
                        if server {
                            tr("人数上限")
                        } else {
                            tr("人数上限（0 不限）")
                        },
                        &self.limit,
                        2,
                    ))),
            )
            .child(field(
                if server {
                    tr("服务器说明")
                } else {
                    tr("频道说明")
                },
                &self.extra,
                3,
            ))
            .when(!self.remove_password, |s| {
                s.child(field(
                    match (server, locked) {
                        (true, true) => tr("入服密码（留空保持原密码）"),
                        (true, false) => tr("入服密码（可选）"),
                        (false, true) => tr("频道密码（留空保持原密码）"),
                        (false, false) => tr("频道密码（可选）"),
                    },
                    &self.server_password,
                    4,
                ))
            })
            .when(locked, |s| {
                s.child(Self::checkbox(
                    cx,
                    "clear-password",
                    tr("清除密码"),
                    self.remove_password,
                    |t| t.remove_password = !t.remove_password,
                ))
            })
            .when(!server, |s| {
                s.child(label(tr("频道码率 · kbps"), 13., SECOND))
                    .child(
                        row()
                            .gap_2()
                            .children(sonora::BITRATES.into_iter().enumerate().map(|(i, b)| {
                                button(
                                    cx,
                                    ("bitrate", i),
                                    "",
                                    b.to_string(),
                                    if self.bitrate == b { ACCENT } else { SECOND },
                                    move |t, _, _| t.bitrate = b,
                                )
                                .flex_1()
                            })),
                    )
            })
            .when(!self.validation.is_empty(), |s| {
                s.child(label(i18n::message(&self.validation), 13., RED))
            })
    }
    fn set_voice_mode(&mut self, mode: Mode) {
        if self.prefs.sound.mode != mode {
            self.prefs.sound.mode = mode;
            self.sync_sound();
        }
    }
    fn set_member_volume(
        &mut self,
        id: Id,
        edit: impl FnOnce(&mut MemberVolume),
        w: &mut Window,
        cx: &mut Ctx,
    ) {
        let Some(level) = self.change_volume(id, edit) else {
            return;
        };
        self.volume_slider
            .update(cx, |s, cx| s.set_value(level as f32, w, cx));
        cx.notify();
    }
    fn volume_control(&self, id: Id, percent: u16, cx: &Ctx) -> Div {
        let preset = |level: u16| {
            label(format!("{level}%"), 12., BLUE)
                .id(("member-volume-preset", level as usize))
                .cursor_pointer()
                .rounded_md()
                .hover(|s| s.bg(rgb(SEL)))
                .on_click(cx.listener(move |this, _, w, cx| {
                    this.set_member_volume(id, |v| v.set(level), w, cx);
                }))
        };
        col()
            .rounded(px(7.))
            .bg(rgb(SURFACE))
            .px(px(13.))
            .py(px(8.))
            .gap(px(3.))
            .on_scroll_wheel(cx.listener(move |this, e: &ScrollWheelEvent, w, cx| {
                let dy = f32::from(e.delta.pixel_delta(px(32.)).y);
                if dy == 0. {
                    return;
                }
                cx.stop_propagation();
                let step = if dy > 0. { 1 } else { -1 };
                this.set_member_volume(
                    id,
                    |v| v.set(v.percent().saturating_add_signed(step)),
                    w,
                    cx,
                );
            }))
            .child(
                row()
                    .gap(px(7.))
                    .child(icon("room", 17., SECOND))
                    .child(label(tr("修改音量"), 13., SECOND))
                    .child(spacer())
                    .child(title(format!("{percent}%"), 14.).text_color(rgb(BLUE))),
            )
            .child(
                row().h(px(24.)).px(px(4.)).child(
                    Slider::new(&self.volume_slider)
                        .bg(rgb(ACCENT))
                        .text_color(rgb(0xffffff)),
                ),
            )
            .child(
                row()
                    .child(label("0%", 11., DIM).flex_1())
                    .child(preset(100).px(px(6.)))
                    .child(
                        row()
                            .flex_1()
                            .justify_end()
                            .child(preset(MemberVolume::MAX)),
                    ),
            )
    }
    fn context(&self, target: MenuTarget, cx: &Ctx) -> Div {
        let mut menu = col()
            .w(px(if i18n::english() { 204. } else { 175. }))
            .bg(rgb(HEADER))
            .p_1()
            .gap(px(2.))
            .rounded_lg()
            .border_1()
            .border_color(rgb(LINE))
            .shadow_lg()
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify()
            }));
        if let MenuTarget::Bookmark(i) = target {
            return menu
                .w(px(if i18n::english() { 174. } else { 128. }))
                .when(self.link.is_none(), |s| {
                    s.child(
                        button(
                            cx,
                            "connect-sidebar-bookmark",
                            "server",
                            tr("连接"),
                            BLUE,
                            move |t, w, c| t.connect_bookmark(i, w, c),
                        )
                        .justify_start()
                        .h(px(32.)),
                    )
                })
                .child(
                    button(
                        cx,
                        "edit-sidebar-bookmark",
                        "edit",
                        tr("编辑"),
                        SECOND,
                        move |t, w, c| t.open(Panel::BookmarkForm(BookmarkEdit::Sidebar(i)), w, c),
                    )
                    .justify_start()
                    .h(px(32.)),
                )
                .child(
                    button(
                        cx,
                        "delete-sidebar-bookmark",
                        "trash",
                        tr("删除书签"),
                        RED,
                        move |t, w, c| {
                            t.open(Panel::DeleteBookmark(BookmarkEdit::Sidebar(i)), w, c)
                        },
                    )
                    .justify_start()
                    .h(px(32.)),
                );
        }
        let blocked = if let Pick::Person(id) = self.selected
            && id != self.id
        {
            let percent = self.member_volume(id);
            menu = menu.w(px(246.)).child(self.volume_control(id, percent, cx));
            percent == 0
        } else {
            false
        };
        let mut entry =
            |img, text, color, action: fn(&mut Client, Id, &mut Window, &mut Ctx), id: Id| {
                let item = button(cx, text, img, text, color, move |this, w, cx| {
                    this.menu = None;
                    action(this, id, w, cx)
                })
                .justify_start()
                .h(px(32.));
                menu.extend([item.into_any_element()]);
            };
        match self.selected {
            Pick::Room(id) => {
                entry("room", tr("加入频道"), BLUE, Self::join, id);
                let closed = self.collapsed.contains(&id);
                entry(
                    if closed { "down" } else { "up" },
                    if closed {
                        tr("展开频道")
                    } else {
                        tr("折叠频道")
                    },
                    SECOND,
                    |t, i, _, _| t.toggle_collapsed(i),
                    id,
                );
                if self.is_admin() {
                    entry(
                        "edit",
                        tr("编辑频道"),
                        SECOND,
                        |t, i, w, c| t.open(Panel::Edit(i), w, c),
                        id,
                    );
                    entry(
                        "plus",
                        tr("创建子频道"),
                        SECOND,
                        |t, i, w, c| t.open(Panel::New(Some(i)), w, c),
                        id,
                    );
                    entry(
                        "close",
                        tr("删除频道"),
                        RED,
                        |t, i, w, c| t.open(Panel::Delete(i), w, c),
                        id,
                    )
                }
            }
            Pick::Person(id) if id == self.id => {
                entry(
                    "user",
                    tr("我的头像"),
                    BLUE,
                    |t, i, w, c| t.open(Panel::Avatar(i), w, c),
                    id,
                );
                entry(
                    "edit",
                    tr("修改昵称"),
                    BLUE,
                    |t, _, w, c| t.open(Panel::Nickname, w, c),
                    id,
                );
                entry(
                    "gear",
                    tr("语音设置"),
                    SECOND,
                    |t, _, w, c| t.open(Panel::Settings(SettingsTab::Voice), w, c),
                    id,
                );
            }
            Pick::Person(id) => {
                entry(
                    "user",
                    tr("查看头像"),
                    SECOND,
                    |t, i, w, c| t.open(Panel::Avatar(i), w, c),
                    id,
                );
                entry("chat", tr("发起私聊"), BLUE, Self::chat_with, id);
                entry(
                    "blocked",
                    if blocked {
                        tr("取消屏蔽")
                    } else {
                        tr("屏蔽语音")
                    },
                    SECOND,
                    |t, i, _, _| {
                        t.change_volume(i, MemberVolume::toggle_block);
                    },
                    id,
                );
                if self.is_admin() {
                    if self.can_move(id) {
                        entry(
                            "go",
                            tr("移动到频道"),
                            SECOND,
                            |t, i, w, c| t.open(Panel::Move(i), w, c),
                            id,
                        );
                    }
                    entry(
                        "logout",
                        tr("移出服务器"),
                        RED,
                        |t, i, w, c| t.open(Panel::Kick(i), w, c),
                        id,
                    );
                }
            }
            Pick::None => {}
            Pick::Server => {
                if self.is_admin() {
                    entry(
                        "server",
                        tr("服务器头像"),
                        BLUE,
                        |t, _, w, c| t.open(Panel::Avatar(0), w, c),
                        0,
                    );
                    entry(
                        "edit",
                        tr("编辑服务器"),
                        BLUE,
                        |t, _, w, c| t.open(Panel::Server, w, c),
                        0,
                    );
                    entry(
                        "plus",
                        tr("创建频道"),
                        SECOND,
                        |t, _, w, c| t.open(Panel::New(None), w, c),
                        0,
                    )
                }
            }
        }
        menu
    }
    fn mode_popup(&self, cx: &Ctx) -> Div {
        div()
            .absolute()
            .inset_0()
            .top(px(TITLE_HEIGHT))
            .occlude()
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|t, _, w, c| {
                            t.close_panel(w);
                            c.notify()
                        }),
                    )
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(|t, _, w, c| {
                            t.close_panel(w);
                            c.notify()
                        }),
                    ),
            )
            .child(
                col()
                    .absolute()
                    .bottom(px(40.))
                    .left(px(20.))
                    .w(px(178.))
                    .p_1()
                    .gap(px(2.))
                    .bg(rgb(HEADER))
                    .border_1()
                    .border_color(rgb(LINE))
                    .rounded_lg()
                    .shadow_lg()
                    .occlude()
                    .children(voice_modes().into_iter().map(|(mode, name)| {
                        let selected = mode == self.prefs.sound.mode;
                        row()
                            .id(name)
                            .h(px(34.))
                            .px_3()
                            .rounded_md()
                            .cursor_pointer()
                            .when(selected, |s| s.bg(rgb(SEL)))
                            .hover(|s| s.bg(rgb(SURFACE)))
                            .child(
                                aligned_label(name, 13., if selected { BLUE } else { FG })
                                    .h_full()
                                    .flex_shrink_0(),
                            )
                            .child(spacer())
                            .when(mode == Mode::Push, |s| {
                                s.child(
                                    aligned_label(self.prefs.sound.key_name(), 12., DIM)
                                        .h_full()
                                        .mr_2()
                                        .justify_end(),
                                )
                            })
                            .when(selected, |s| s.child(icon("check", 15., BLUE)))
                            .on_click(cx.listener(move |t, _, w, c| {
                                t.set_voice_mode(mode);
                                t.close_panel(w);
                                c.notify()
                            }))
                    })),
            )
    }
    fn bookmark_list(&self, compact: bool, cx: &Ctx) -> Div {
        col()
            .gap_3()
            .child(
                row()
                    .child(label(
                        format!("{}  ·  {}", tr("服务器书签"), self.prefs.bookmarks.len()),
                        13.,
                        DIM,
                    ))
                    .child(spacer())
                    .child(button(
                        cx,
                        "add-bookmark",
                        "plus",
                        tr("新增书签"),
                        ACCENT,
                        |t, w, c| t.open(Panel::BookmarkForm(BookmarkEdit::New), w, c),
                    )),
            )
            .child(divider())
            .child(
                col()
                    .id("bookmark-list")
                    .max_h(px(300.))
                    .overflow_y_scroll()
                    .gap_2()
                    .when(self.prefs.bookmarks.is_empty(), |s| {
                        s.child(
                            col()
                                .h(px(124.))
                                .justify_center()
                                .items_center()
                                .gap_3()
                                .child(icon("bookmark", 26., DIM))
                                .child(label(tr("暂无书签"), 14., DIM)),
                        )
                    })
                    .children(self.prefs.bookmarks.iter().enumerate().map(|(i, b)| {
                        let host = b.address.clone();
                        let name = SharedString::from(b.name.clone());
                        let connected = self.id != 0 && host == self.prefs.address;
                        row()
                            .flex_shrink_0()
                            .gap_3()
                            .py_2()
                            .px_3()
                            .rounded_md()
                            .bg(rgb(HEADER))
                            .when(compact, |s| s.flex_wrap().gap_2().justify_end())
                            .child(
                                row()
                                    .gap_2()
                                    .min_w_0()
                                    .when(!compact, Styled::flex_1)
                                    .when(compact, |s| s.w_full().flex_shrink_0())
                                    .child(
                                        self.bookmark_avatar(
                                            b,
                                            if connected { MINT } else { BLUE },
                                        ),
                                    )
                                    .child(
                                        aligned_title(name.clone(), 14.)
                                            .flex_1()
                                            .id(("bookmark-name", i))
                                            .tooltip(name_tooltip(name)),
                                    )
                                    .when(connected, |s| s.child(pill(tr("已连接"), MINT)))
                                    .when(self.prefs.auto_connect.as_ref() == Some(&host), |s| {
                                        s.child(pill(tr("自动加入"), BLUE))
                                    }),
                            )
                            .when(self.link.is_none(), |s| {
                                s.child(button(
                                    cx,
                                    ("use-bookmark", i),
                                    "",
                                    tr("选用"),
                                    BLUE,
                                    move |t, w, c| {
                                        t.close_panel(w);
                                        t.choose(host.clone(), w, c);
                                    },
                                ))
                            })
                            .when(!connected && (self.link.is_none() || self.id != 0), |s| {
                                s.child(button(
                                    cx,
                                    ("connect-bookmark", i),
                                    "",
                                    tr("连接"),
                                    ACCENT,
                                    move |t, w, c| t.connect_bookmark(i, w, c),
                                ))
                            })
                            .child(button(
                                cx,
                                ("edit-bookmark", i),
                                "edit",
                                tr("编辑"),
                                SECOND,
                                move |t, w, c| {
                                    t.open(Panel::BookmarkForm(BookmarkEdit::Manager(i)), w, c)
                                },
                            ))
                    })),
            )
    }
    fn dialog(&self, p: Panel, width: Pixels, cx: &Ctx) -> Div {
        let compact = width < px(COMPACT_WIDTH);
        let is_settings = matches!(p, Panel::Settings(_));
        let heading = match p {
            Panel::Avatar(0) => tr("服务器头像"),
            Panel::Avatar(id) if id == self.id => tr("我的头像"),
            Panel::Avatar(_) => tr("成员头像"),
            Panel::Details => self.detail_heading(),
            Panel::Bookmarks => tr("书签"),
            Panel::BookmarkForm(BookmarkEdit::New) => tr("新增书签"),
            Panel::BookmarkForm(_) => tr("编辑书签"),
            Panel::DeleteBookmark(_) => tr("删除书签"),
            Panel::New(Some(_)) => tr("创建子频道"),
            Panel::New(None) => tr("创建频道"),
            Panel::Edit(_) => tr("编辑频道"),
            Panel::Nickname => tr("修改昵称"),
            Panel::Delete(_) => tr("删除频道"),
            Panel::Kick(_) => tr("移出服务器"),
            Panel::Move(_) => tr("移动到频道"),
            Panel::Settings(_) => tr("设置"),
            Panel::Join(_) => tr("加入频道"),
            Panel::Mode => tr("切换发言方式"),
            Panel::Server => tr("编辑服务器"),
        };
        let mut card = col()
            .w(px(if is_settings {
                656.
            } else if p == Panel::Bookmarks {
                576.
            } else {
                488.
            })
            .min(width - px(20.)))
            .p_6()
            .gap_4()
            .when(compact, |s| s.p_4().gap_3())
            .bg(rgb(SIDE))
            .border_1()
            .border_color(rgb(LINE))
            .rounded_xl()
            .shadow_lg()
            .child(
                row().child(title(heading, 19.)).child(spacer()).child(
                    button(cx, "dismiss", "close", "", SECOND, |this, w, _| {
                        this.close_panel(w)
                    })
                    .size(px(28.))
                    .px_0(),
                ),
            );
        card = match p {
            Panel::Avatar(id) => card.child(self.avatar_editor(id, cx)),
            Panel::Details => card.child(self.detail_body(cx)),
            Panel::Bookmarks => card.child(self.bookmark_list(compact, cx)),
            Panel::BookmarkForm(editor) => {
                let saved = editor
                    .index()
                    .and_then(|i| self.prefs.bookmarks.get(i))
                    .is_some_and(|b| {
                        self.prefs.password_blob(&b.address).is_some()
                            && net::bookmark_address(&self.bookmark_addr.read(cx).value()).as_ref()
                                == Some(&b.address)
                    });
                card.child(field(tr("书签名称"), &self.edit, 1))
                    .child(field(tr("服务器地址"), &self.bookmark_addr, 2))
                    .when(!self.remove_password, |s| {
                        s.child(field(
                            if saved {
                                tr("服务器密码（留空保留原密码）")
                            } else {
                                tr("服务器密码（可选）")
                            },
                            &self.server_password,
                            3,
                        ))
                    })
                    .when(saved, |s| {
                        s.child(Self::checkbox(
                            cx,
                            "clear-bookmark-password",
                            tr("清除已保存的密码"),
                            self.remove_password,
                            |t| t.remove_password = !t.remove_password,
                        ))
                    })
                    .child(Self::checkbox(
                        cx,
                        "bookmark-automatic",
                        tr("启动时自动加入"),
                        self.bookmark_auto,
                        |t| t.bookmark_auto = !t.bookmark_auto,
                    ))
                    .when(!self.validation.is_empty(), |s| {
                        s.child(label(i18n::message(&self.validation), 13., RED))
                    })
            }
            Panel::Mode => return self.mode_popup(cx),
            Panel::Join(id) => card
                .child(title(
                    self.world
                        .room(id)
                        .map_or(String::new(), |r| r.name.clone()),
                    15.,
                ))
                .child(field(tr("频道密码"), &self.server_password, 1))
                .when(!self.validation.is_empty(), |s| {
                    s.child(label(i18n::message(&self.validation), 13., RED))
                }),
            Panel::Settings(current) => card.child(divider()).child(
                row()
                    .items_start()
                    .gap_5()
                    .when(compact, Styled::gap_2)
                    .h(px(312.))
                    .flex_shrink_0()
                    .child(
                        col()
                            .w(px(if !compact { 132. } else if i18n::english() { 60. } else { 48. }))
                            .gap_2()
                            .flex_shrink_0()
                            .children(
                                [
                                    (SettingsTab::General, tr("通用设置"), "gear"),
                                    (SettingsTab::Voice, tr("语音设置"), "mic"),
                                    (SettingsTab::About, tr("关于"), "info"),
                                ]
                                .into_iter()
                                .map(|(tab, name, img)| {
                                    let active = current == tab;
                                    let color = if active { BLUE } else { SECOND };
                                    let caption = if compact {
                                        name.trim_end_matches("设置")
                                    } else {
                                        name
                                    };
                                    icon_row(
                                        img,
                                        color,
                                        aligned_label(
                                            caption,
                                            if compact { 12. } else { 14. },
                                            color,
                                        ),
                                    )
                                    .id(name)
                                    .cursor_pointer()
                                    .px_3()
                                    .h(px(38.))
                                    .when(compact, |s| {
                                        s.flex_col().justify_center().px_0().gap_1().h(px(52.))
                                    })
                                    .rounded_md()
                                    .when(active, |s| s.bg(rgb(SEL)))
                                    .when(!active, |s| s.hover(|s| s.bg(rgb(SURFACE))))
                                    .on_click(cx.listener(
                                        move |t, _, w, c| {
                                            if !active {
                                                t.open(Panel::Settings(tab), w, c);
                                                c.notify()
                                            }
                                        },
                                    ))
                                }),
                            ),
                    )
                    .child(
                        div()
                            .w(px(1.))
                            .bg(rgb(LINE))
                            .flex_shrink_0()
                            .h_full(),
                    )
                    .child(
                        div()
                            .id(("settings-page", current as usize))
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_y_scroll()
                            .child(match current {
                                SettingsTab::General => self.general(cx),
                                SettingsTab::Voice => self.voice_settings(cx),
                                SettingsTab::About => Self::about(),
                            }),
                    ),
            ),
            Panel::Server | Panel::Edit(_) | Panel::New(_) => {
                card.child(self.edit_form(p == Panel::Server, cx))
            }
            Panel::Move(i) => card.child(
                col()
                    .id("dest")
                    .max_h(px(310.))
                    .overflow_y_scroll()
                    .gap_1()
                    .children(
                        self.move_destinations(i)
                            .map(|r| {
                                let id = r.id;
                                button(
                                    cx,
                                    ("dest", id as usize),
                                    "room",
                                    r.name.clone(),
                                    SECOND,
                                    move |this, _, _| {
                                        this.send(Command::Move(i, id));
                                        this.panel = None;
                                    },
                                )
                                .justify_start()
                            }),
                    ),
            ),
            Panel::Kick(i) => card.child(label(
                {
                    let name = self.world.user(i).map_or("", |u| u.name.as_str());
                    if i18n::english() {format!("Kick “{name}” from the server?")} else {format!("确定移出「{name}」？")}
                },
                14.,
                SECOND,
            )),
            Panel::DeleteBookmark(editor) => {
                let name = editor
                    .index()
                    .and_then(|i| self.prefs.bookmarks.get(i))
                    .map_or("", |mark| mark.name.as_str());
                card.child(label(if i18n::english() {format!("Delete bookmark “{name}”?")} else {format!("确定删除书签「{name}」？")}, 14., SECOND))
            }
            Panel::Delete(i) => card.child(label(
                {
                    let name = self.world.room(i).map_or("", |r| r.name.as_str());
                    if i18n::english() {format!("Delete “{name}”? Members will return to the waiting area and subchannels will move up one level.")} else {format!("确定删除「{name}」？频道内成员将返回等候区，子频道会移到上一级。")}
                },
                14.,
                SECOND,
            )),
            _ => card.child(Input::new(&self.edit).h(px(37.))),
        };
        if !matches!(
            p,
            Panel::Move(_) | Panel::Mode | Panel::Bookmarks | Panel::Details | Panel::Avatar(_)
        ) {
            card = card.child(
                row()
                    .justify_end()
                    .gap_2()
                    .when_some(
                        match p {
                            Panel::BookmarkForm(editor) if editor.index().is_some() => Some(editor),
                            _ => None,
                        },
                        |s, editor| {
                            s.child(button(
                                cx,
                                "delete-bookmark",
                                "trash",
                                tr("删除书签"),
                                RED,
                                move |this, w, cx| this.open(Panel::DeleteBookmark(editor), w, cx),
                            ))
                            .child(spacer())
                        },
                    )
                    .when(!is_settings, |s| {
                        s.child(button(
                            cx,
                            "cancel",
                            "",
                            tr("取消"),
                            SECOND,
                            Self::finish_editor,
                        ))
                    })
                    .child(button(
                        cx,
                        "ok",
                        "",
                        if is_settings {
                            tr("完成")
                        } else if matches!(p, Panel::BookmarkForm(_)) {
                            tr("保存")
                        } else if matches!(p, Panel::DeleteBookmark(_)) {
                            tr("删除")
                        } else if matches!(p, Panel::Join(_)) && self.pending_join.is_some() {
                            tr("验证中")
                        } else {
                            tr("确认")
                        },
                        if matches!(
                            p,
                            Panel::Delete(_) | Panel::DeleteBookmark(_) | Panel::Kick(_)
                        ) {
                            RED
                        } else {
                            ACCENT
                        },
                        move |this, w, cx| {
                            if is_settings {
                                this.close_panel(w)
                            } else {
                                this.confirm(w, cx)
                            }
                        },
                    )),
            );
        }
        row()
            .absolute()
            .inset_0()
            .top(px(TITLE_HEIGHT))
            .occlude()
            .bg(rgba(0x030712aa))
            .justify_center()
            .child(
                div()
                    .id("dialog-scroll")
                    .max_h(relative(0.97))
                    .overflow_y_scroll()
                    .child(card),
            )
    }
}
// Keep scrolling and chat layout independent of avatar and speaking animation frames.
pub(super) struct Messages(pub(super) WeakEntity<Client>);

impl Render for Messages {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(client) = self.0.upgrade() else {
            return div().into_any_element();
        };
        client
            .read(cx)
            .message_list(w.viewport_size().width < px(COMPACT_WIDTH))
            .into_any_element()
    }
}

impl Render for Client {
    fn render(&mut self, w: &mut Window, cx: &mut Ctx) -> impl IntoElement {
        self.avatars.animate(w);
        if !self.speaking.is_empty() {
            let phase = (self.snapshot_at.elapsed().as_millis() % 800) as f32
                * std::f32::consts::TAU
                / 800.;
            self.wave_heights =
                std::array::from_fn(|i| 0.55 + 0.35 * (phase + i as f32 * 1.5).sin());
        }
        let width = w.viewport_size().width;
        let compact = width < px(COMPACT_WIDTH);
        col()
            .relative()
            .size_full()
            .track_focus(&self.focus)
            .font_family("Microsoft YaHei UI")
            .text_size(px(14.))
            .text_color(rgb(FG))
            .bg(rgb(BASE))
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "escape" {
                    this.menu = None;
                    if this.devices_open.take().is_none() {
                        this.close_panel(w);
                    }
                    cx.notify()
                }
            }))
            .child(self.title_bar(w, cx))
            .child(self.toolbar(compact, cx))
            .when(self.id == 0, |s| s.child(self.login(compact, cx)))
            .when(self.id != 0, |s| {
                // The vertical split only controls height. Its width must not
                // depend on the active tab's messages or the current draft.
                let top = if compact {
                    self.tree(true, cx).w(width).into_any_element()
                } else {
                    h_resizable("top-split")
                        .child(
                            resizable_panel()
                                .size(px(345.))
                                .size_range(px(205.)..px(1000.))
                                .child(self.tree(false, cx)),
                        )
                        .child(
                            resizable_panel()
                                .size_range(px(445.)..px(10000.))
                                .child(self.details(cx)),
                        )
                        .into_any_element()
                };
                s.child(
                    div().w(width).flex_1().min_h_0().child(
                        v_resizable(if compact {
                            "compact-split"
                        } else {
                            "main-split"
                        })
                        .child(
                            resizable_panel()
                                .size_range(px(190.)..px(10000.))
                                .child(top),
                        )
                        .child(
                            resizable_panel()
                                .size(px(if compact { 194. } else { 248. }))
                                .size_range(px(155.)..px(10000.))
                                .child(self.chat(width, cx)),
                        ),
                    ),
                )
            })
            .child(self.footer(compact, cx))
            .when_some(self.menu, |s, (p, target)| {
                s.child(
                    anchored()
                        .position(p)
                        .snap_to_window_with_margin(px(8.))
                        .child(self.context(target, cx)),
                )
            })
            .when_some(self.panel, |s, p| s.child(self.dialog(p, width, cx)))
    }
}

#[cfg(test)]
mod tests {
    use super::TreeIndex;
    use sonora::{State, User};

    #[test]
    fn watch_only_other_members_with_visible_details() {
        use super::{COMPACT_WIDTH, Panel, Pick, watched_member};
        use gpui::px;
        let other = Pick::Person(2);
        let details = Some(Panel::Details);
        assert_eq!(watched_member(px(400.), None, other, 1), None);
        assert_eq!(watched_member(px(400.), details, other, 1), Some(2));
        assert_eq!(
            watched_member(px(400.), Some(Panel::Avatar(2)), other, 1),
            None
        );
        let wide = px(COMPACT_WIDTH);
        assert_eq!(watched_member(wide, None, other, 1), Some(2));
        assert_eq!(watched_member(wide, details, Pick::Person(1), 1), None);
        assert_eq!(watched_member(wide, None, Pick::Room(2), 1), None);
    }

    #[test]
    fn refresh_only_visible_clocks_and_selected_member_metrics() {
        use super::{Pick, connection_changed};
        let before = sonora::Network {
            id: 2,
            seconds: 7,
            ..Default::default()
        };
        let mut after = before;
        after.quality.ms = Some(28);
        let refresh = |details| connection_changed(details, 1, true, Some(before), Some(after));
        assert!(!refresh(None));
        assert!(!refresh(Some(Pick::Room(2))));
        assert!(!refresh(Some(Pick::Person(3))));
        for pick in [Pick::Server, Pick::None, Pick::Person(1), Pick::Person(2)] {
            assert!(refresh(Some(pick)));
            assert!(!connection_changed(
                Some(pick),
                1,
                false,
                Some(before),
                Some(before)
            ));
        }
        let other = Some(Pick::Person(2));
        assert!(connection_changed(
            other,
            1,
            false,
            Some(before),
            Some(after)
        ));
        after = before;
        after.seconds += 1;
        assert!(connection_changed(
            other,
            1,
            false,
            Some(before),
            Some(after)
        ));
        assert!(connection_changed(other, 1, false, Some(before), None));
    }

    #[test]
    fn delay_and_loss_have_independent_thresholds_and_placeholders() {
        use super::{DIM, GOLD, MINT, RED, quality_colors, quality_text};
        use sonora::Quality;
        let colors = |ms, loss_tenths| quality_colors(Quality { ms, loss_tenths });
        assert_eq!(colors(Some(50), Some(30)), (MINT, RED));
        assert_eq!(colors(Some(51), Some(9)), (GOLD, MINT));
        assert_eq!(colors(Some(100), Some(10)), (GOLD, GOLD));
        assert_eq!(colors(Some(101), Some(29)), (RED, GOLD));
        assert_eq!(colors(None, Some(0)), (DIM, MINT));
        assert_eq!(colors(Some(0), None), (MINT, DIM));
        let missing = quality_text(Quality::default());
        assert_eq!(missing.0, "—");
        assert!(missing.1.ends_with(" —"));
        let valid = quality_text(Quality {
            ms: Some(0),
            loss_tenths: Some(0),
        });
        assert_eq!(valid.0, "0 ms");
        assert!(valid.1.ends_with(" 0.0%"));
    }

    #[test]
    fn tree_cache_distinguishes_structure_from_display_updates() {
        use sonora::{Change, Room};
        let mut state = State::default();
        let mut room = Room {
            id: 1,
            name: "Lobby".into(),
            parent: None,
            topic: String::new(),
            limit: 0,
            locked: false,
            bitrate: sonora::DEFAULT_BITRATE,
        };
        assert!(TreeIndex::affected_by(
            &state,
            &Change::RoomSaved(room.clone())
        ));
        state.rooms.push(room.clone());
        room.name = "New name".into();
        let update = Change::RoomSaved(room.clone());
        let mut tree = TreeIndex::new(&state, 8);
        assert!(!TreeIndex::affected_by(&state, &update));
        state.apply(update).unwrap();
        assert_eq!(state.rooms[tree.rooms[&None][0]].name, "New name");
        room.parent = Some(2);
        for change in [
            Change::RoomSaved(room),
            Change::RoomDeleted(1),
            Change::RoomReordered {
                id: 1,
                target: 2,
                after: false,
            },
            Change::Moved {
                id: 8,
                room: 1,
                bitrate: 64,
            },
            Change::Left(8),
        ] {
            assert!(TreeIndex::affected_by(&state, &change));
        }
        assert!(!TreeIndex::affected_by(
            &state,
            &Change::Status {
                id: 8,
                muted: true,
                deaf: false
            }
        ));
        tree.set_blocked(8, true);
        assert!(tree.blocked.contains(&8));
        tree.set_blocked(8, false);
        assert!(tree.blocked.is_empty());
    }

    #[test]
    fn tree_keeps_sibling_and_member_order_after_moves() {
        let mut state = State::default();
        for (id, parent) in [(9, None), (4, Some(9)), (1, None), (2, Some(9))] {
            state.rooms.push(sonora::Room {
                id,
                parent,
                name: id.to_string(),
                topic: String::new(),
                limit: 0,
                locked: false,
                bitrate: sonora::DEFAULT_BITRATE,
            });
        }
        for (id, room) in [(8, 4), (7, 0), (3, 4)] {
            state.users.push(User {
                id,
                room,
                name: id.to_string(),
                identity: id.to_string(),
                avatar: None,
                ip: None,
                muted: false,
                deaf: false,
                admin: id == 8,
            });
        }
        let tree = TreeIndex::new(&state, 8);
        assert_eq!((tree.current, tree.admin), (4, true));
        assert_eq!(
            tree.rooms[&None]
                .iter()
                .map(|&i| state.rooms[i].id)
                .collect::<Vec<_>>(),
            [9, 1]
        );
        assert_eq!(
            tree.rooms[&Some(9)]
                .iter()
                .map(|&i| state.rooms[i].id)
                .collect::<Vec<_>>(),
            [4, 2]
        );
        assert_eq!(
            tree.members[&4]
                .iter()
                .map(|&i| state.users[i].id)
                .collect::<Vec<_>>(),
            [8, 3]
        );
        assert_eq!(state.users[tree.members[&0][0]].id, 7);
        sonora::reorder_rooms(&mut state.rooms, 2, 4, false).unwrap();
        state.users[0].room = 0;
        let tree = TreeIndex::new(&state, 8);
        assert_eq!(tree.current, 0);
        assert_eq!(state.rooms[tree.rooms[&Some(9)][0]].id, 2);
        assert_eq!(state.users[tree.members[&4][0]].id, 3);
    }
}
