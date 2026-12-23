use gpui::{
    Animation, AnimationExt, AnyView, App, BoxShadow, Context, DispatchPhase, MouseButton,
    MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent, Pixels, Render, WeakEntity,
    Window, canvas, div, ease_out_quint, prelude::*, px, svg,
};

use super::{
    navigation::Route,
    shell::{Navigate, WorkspaceAction, WorkspaceView},
};
use crate::ui::a11y::Accessible;
use crate::ui::theme::{Theme, radius, theme};

pub(super) const CHROME_BUTTON_SIZE: f32 = 28.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Drawer {
    Closed { held: bool },
    Peek,
    Pinned { pressed: bool },
}

impl Default for Drawer {
    fn default() -> Self {
        Self::Closed { held: false }
    }
}

impl Drawer {
    pub(super) fn is_open(self) -> bool {
        !matches!(self, Self::Closed { .. })
    }

    fn clicked(self, pointer: bool) -> Self {
        match self {
            Self::Pinned { pressed: true } if pointer => Self::Pinned { pressed: false },
            Self::Pinned { .. } => Self::Closed { held: pointer },
            Self::Closed { .. } | Self::Peek => Self::Pinned { pressed: false },
        }
    }
}

fn chrome_button(id: &'static str, icon: &'static str, colors: Theme) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .group(id)
        .relative()
        .size(px(CHROME_BUTTON_SIZE))
        .rounded(radius::FULL)
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|style| style.bg(colors.accent))
        .child(
            svg()
                .path(icon)
                .size(px(16.))
                .text_color(colors.muted_foreground)
                .group_hover(id, |style| style.text_color(colors.foreground)),
        )
}

pub(crate) fn nav_item(
    id: impl Into<gpui::ElementId>,
    active: bool,
    colors: Theme,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .h(px(28.))
        .px_2()
        .flex()
        .items_center()
        .gap_2()
        .rounded(radius::FULL)
        .text_size(px(13.))
        .line_height(px(20.))
        .text_color(if active {
            colors.foreground
        } else {
            colors.muted_foreground
        })
        .cursor_pointer()
        .when(active, |row| {
            row.bg(colors.sidebar_accent)
                .font_weight(crate::ui::theme::MEDIUM)
        })
        .when(!active, |row| {
            row.hover(|style| {
                style
                    .bg(colors.sidebar_accent.opacity(0.5))
                    .text_color(colors.foreground)
            })
        })
}

impl WorkspaceView {
    pub fn sidebar_expanded(&self) -> bool {
        self.current_route().custom_sidebar() || self.drawer.is_open()
    }

    pub fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        let drawer = if self.drawer.is_open() {
            Drawer::Closed { held: false }
        } else {
            Drawer::Pinned { pressed: false }
        };
        self.set_drawer(drawer, cx);
    }

    pub(super) fn close_drawer(&mut self, cx: &mut Context<Self>) {
        self.set_drawer(Drawer::Closed { held: false }, cx);
    }

    fn click_drawer_toggle(&mut self, pointer: bool, cx: &mut Context<Self>) {
        self.set_drawer(self.drawer.clicked(pointer), cx);
    }

    fn hover_drawer_toggle(&mut self, hovered: bool, cx: &mut Context<Self>) {
        if !hovered && self.drawer == (Drawer::Closed { held: true }) {
            self.drawer = Drawer::Closed { held: false };
        }
        if hovered && self.drawer == (Drawer::Closed { held: false }) && !cx.has_active_drag() {
            self.set_drawer(Drawer::Peek, cx);
        }
    }

    fn leave_drawer(&mut self, cx: &mut Context<Self>) {
        if self.drawer == Drawer::Peek {
            self.close_drawer(cx);
        }
    }

    fn press_drawer(&mut self, cx: &mut Context<Self>) {
        let pressed = self.drawer == Drawer::Peek;
        if self.drawer.is_open() {
            self.set_drawer(Drawer::Pinned { pressed }, cx);
        }
    }

    fn set_drawer(&mut self, drawer: Drawer, cx: &mut Context<Self>) {
        if self.current_route().custom_sidebar() && drawer.is_open() {
            return;
        }
        if self.drawer == drawer {
            return;
        }
        if self.drawer.is_open() != drawer.is_open() {
            self.drawer_press_inside = false;
            cx.emit(WorkspaceAction::SidebarChanged);
        }
        self.drawer = drawer;
        cx.notify();
    }

    pub(crate) fn toolbar_leading(
        &self,
        in_drawer: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let colors = theme(window);
        let open = self.drawer.is_open();
        let route = self.current_route();
        let back_home = (route.note() && !in_drawer).then(|| {
            back_home(colors, cx).on_click(
                cx.listener(|this, _, _, cx| this.navigate(Navigate::Open(Route::Home, false), cx)),
            )
        });
        let toggle = if route.custom_sidebar() || route.note() && !in_drawer {
            None
        } else if open {
            Some(
                div()
                    .id("sidebar-toggle-space")
                    .size(px(CHROME_BUTTON_SIZE)),
            )
        } else {
            Some(self.drawer_toggle(window, cx))
        };
        let upcoming = !open && self.library.read(cx).has_upcoming_meeting();
        div()
            .flex()
            .items_center()
            .gap_1()
            .children(toggle.map(|control| {
                control.when(upcoming, |control| {
                    control.child(
                        div()
                            .absolute()
                            .top(px(2.))
                            .right(px(2.))
                            .size(px(10.))
                            .rounded(radius::FULL)
                            .bg(colors.background)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .size(px(6.))
                                    .rounded(radius::FULL)
                                    .bg(gpui::rgb(0xfb2c36)),
                            ),
                    )
                })
            }))
            .children(back_home)
    }

    fn drawer_toggle(&self, window: &Window, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let (id, label) = if self.drawer.is_open() {
            ("hide-sidebar", "Hide sidebar")
        } else {
            ("show-sidebar", "Show sidebar")
        };
        let label = crate::i18n::t_resolved(label, cx);
        chrome_button(id, "workspace/SidebarLeftIcon.svg", theme(window))
            .a11y_button(label.text)
            .a11y_language(label.locale)
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !hovered {
                    this.hover_drawer_toggle(false, cx);
                }
            }))
            .on_mouse_move(cx.listener(|this, _, _, cx| this.hover_drawer_toggle(true, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.drawer.is_open() {
                        this.press_drawer(cx);
                    } else {
                        this.set_drawer(Drawer::Pinned { pressed: true }, cx);
                        this.drawer_press_inside = true;
                    }
                }),
            )
            .on_click(cx.listener(|this, event: &gpui::ClickEvent, _, cx| {
                this.click_drawer_toggle(!event.is_keyboard(), cx)
            }))
    }

    pub(crate) fn has_toolbar(&self) -> bool {
        let route = self.current_route();
        matches!(route, Route::Settings(_)) || !route.custom_sidebar()
    }

    pub(super) fn top_row(
        &self,
        with_control: bool,
        in_drawer: bool,
        left: Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        if !self.has_toolbar() || (!with_control && !cfg!(target_os = "macos")) {
            return None;
        }
        let gutter = if with_control {
            crate::zoom::window_controls_gutter(cx)
        } else {
            px(0.)
        };
        Some(
            div()
                .h(title_bar_height(cx))
                .flex_shrink_0()
                .pl(gutter - left)
                .flex()
                .items_center()
                .when(with_control, |row| {
                    row.child(self.toolbar_leading(in_drawer, window, cx))
                })
                .child(crate::platform::windows::title_area()),
        )
    }

    pub(super) fn library_nav(
        &mut self,
        route: &Route,
        in_drawer: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let left = if in_drawer { px(0.) } else { px(4.) };
        let header = self.top_row(true, in_drawer, left, window, cx);
        div()
            .flex()
            .flex_col()
            .children(header)
            .child(self.navigation(route, window, cx))
    }

    pub(super) fn drawer(
        &mut self,
        route: &Route,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Div> {
        if !self.drawer.is_open() || route.custom_sidebar() {
            if self.drawer_focus.contains_focused(window, cx) {
                self.focus.focus(window, cx);
            }
            return None;
        }
        let colors = theme(window);
        let width = crate::zoom::sidebar_min_width(cx);
        let shadow = if crate::ui::theme::is_dark(window) {
            0.5
        } else {
            0.12
        };
        let workspace = cx.entity().downgrade();
        let panel = self
            .library_nav(route, true, window, cx)
            .id("sidebar-drawer")
            .track_focus(&self.drawer_focus)
            .absolute()
            .top_0()
            .bottom_0()
            .left_0()
            .w(width)
            .bg(colors.background)
            .border_r_1()
            .border_color(colors.border)
            .shadow(vec![
                BoxShadow::new(px(2.), px(0.), gpui::black().opacity(shadow)).blur_radius(px(16.)),
            ])
            .occlude()
            .capture_any_mouse_down(cx.listener(|this, _, _, cx| this.press_drawer(cx)))
            .with_animation(
                "sidebar-drawer-slide",
                Animation::new(std::time::Duration::from_millis(160)).with_easing(ease_out_quint()),
                move |panel, delta| panel.left(-width * (1. - delta)),
            );
        let pointer = canvas(
            |_, _, _| {},
            move |bounds, (), window, _| {
                let moved = workspace.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble && !bounds.contains(&event.position) {
                        let _ = moved.update(cx, |this, cx| this.leave_drawer(cx));
                    }
                });
                let exited = workspace.clone();
                window.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        let _ = exited.update(cx, |this, cx| this.leave_drawer(cx));
                    }
                });
                let pressed = workspace.clone();
                window.on_mouse_event(move |event: &MouseDownEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && event.button == MouseButton::Left {
                        let inside = bounds.contains(&event.position);
                        let _ = pressed.update(cx, |this, _| this.drawer_press_inside = inside);
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture
                        && event.button == MouseButton::Left
                        && !bounds.contains(&event.position)
                    {
                        let _ = workspace.update(cx, |this, cx| {
                            if !std::mem::take(&mut this.drawer_press_inside) {
                                this.close_drawer(cx);
                            }
                        });
                    }
                });
            },
        )
        .absolute()
        .size_full();
        let toggle = div()
            .absolute()
            .top_0()
            .left_0()
            .h(title_bar_height(cx))
            .pl(crate::zoom::window_controls_gutter(cx))
            .flex()
            .items_center()
            .child(self.drawer_toggle(window, cx).occlude());
        Some(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left_0()
                .w(width)
                .child(panel)
                .child(pointer)
                .child(toggle),
        )
    }

    pub(super) fn navigation(
        &mut self,
        route: &Route,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let colors = theme(window);
        let label = crate::i18n::t_resolved("Workspace", cx);
        div()
            .id("navigation")
            .a11y_group(gpui::Role::Navigation, label.text)
            .a11y_language(label.locale)
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div().flex_1().min_h_0().px_2().py_2().child(
                    self.nav_row(
                        "nav-templates",
                        "Templates",
                        "workspace/FileTextIcon.svg",
                        matches!(route, Route::Templates),
                        colors,
                        cx,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.navigate(Navigate::Open(Route::Templates, false), cx)
                    })),
                ),
            )
            .child(
                div().flex_shrink_0().px_2().py_2().child(
                    self.nav_row(
                        "nav-settings",
                        "Settings",
                        "product/Settings02Icon.svg",
                        matches!(route, Route::Settings(_)),
                        colors,
                        cx,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.navigate(Navigate::Open(Route::settings("app"), false), cx)
                    })),
                ),
            )
    }

    fn nav_row(
        &self,
        id: &'static str,
        label: &'static str,
        icon: &'static str,
        active: bool,
        colors: Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let label = crate::i18n::t_resolved(label, cx);
        let tint = if active {
            colors.foreground
        } else {
            colors.muted_foreground
        };
        nav_item(id, active, colors)
            .group(id)
            .a11y_row(label.text, active)
            .a11y_language(label.locale)
            .child(
                svg()
                    .path(icon)
                    .size(px(16.))
                    .flex_shrink_0()
                    .text_color(tint)
                    .group_hover(id, |style| style.text_color(colors.foreground)),
            )
            .child(div().flex_1().min_w_0().truncate().child(label.text))
    }
}

pub(super) fn back_home(colors: crate::ui::theme::Theme, cx: &App) -> gpui::Stateful<gpui::Div> {
    let home = crate::i18n::t_resolved("Home", cx);
    let icon = |path| {
        svg()
            .path(path)
            .flex_shrink_0()
            .text_color(colors.muted_foreground)
            .group_hover("back-home", |style| style.text_color(colors.foreground))
    };
    crate::ui::components::raised(div(), colors)
        .id("back-home")
        .group("back-home")
        .h(px(28.))
        .px_2()
        .rounded(radius::FULL)
        .border_1()
        .border_color(colors.border)
        .flex()
        .items_center()
        .gap(px(2.))
        .cursor_pointer()
        .hover(move |style| style.bg(crate::ui::components::raised_fill(colors, true)))
        .a11y_button(home.text)
        .a11y_language(home.locale)
        .child(icon("workspace/ArrowLeft01Icon.svg").size(px(14.)))
        .child(icon("workspace/Home03Icon.svg").size(px(16.)))
}

pub(super) fn title_bar_height(cx: &App) -> Pixels {
    crate::zoom::title_bar_height(cx)
}

pub(super) struct TitleBarLeading(pub(super) WeakEntity<WorkspaceView>);

impl Render for TitleBarLeading {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let gutter = crate::zoom::window_controls_gutter(cx);
        let control = self
            .0
            .update(cx, |workspace, cx| {
                (!workspace.current_route().custom_sidebar())
                    .then(|| workspace.toolbar_leading(false, window, cx))
            })
            .ok()
            .flatten();
        let inset = if control.is_some() { px(8.) } else { px(12.) };
        div()
            .flex_shrink_0()
            .h_full()
            .flex()
            .items_center()
            .when_some(control, |leading, control| {
                leading.pl(gutter).child(control)
            })
            .child(crate::platform::windows::title_area().flex_none().w(inset))
    }
}

pub(super) fn title_bar(leading: &AnyView, header: impl IntoElement, cx: &App) -> gpui::Div {
    div()
        .h(title_bar_height(cx))
        .flex_shrink_0()
        .flex()
        .items_center()
        .child(leading.clone())
        .child(header)
}

#[cfg(test)]
mod tests {
    use super::Drawer;

    #[test]
    fn keyboard_activation_closes_a_drawer_held_by_an_unfinished_press() {
        let held = Drawer::Pinned { pressed: true };
        assert_eq!(held.clicked(false), Drawer::Closed { held: false });
        assert_eq!(held.clicked(true), Drawer::Pinned { pressed: false });
    }
}
