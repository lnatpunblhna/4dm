//! Time-based transitions shared by settings and the inbox.
use super::*;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Art {
    Orbit,
    Mixer([u16; 3]),
    Wave,
    Keys,
    Network,
    Layers,
    Bloom,
}

#[derive(Clone, Copy)]
pub(super) struct Scene {
    pub title: &'static str,
    pub caption: &'static str,
    pub icon: &'static str,
    pub color: u32,
    pub art: Art,
}

impl Scene {
    pub const fn new(
        title: &'static str,
        caption: &'static str,
        icon: &'static str,
        color: u32,
        art: Art,
    ) -> Self {
        Self {
            title,
            caption,
            icon,
            color,
            art,
        }
    }
}

fn ease(t: f32) -> f32 {
    1. - (1. - t.clamp(0., 1.)).powi(3)
}

struct Transition {
    scene: Scene,
    outgoing: Option<Scene>,
    start: Instant,
    from: Rgba,
    from_row: f32,
}

#[derive(Default)]
pub(super) struct Motion {
    transition: Option<Transition>,
    pub row: f32,
    color: Rgba,
    elapsed: f32,
}

impl Motion {
    // Retarget from the last painted color and cursor, even during a rapid switch.
    pub fn frame(
        &mut self,
        target: Option<(usize, Scene)>,
        win: &mut Window,
        cx: &mut Context<Desk>,
    ) {
        let Some((row, scene)) = target else {
            self.transition = None;
            return;
        };
        if self
            .transition
            .as_ref()
            .is_none_or(|t| t.scene.title != scene.title)
        {
            if self.transition.is_none() {
                self.color = rgb(PANEL);
                self.row = row as f32;
            }
            self.transition = Some(Transition {
                scene,
                outgoing: self.transition.as_ref().map(|t| t.scene),
                start: Instant::now(),
                from: self.color,
                from_row: self.row,
            });
        }
        let change = self.transition.as_mut().unwrap();
        // Volume changes update the artwork without restarting the transition.
        change.scene = scene;
        self.elapsed = if cx.reduce_motion() {
            1.
        } else {
            change.start.elapsed().as_secs_f32()
        };
        self.color = change
            .from
            .blend(rgb(scene.color).opacity(ease(self.elapsed / 0.48)));
        self.row = change.from_row + (row as f32 - change.from_row) * ease(self.elapsed / 0.27);
        if self.elapsed < 0.81 {
            cx.on_next_frame(win, |_, _, cx| cx.notify());
        }
    }

    pub fn art(&self, art: Art) -> Div {
        illustration(art, self.elapsed)
    }
    pub fn mixer(&self, volumes: [u16; 3]) -> Div {
        illustration(Art::Mixer(volumes), self.elapsed)
    }
    pub fn enter(&self, node: Div, delay: f32) -> Div {
        let t = ease((self.elapsed - delay) / 0.36);
        node.relative().top(px((1. - t) * 12.)).opacity(t)
    }

    pub fn hero(&self, scene: Scene, section: &'static str, compact: bool) -> Div {
        let handoff = ease(self.elapsed / 0.17);
        let previous = self.transition.as_ref().and_then(|t| t.outgoing);
        let height = if compact { 118. } else { 174. };
        let mut card = div()
            .relative()
            .w_full()
            .h(px(height))
            .flex_shrink_0()
            .rounded(px(21.))
            .overflow_hidden()
            .bg(linear_gradient(
                112.,
                linear_color_stop(self.color.blend(rgba(0x100c344a)), 0.),
                linear_color_stop(self.color, 1.),
            ));
        if handoff < 1.
            && let Some(old) = previous
        {
            card = card.child(
                hero_layer(old, section, compact, 1.)
                    .top(px(-9. * handoff))
                    .opacity(1. - handoff),
            );
        }
        card.child(hero_layer(scene, section, compact, self.elapsed))
    }
}

fn hero_layer(scene: Scene, section: &'static str, compact: bool, elapsed: f32) -> Div {
    let reveal = |node: Div, delay: f32| {
        let t = ease((elapsed - delay) / 0.32);
        node.relative().top(px(12. * (1. - t))).opacity(t)
    };
    let copy = col()
        .min_w_0()
        .flex_1()
        .gap(px(if compact { 1. } else { 6. }))
        .child(reveal(
            row()
                .gap(px(8.))
                .child(icon(scene.icon, 15., WHITE))
                .child(bold(section, 12., WHITE)),
            0.,
        ))
        .child(reveal(
            bold(scene.title, if compact { 25. } else { 34. }, WHITE).truncate(),
            0.035,
        ))
        .child(reveal(text(scene.caption, 13., 0xf3f1ff).truncate(), 0.075));
    row()
        .absolute()
        .inset_0()
        .px(px(28.))
        .child(copy)
        .child(illustration(scene.art, elapsed))
}

// A light halftone halo follows the artwork. Paint directly rather than laying
// out hundreds of individual dots for each animation frame.
fn halo(t: f32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let center = bounds.center();
            for j in -7..=7 {
                for i in -12..=12 {
                    let x = i as f32 * 10. + (j % 2) as f32 * 5.;
                    let y = j as f32 * 9.;
                    let distance = (x * x * 0.42 + y * y).sqrt();
                    let f = (1. - (distance - 53. * t).abs() / 28.).max(0.) * t;
                    if f < 0.06 {
                        continue;
                    }
                    let r = px(0.55 + 0.85 * f);
                    let pos = center + point(px(x) - r, px(y) - r);
                    window.paint_quad(quad(
                        Bounds::new(pos, size(r * 2., r * 2.)),
                        r,
                        rgb(0xffffff).opacity(f * 0.26),
                        px(0.),
                        rgba(0),
                        Default::default(),
                    ));
                }
            }
        },
    )
    .absolute()
    .size_full()
}

pub(super) const LEVEL_COLORS: [u32; 3] = [0xffcb85, 0xf6a8d1, 0x81ebdc];

// All coordinates are local to the right-hand 210 x 116 area.
fn disk(x: f32, y: f32, r: f32, c: Rgba) -> Div {
    div()
        .absolute()
        .left(px(x - r))
        .top(px(y - r))
        .size(px(2. * r))
        .rounded_full()
        .bg(c)
}
fn ring(x: f32, y: f32, r: f32) -> Div {
    disk(x, y, r, rgba(0))
        .border_1()
        .border_color(rgba(0xffffff40))
}

fn illustration(art: Art, elapsed: f32) -> Div {
    let mut field = div().relative().flex_shrink_0().w(px(210.)).h(px(116.));
    let colors = [0xffdc91, 0xff9eb6, 0x93f3de, 0xbec4ff, 0xffffff];
    let at = |i: usize| ease((elapsed - 0.026 * i as f32) / 0.52);
    let t = at(0);
    field = field.child(halo(at(5)));
    match art {
        Art::Bloom => {
            for (i, color) in [0xffdc91, 0xf5a3d6, 0xb0a4ff].into_iter().enumerate() {
                let p = at(i * 4);
                let theta = i as f32 * std::f32::consts::TAU / 3. - 1.57 - (1. - p) * 1.6;
                let x = 105. + theta.cos() * 22. * p;
                let y = 58. + theta.sin() * 22. * p;
                field = field.child(disk(x, y, 33. * p, rgb(color).opacity(0.77)));
            }
        }
        Art::Network => {
            for i in 0..6 {
                let phase = at(2 * i);
                let angle = i as f32 * std::f32::consts::TAU / 6. - 0.12;
                let path = |p: f32| {
                    let a = angle - 0.75 * (1. - p);
                    (105. + p * 90. * a.cos(), 58. + p * 51. * a.sin())
                };
                for j in 1..15 {
                    let (x, y) = path(phase * j as f32 / 15.);
                    field = field.child(disk(x, y, 1., rgba(0xffffff99)));
                }
                let (x, y) = path(phase);
                field = field.child(disk(
                    x,
                    y,
                    (4. + (i % 3) as f32 * 1.5) * phase,
                    rgb(colors[i % 5]),
                ));
            }
            field = field
                .child(ring(105., 58., 24. * t))
                .child(disk(105., 58., 13. * t, rgb(WHITE)))
                .child(disk(105., 58., 5. * t, rgb(0x943e33)));
        }
        Art::Orbit => {
            for i in 0..3 {
                let r = (i as f32 + 1.) * 18. * at(i);
                field = field.child(ring(105., 58., r));
            }
            for i in 0..9 {
                let p = at(i);
                let angle = 2.4 * i as f32 - (1. - p) * 2.1;
                let radius = (i % 3 + 1) as f32 * 18. * p;
                let x = radius * angle.cos();
                let y = radius * angle.sin();
                field = field.child(disk(
                    105. + x,
                    58. + y,
                    (3. + (i % 4) as f32) * p,
                    rgb(colors[i % 5]),
                ));
            }
            field = field
                .child(disk(105., 58., 10. * t, rgb(WHITE)))
                .child(disk(105., 58., 4. * t, rgb(0x28244b)));
        }
        Art::Mixer(levels) => {
            for (i, value) in levels.into_iter().enumerate() {
                let stop = f32::from(value.min(200)) / 200.;
                let y = 26. + i as f32 * 32.;
                let p = at(i * 3);
                let color = rgb(LEVEL_COLORS[i]);
                field = field.child(
                    div()
                        .absolute()
                        .top(px(y - 2.))
                        .left(px(17.))
                        .h(px(4.))
                        .w(px(176.))
                        .rounded_full()
                        .bg(rgba(0xffffff38))
                        .with_spring(
                            ("mixer-level", i),
                            SpringAnimation::new(SpringConfig::new(610., 48., 1.))
                                .to(stop)
                                .with_epsilon(0.001),
                            move |track, level| {
                                let w = 176. * level.clamp(0., 1.) * p;
                                track
                                    .child(div().h_full().w(px(w)).rounded_full().bg(color))
                                    .child(disk(w, 2., 13. * p, color.opacity(0.2)))
                                    .child(disk(w, 2., 8. * p, rgb(WHITE)))
                                    .child(disk(w, 2., 3. * p, rgb(0x272143)))
                            },
                        ),
                );
            }
        }
        Art::Keys => {
            for i in 0..18 {
                let p = at(i % 6 + i / 6);
                let active = matches!(i, 2 | 8 | 9 | 13);
                let on = if active {
                    ease((elapsed - 0.16 - (i % 4) as f32 * 0.105) / 0.25)
                } else {
                    0.
                };
                field = field.child(
                    div()
                        .absolute()
                        .left(px((i % 6) as f32 * 33. + (i / 6) as f32 * 5.))
                        .top(px(14.
                            + (i / 6) as f32 * 32.
                            + (1. - p) * 10.
                            + 3. * (on * std::f32::consts::PI).sin()))
                        .size(px(28.))
                        .rounded(px(7.))
                        .opacity(p)
                        .bg(rgba(0xffffff29).blend(rgb(colors[i % 5]).opacity(on)))
                        .when(active, |key| {
                            key.child(disk(14., 14., 2.6, rgba(0x45265bab)))
                        }),
                );
            }
        }
        Art::Wave => {
            for i in 0..31 {
                let x = i as f32 - 15.;
                let p = at((x.abs() * 0.65) as usize);
                let h =
                    5. + (0.65 * x + 0.9 + 4. * (1. - p)).sin().abs() * (47. - 2.6 * x.abs()) * p;
                field = field.child(
                    div()
                        .absolute()
                        .left(px(103. + x * 6.5))
                        .top(px(58. - h))
                        .w(px(4.))
                        .h(px(h * 2.))
                        .rounded_full()
                        .bg(rgb(0xffb08e).blend(rgb(0xffefdb).opacity(p * (1. - x.abs() / 16.)))),
                );
            }
        }
        Art::Layers => {
            for (i, &color) in colors.iter().take(4).enumerate() {
                let p = at(i * 3);
                let offset = (i as f32 - 1.5) * p;
                field = field.child(
                    div()
                        .absolute()
                        .left(px(62. + offset * 35.))
                        .top(px(22. - offset * 10.))
                        .w(px(88.))
                        .h(px(72.))
                        .rounded(px(14.))
                        .border_1()
                        .border_color(rgba(0xffffff70))
                        .bg(rgb(color).opacity(0.65))
                        .opacity(p)
                        .child(disk(22., 22., 6., rgba(0xffffffce))),
                );
            }
        }
    }
    field.opacity(t)
}

#[cfg(test)]
mod tests {
    use super::ease;
    #[test]
    fn stages_are_bounded_and_settle() {
        assert_eq!(ease(-0.1), 0.);
        assert!(ease(0.5) > 0.5);
        assert_eq!(ease(1.1), 1.);
    }
}
