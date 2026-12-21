use super::*;

pub(super) struct Station {
    poster: Picture,
    pub(super) horizon: Picture,
}

pub(super) fn entrance() -> Animation {
    Animation::new(Duration::from_millis(300)).with_easing(ease_out_quint())
}

impl Station {
    pub(super) fn new() -> Self {
        let scene = image::load_from_memory(include_bytes!("../../../server/src/web/station.jpg"))
            .expect("embedded station artwork");
        let horizon = image::load_from_memory(include_bytes!("../../../assets/dusk.png"))
            .expect("embedded dusk artwork");
        Self {
            poster: picture(scene),
            horizon: picture(horizon),
        }
    }

    pub(super) fn banner(&self, title: String, caption: String) -> Div {
        col()
            .relative()
            .w_full()
            .h(px(108.))
            .flex_shrink_0()
            .overflow_hidden()
            .rounded(px(18.))
            .child(
                img(self.horizon.clone())
                    .absolute()
                    .size_full()
                    .rounded(px(18.))
                    .object_fit(ObjectFit::Cover),
            )
            .child(
                col()
                    .relative()
                    .size_full()
                    .justify_center()
                    .px(px(24.))
                    .gap(px(3.))
                    .rounded(px(18.))
                    .bg(linear_gradient(
                        90.,
                        linear_color_stop(rgba(0x111442f5), 0.),
                        linear_color_stop(rgba(0x20205033), 1.),
                    ))
                    .child(bold(title, 24., WHITE).truncate())
                    .child(text(caption, 13., 0xe8ebff).truncate()),
            )
    }

    fn poster(&self, side: f32) -> Div {
        let mut hero = col()
            .size(px(side))
            .relative()
            .rounded(px(22.))
            .overflow_hidden()
            .child(
                img(self.poster.clone())
                    .absolute()
                    .size_full()
                    .rounded(px(22.)),
            );
        // Keep the two rings centered on the tower light as the window resizes.
        for i in 0usize..2 {
            hero = hero.child(
                div()
                    .absolute()
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(0xffcfcb))
                    .with_animation(
                        ("beacon", i),
                        Animation::new(Duration::from_secs(4))
                            .repeat()
                            .with_max_fps(24.),
                        move |ring, t| {
                            let phase = (t + i as f32 * 0.84).fract();
                            let radius = 4. + side * 0.105 * (1. - (1. - phase).powi(2));
                            ring.left(px(side * 0.761 - radius))
                                .top(px(side * 0.279 - radius))
                                .size(px(radius * 2.))
                                .opacity((1. - phase).powi(2) * 0.9)
                        },
                    ),
            );
        }
        let pad = side * 0.075;
        let title = side * 0.08;
        hero.child(
            col()
                .relative()
                .size_full()
                .p(px(pad))
                .child(
                    row()
                        .gap(px(10.))
                        .child(
                            row()
                                .size(px(36.))
                                .justify_center()
                                .rounded(px(11.))
                                .bg(rgb(PRIMARY))
                                .child(bars(WHITE)),
                        )
                        .child(bold("4dm", 26., WHITE)),
                )
                .child(
                    col()
                        .mt(px(pad))
                        .gap(px(2.))
                        .child(bold("好久不见，", title, WHITE).line_height(px(title * 1.18)))
                        .child(bold("进来聊聊。", title, WHITE).line_height(px(title * 1.18)))
                        .child(text("从一条消息，到一场深夜长谈。", 14., WHITE).mt(px(9.)))
                        .with_animation("poster-title", entrance(), |title, t| {
                            title.relative().top(px((1. - t) * 14.)).opacity(t)
                        }),
                )
                .child(fill())
                .child(
                    row()
                        .gap(px(10.))
                        .child(bars(WHITE))
                        .child(bold("湖畔电台", 13., WHITE)),
                ),
        )
    }

    pub(super) fn cover(&self, form: Div, size: Size<Pixels>, page: Page) -> Div {
        let side = (f32::from(size.width) - 496.)
            .min(f32::from(size.height) - 100.)
            .clamp(440., 580.);
        col()
            .size_full()
            .items_center()
            .justify_center()
            .bg(linear_gradient(
                140.,
                linear_color_stop(rgb(0x262550), 0.),
                linear_color_stop(rgb(0x0e1124), 1.),
            ))
            .child(
                row()
                    .rounded(px(32.))
                    .p(px(12.))
                    .bg(rgb(PANEL))
                    .border_1()
                    .border_color(rgb(EDGE))
                    .child(self.poster(side))
                    .child(
                        div()
                            .id("signin-scroll")
                            .w(px(440.))
                            .max_h(px(side))
                            .overflow_y_scroll()
                            .px(px(34.))
                            .child(form.with_animation(
                                ("auth-page", page as usize),
                                entrance(),
                                |form, t| form.relative().top(px((1. - t) * 9.)).opacity(t),
                            )),
                    ),
            )
    }
}

impl Desk {
    pub(super) fn overview(&self, actions: Div, cx: &mut Context<Self>) -> Div {
        let now = jiff::Zoned::now();
        let hello = match now.hour() {
            5..=10 => "早上好",
            11..=13 => "中午好",
            14..=17 => "下午好",
            _ => "晚上好",
        };
        let name = st(&self.user, "name");
        let summary = col()
            .relative()
            .h(px(234.))
            .mx(px(28.))
            .mt(px(22.))
            .flex_shrink_0()
            .child(
                img(self.station.horizon.clone())
                    .absolute()
                    .size_full()
                    .rounded(px(22.))
                    .object_fit(ObjectFit::Cover),
            )
            .child(
                col()
                    .relative()
                    .size_full()
                    .px(px(28.))
                    .py(px(22.))
                    .rounded(px(22.))
                    .bg(linear_gradient(
                        99.,
                        linear_color_stop(rgba(0x14133aff), 0.),
                        linear_color_stop(rgba(0x2c195722), 1.),
                    ))
                    .child(
                        row()
                            .gap(px(9.))
                            .child(icon("audio-lines", 17., WHITE))
                            .child(text(
                                now.strftime("%Y 年 %m 月 %d 日").to_string(),
                                13.,
                                WHITE,
                            )),
                    )
                    .child(
                        bold(format!("{hello}，{name}"), 34., WHITE)
                            .mt(px(4.))
                            .truncate()
                            .with_animation("greeting", entrance(), |title, t| {
                                title.relative().top(px(10. * (1. - t))).opacity(t)
                            }),
                    )
                    .child(fill())
                    .child(actions),
            );
        let friends = &self.data.friends;
        let unread_count: Id = self.data.servers.iter().chain(friends).map(unread).sum();
        let stats = [
            ("社区", "users", self.data.servers.len() as Id),
            (
                "好友",
                "user",
                friends.iter().filter(|f| f["status"] == "friend").count() as Id,
            ),
            (
                "好友申请",
                "user-plus",
                friends.iter().filter(|f| f["status"] == "incoming").count() as Id,
            ),
            ("未读消息", "inbox", unread_count),
        ];
        let mut strip = row().mx(px(28.)).py(px(18.)).gap(px(13.)).flex_shrink_0();
        for (i, (label, glyph, count)) in stats.into_iter().enumerate() {
            let stat = col()
                .w_full()
                .relative()
                .p(px(16.))
                .rounded(px(15.))
                .border_1()
                .border_color(rgb(EDGE))
                .bg(linear_gradient(
                    125.,
                    linear_color_stop(rgb(PANEL).blend(rgb(COLORS[i]).opacity(0.075)), 0.),
                    linear_color_stop(rgb(PANEL), 1.),
                ))
                .gap(px(4.))
                .child(
                    row()
                        .gap(px(7.))
                        .child(icon(glyph, 15., COLORS[i]))
                        .child(text(label, 13., LIGHT)),
                )
                .child(div().h(px(40.)).with_animation(
                    ("stat", i),
                    Animation::new(Duration::from_millis(850)),
                    move |n, t| {
                        let p = ((t - i as f32 * 0.06) / 0.8).clamp(0., 1.);
                        let value = (count as f64 * (1. - (1. - p as f64).powi(3))).round() as Id;
                        n.child(bold(value.to_string(), 29., WHITE))
                    },
                ));
            strip = if i == 3 && self.inbox.enabled {
                strip.child(
                    button("overview-unread")
                        .flex_1()
                        .justify_start()
                        .child(stat.child(
                            div().absolute().right(px(15.)).top(px(16.)).child(icon(
                                "arrow-up-right",
                                16.,
                                SOFT,
                            )),
                        ))
                        .on_click(cx.listener(|s, _, w, cx| s.open_inbox(Some(1), w, cx))),
                )
            } else {
                strip.child(fill().child(stat))
            };
        }
        col().flex_shrink_0().child(summary).child(strip)
    }
}
