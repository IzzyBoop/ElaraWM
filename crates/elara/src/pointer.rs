//! Moving and resizing windows by dragging them with the mod key held.
//!
//! In niri, holding Mod and dragging a window with the left mouse button moves it, and
//! dragging with the right button resizes it by the nearest edge or corner. A tiled window
//! that is dragged leaves its column and is dropped wherever the pointer is: between two
//! columns, into a column, or onto another workspace. Pressing the other button while moving
//! switches the window between floating and tiled. Two quick right presses on the side of a
//! tiled window toggle its column between its width and the full width, and two on its top
//! or bottom reset its height.
//!
//! Dragging with Mod and the middle button, anywhere, drags the strip of columns sideways or
//! the stack of workspaces up and down, whichever way the pointer first goes. And the config
//! can bind actions to mouse buttons, as in `Mod+MouseMiddle { close-window; }`.
//!
//! In the overview none of this needs the mod key: a click on a window or a workspace goes
//! to it and closes the overview, dragging a window moves it, and dragging with the right
//! button scrolls the workspace under the pointer sideways. The overview is a window of
//! ElaraWM's own, so those events do not come through the input tap but from the window,
//! and reach [`State::pointer_input()`] by way of [`PointerInput::from_overview()`].
//!
//! niri does this with pointer grabs: `src/input/mod.rs`, `move_grab.rs`, `resize_grab.rs`
//! and `spatial_movement_grab.rs`.
//! This file has both halves of the same thing. [`PointerHandler`] sits in the input tap and
//! decides which mouse events applications never get to see. The methods on [`State`] carry
//! them out against the layout.

use std::collections::HashSet;

use elara_layout::layout::HitType;
use elara_layout::utils::{get_monotonic_time, ResizeEdge};
use elara_macos::{
    MouseButton, MouseEvent, MouseEventKind, Point as GlobalPoint, WindowBackend, WindowId,
};
use niri_config::{Action, Config, Trigger};
use smithay::output::Output;
use smithay::utils::{Logical, Point};

use crate::binds::{find_bind, mod_key};
use crate::keys::modifiers;
use crate::State;

/// How close together two presses must be to count as a double click. niri's value.
const DOUBLE_CLICK_TIME: std::time::Duration = std::time::Duration::from_millis(400);

/// How far the pointer must travel before a press turns into a move. niri's value.
const MOVE_START_DISTANCE: f64 = 8.;

/// What a mouse event asks of the window manager.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PointerInput {
    Press {
        button: MouseButton,
        position: GlobalPoint,
        /// Whether the mod key was held.
        mod_down: bool,
    },
    Motion {
        position: GlobalPoint,
    },
    Release {
        button: MouseButton,
    },
}

impl PointerInput {
    /// What a mouse event on the overview asks for. No mod key is needed there, and none is
    /// taken to be held: a press with it held is taken by the input tap before the overview
    /// sees it.
    pub fn from_overview(event: &MouseEvent) -> Self {
        match event.kind {
            MouseEventKind::Pressed(button) => Self::Press {
                button,
                position: event.position,
                mod_down: false,
            },
            MouseEventKind::Dragged => Self::Motion {
                position: event.position,
            },
            MouseEventKind::Released(button) => Self::Release { button },
        }
    }
}

/// What to do with a mouse event.
#[derive(Debug, Clone, PartialEq)]
pub struct PointerResponse {
    /// Whether to keep the event from reaching any application.
    pub swallow: bool,
    /// What to hand to [`State`]. A press that arrives while the previous one was never
    /// released yields two: the missing release, then the press.
    pub inputs: Vec<PointerInput>,
    /// The action of a bind the press triggered, such as `Mod+MouseMiddle`.
    pub action: Option<Action>,
}

impl PointerResponse {
    fn pass() -> Self {
        Self {
            swallow: false,
            inputs: Vec::new(),
            action: None,
        }
    }

    fn swallow(inputs: Vec<PointerInput>) -> Self {
        Self {
            swallow: true,
            inputs,
            action: None,
        }
    }
}

/// Decides, mouse event by mouse event, which ones are for the window manager.
///
/// A press with the mod key held on a managed window starts a grab, and so does a plain
/// press on the tab of a tabbed column. From then until that button is released, every mouse event
/// belongs to the window manager, whether or not the mod key is still held: an application that
/// never saw the button go down must not see it come up.
#[derive(Debug, Default)]
pub struct PointerHandler {
    /// The button that started the grab in progress.
    grab: Option<MouseButton>,
    /// Buttons that are down and whose press was kept from the applications without
    /// starting a grab: it triggered a bind, or came during a grab. Their release is kept
    /// from the applications too.
    swallowed: HashSet<MouseButton>,
}

impl PointerHandler {
    pub fn new() -> Self {
        Self::default()
    }

    /// Handles one mouse event against `config`. `takes_press` says whether a press of this
    /// button at this position, with the mod key held or not, is for the window manager; see
    /// [`State::takes_press`].
    pub fn handle(
        &mut self,
        config: &Config,
        event: &MouseEvent,
        takes_press: impl FnOnce(MouseButton, GlobalPoint, bool) -> bool,
    ) -> PointerResponse {
        let position = event.position;
        match (event.kind, self.grab) {
            (MouseEventKind::Pressed(button), Some(held)) if button == held => {
                // The release never arrived, which happens if the system switched the tap off
                // for a moment. End the old grab and treat this as a new press.
                self.grab = None;
                let mut response = self.handle(config, event, takes_press);
                response
                    .inputs
                    .insert(0, PointerInput::Release { button: held });
                response
            }
            (MouseEventKind::Pressed(button), Some(_)) => {
                self.swallowed.insert(button);
                PointerResponse::swallow(vec![PointerInput::Press {
                    button,
                    position,
                    mod_down: false,
                }])
            }
            (MouseEventKind::Pressed(button), None) => {
                let held = modifiers(event.modifiers);

                // A bind on this button comes first, as in niri.
                let trigger = match button {
                    MouseButton::Left => Trigger::MouseLeft,
                    MouseButton::Right => Trigger::MouseRight,
                    MouseButton::Middle => Trigger::MouseMiddle,
                    MouseButton::Back => Trigger::MouseBack,
                    MouseButton::Forward => Trigger::MouseForward,
                };
                if let Some(bind) = find_bind(config, trigger, held) {
                    self.swallowed.insert(button);
                    return PointerResponse {
                        swallow: true,
                        inputs: Vec::new(),
                        action: Some(bind.action),
                    };
                }

                // As in niri, other modifiers may be held as well.
                let mod_down = held.contains(mod_key(config).to_modifiers());
                if !takes_press(button, position, mod_down) {
                    return PointerResponse::pass();
                }
                self.grab = Some(button);
                PointerResponse::swallow(vec![PointerInput::Press {
                    button,
                    position,
                    mod_down,
                }])
            }
            (MouseEventKind::Dragged, Some(_)) => {
                PointerResponse::swallow(vec![PointerInput::Motion { position }])
            }
            (MouseEventKind::Released(button), Some(held)) if button == held => {
                self.grab = None;
                PointerResponse::swallow(vec![PointerInput::Release { button }])
            }
            (MouseEventKind::Released(button), _) if self.swallowed.remove(&button) => {
                // The release of a press that triggered a bind, or that came during a grab.
                PointerResponse::swallow(Vec::new())
            }
            _ => PointerResponse::pass(),
        }
    }
}

/// A window being moved or resized with the mouse.
#[derive(Debug)]
pub(crate) enum PointerGrab {
    Move {
        window: WindowId,
        button: MouseButton,
        /// Where the button went down.
        start: GlobalPoint,
        start_output: Output,
        start_pos_within_output: Point<f64, Logical>,
        /// Where the pointer was last seen.
        last: GlobalPoint,
        /// Whether the pointer has travelled far enough for the layout to have been told.
        /// Until then this may still turn out to be a click.
        moving: bool,
    },
    Resize {
        window: WindowId,
        button: MouseButton,
        start: GlobalPoint,
    },
    /// The strip of columns or the stack of workspaces is being dragged.
    Spatial {
        button: MouseButton,
        start: GlobalPoint,
        last: GlobalPoint,
        output: Output,
        gesture: SpatialGesture,
    },
    /// A press that did all it was going to do when it happened, such as the second of a
    /// double click.
    Spent { button: MouseButton },
}

/// What a drag with the middle button has turned out to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SpatialGesture {
    /// Not yet clear which way it goes.
    Recognizing,
    ViewOffset,
    WorkspaceSwitch,
}

impl PointerGrab {
    fn button(&self) -> MouseButton {
        match self {
            Self::Move { button, .. }
            | Self::Resize { button, .. }
            | Self::Spatial { button, .. }
            | Self::Spent { button } => *button,
        }
    }
}

fn delta(from: GlobalPoint, to: GlobalPoint) -> Point<f64, Logical> {
    Point::from((to.x - from.x, to.y - from.y))
}

impl<B: WindowBackend> State<B> {
    /// Returns the display under a point in global coordinates, as the layout's output and
    /// the point within it.
    pub(crate) fn output_under(
        &self,
        position: GlobalPoint,
    ) -> Option<(Output, Point<f64, Logical>)> {
        let display = self
            .displays
            .iter()
            .find(|display| display.info.frame.contains(position))?;
        let pos_within_output = Point::from((
            position.x - display.info.frame.x,
            position.y - display.info.frame.y,
        ));
        Some((display.output.clone(), pos_within_output))
    }

    /// Returns the window the layout has at a point in global coordinates.
    fn window_under(&self, position: GlobalPoint) -> Option<WindowId> {
        let (output, pos_within_output) = self.output_under(position)?;
        let (window, _hit) = self.layout.window_under(&output, pos_within_output)?;
        Some(window.window_id())
    }

    /// Returns the window whose tab, in the tab indicator of a tabbed column, is at a point
    /// in global coordinates.
    fn tab_under(&self, position: GlobalPoint) -> Option<WindowId> {
        let (output, pos_within_output) = self.output_under(position)?;
        match self.layout.window_under(&output, pos_within_output)? {
            (
                window,
                HitType::Activate {
                    is_tab_indicator: true,
                },
            ) => Some(window.window_id()),
            _ => None,
        }
    }

    /// Whether a press of `button` at `position` is for the window manager, and so must be
    /// kept from the application under the pointer. Without the mod key, that is a left
    /// press on the tab of a tabbed column, which switches to that tab as in niri. With it,
    /// see [`can_grab()`](Self::can_grab).
    ///
    /// On the overview, a press without the mod key is left alone here: the overview gets
    /// it as any window would, and hands it over itself.
    ///
    /// A press on an open menu is always the menu's: holding Option there picks the
    /// alternative items, such as "Copy as Pathname" in Finder.
    pub fn takes_press(&self, button: MouseButton, position: GlobalPoint, mod_down: bool) -> bool {
        let takes = if mod_down {
            self.can_grab(button, position)
        } else {
            !self.overview_showing()
                && button == MouseButton::Left
                && self.tab_under(position).is_some()
        };
        // Asked last, since it is a question to the system.
        takes && !self.backend.menu_at(position)
    }

    /// Whether pressing `button` at `position` with the mod key held would start moving or
    /// resizing a window.
    ///
    /// The layout decides which window is at a position, from where it put them. A window it
    /// does not manage, such as a popover, is not known to it: a press on one of those lands
    /// on whichever managed window is beneath. Menus are ruled out by
    /// [`takes_press()`](Self::takes_press).
    pub fn can_grab(&self, button: MouseButton, position: GlobalPoint) -> bool {
        match button {
            MouseButton::Left => self.window_under(position).is_some(),
            MouseButton::Right => {
                self.window_under(position).is_some() && self.resize_edges_under(position).is_some()
            }
            // Dragging the strip or the workspaces works anywhere on a display.
            MouseButton::Middle => self.output_under(position).is_some(),
            MouseButton::Back | MouseButton::Forward => false,
        }
    }

    fn resize_edges_under(&self, position: GlobalPoint) -> Option<ResizeEdge> {
        let (output, pos_within_output) = self.output_under(position)?;
        self.layout
            .resize_edges_under(&output, pos_within_output)
            .filter(|edges| !edges.is_empty())
    }

    /// Carries out a mouse event that [`PointerHandler`] took. The windows follow on the next
    /// [`tick()`](Self::tick).
    pub fn pointer_input(&mut self, input: PointerInput) {
        self.refresh_clock();
        match input {
            PointerInput::Press {
                button,
                position,
                mod_down: true,
            } => self.pointer_press(button, position),
            PointerInput::Press {
                button,
                position,
                mod_down: false,
            } => self.plain_press(button, position),
            PointerInput::Motion { position } => self.pointer_motion(position),
            PointerInput::Release { button } => self.pointer_release(button),
        }
    }

    /// A press without the mod key. During a move, it is the other button, which toggles
    /// floating. Otherwise it is on the overview, or was taken because it is on a tab.
    fn plain_press(&mut self, button: MouseButton, position: GlobalPoint) {
        if self.pointer_grab.is_some() {
            self.pointer_press(button, position);
            return;
        }
        if self.layout.is_overview_open() {
            self.overview_press(button, position);
            return;
        }
        let Some(window) = self.tab_under(position) else {
            return;
        };
        debug!(id = window.0, "press on tab");
        self.layout.activate_window(&window);
        self.focus_dirty = true;
        self.pointer_grab = Some(PointerGrab::Spent { button });
    }

    /// niri's `on_pointer_button()`, for a press on the overview.
    fn overview_press(&mut self, button: MouseButton, position: GlobalPoint) {
        let Some((output, pos_within_output)) = self.output_under(position) else {
            return;
        };

        match button {
            // Dragging with the right button scrolls the workspace under the pointer.
            MouseButton::Right => {
                let ws_idx = self
                    .layout
                    .workspace_under(true, &output, pos_within_output)
                    .map(|ws| ws.id())
                    .and_then(|id| self.layout.find_workspace_by_id(id))
                    .map(|(idx, _)| idx);
                let Some(ws_idx) = ws_idx else {
                    return;
                };
                self.layout.focus_output(&output);
                self.layout
                    .view_offset_gesture_begin(&output, Some(ws_idx), false);
                self.pointer_grab = Some(PointerGrab::Spatial {
                    button,
                    start: position,
                    last: position,
                    output,
                    gesture: SpatialGesture::ViewOffset,
                });
            }
            MouseButton::Left => {
                if self.window_under(position).is_some() {
                    // Moves the window if dragged; goes to it if not.
                    self.pointer_press(button, position);
                    return;
                }
                // A click on a workspace goes to it.
                let ws_idx = self
                    .layout
                    .workspace_under(false, &output, pos_within_output)
                    .map(|ws| ws.id())
                    .and_then(|id| self.layout.find_workspace_by_id(id))
                    .map(|(idx, _)| idx);
                self.layout.focus_output(&output);
                if let Some(ws_idx) = ws_idx {
                    self.layout.toggle_overview_to_workspace(ws_idx);
                }
                self.focus_dirty = true;
            }
            MouseButton::Middle | MouseButton::Back | MouseButton::Forward => {}
        }
    }

    /// niri's `on_pointer_button()`, for a press with the mod key held.
    fn pointer_press(&mut self, button: MouseButton, position: GlobalPoint) {
        if let Some(grab) = &self.pointer_grab {
            // When moving with the left button, right toggles floating, and vice versa.
            if matches!(grab, PointerGrab::Move { .. }) && grab.button() != button {
                self.toggle_floating_while_moving(position);
            }
            return;
        }

        let Some((output, pos_within_output)) = self.output_under(position) else {
            return;
        };

        if button == MouseButton::Middle {
            // We don't want to accidentally "catch" the wrong workspace during animations,
            // so the active one it is. And don't activate the window under the cursor, to
            // avoid unnecessary scrolling when clicking on a partially off-screen window.
            self.layout.focus_output(&output);
            self.pointer_grab = Some(PointerGrab::Spatial {
                button,
                start: position,
                last: position,
                output,
                gesture: SpatialGesture::Recognizing,
            });
            return;
        }

        let Some(window) = self.window_under(position) else {
            return;
        };
        // Whatever comes of the press, it was swallowed, and so will its release be.
        self.pointer_grab = Some(PointerGrab::Spent { button });
        self.focus_dirty = true;

        match button {
            MouseButton::Left => {
                debug!(id = window.0, "press on window to move it");
                // In the overview, a click goes to the window and closes the overview, on
                // release.
                if !self.layout.is_overview_open() {
                    self.layout.activate_window(&window);
                }
                self.pointer_grab = Some(PointerGrab::Move {
                    window,
                    button,
                    start: position,
                    start_output: output,
                    start_pos_within_output: pos_within_output,
                    last: position,
                    moving: false,
                });
            }
            MouseButton::Middle | MouseButton::Back | MouseButton::Forward => {}
            MouseButton::Right => {
                let Some(edges) = self.resize_edges_under(position) else {
                    self.layout.activate_window(&window);
                    return;
                };
                debug!(id = window.0, ?edges, "mod+right press on window");

                // See if we got a double resize-click gesture.
                let time = get_monotonic_time();
                let handle = &self.windows[&window];
                let last_cell = handle.last_interactive_resize_start();
                let mut last = last_cell.get();
                last_cell.set(Some((time, edges)));

                // Floating windows don't have either of the double-resize-click gestures, so
                // just allow it to resize.
                if handle.is_floating() {
                    last = None;
                    last_cell.set(None);
                }

                if let Some((last_time, last_edges)) = last {
                    if time.saturating_sub(last_time) <= DOUBLE_CLICK_TIME {
                        // Allow quick resize after a triple click.
                        last_cell.set(None);

                        let intersection = edges.intersection(last_edges);
                        if intersection.intersects(ResizeEdge::LEFT_RIGHT) {
                            self.layout.activate_window(&window);
                            self.layout.toggle_full_width();
                        }
                        if intersection.intersects(ResizeEdge::TOP_BOTTOM) {
                            self.layout.activate_window(&window);
                            self.layout.reset_window_height(Some(&window));
                        }
                        return;
                    }
                }

                self.layout.activate_window(&window);
                if self.layout.interactive_resize_begin(window, edges) {
                    self.resizing = Some((window, edges));
                    self.pointer_grab = Some(PointerGrab::Resize {
                        window,
                        button,
                        start: position,
                    });
                }
            }
        }
    }

    /// niri's `MoveGrab::on_frame()` and `ResizeGrab::motion()`.
    fn pointer_motion(&mut self, position: GlobalPoint) {
        let ongoing = match &mut self.pointer_grab {
            None | Some(PointerGrab::Spent { .. }) => return,
            // niri's `SpatialMovementGrab::on_frame()`.
            Some(PointerGrab::Spatial {
                start,
                last,
                output,
                gesture,
                ..
            }) => {
                let timestamp = get_monotonic_time();
                let since_last = delta(*last, position);
                *last = position;

                let res = match *gesture {
                    SpatialGesture::Recognizing => {
                        let c = delta(*start, position);
                        // Check if the gesture moved far enough to decide.
                        if c.x * c.x + c.y * c.y < MOVE_START_DISTANCE * MOVE_START_DISTANCE {
                            return;
                        }
                        if c.x.abs() > c.y.abs() {
                            *gesture = SpatialGesture::ViewOffset;
                            self.layout.view_offset_gesture_begin(output, None, false);
                            self.layout
                                .view_offset_gesture_update(-c.x, timestamp, false)
                        } else {
                            *gesture = SpatialGesture::WorkspaceSwitch;
                            self.layout.workspace_switch_gesture_begin(output, false);
                            self.layout
                                .workspace_switch_gesture_update(-c.y, timestamp, false)
                        }
                    }
                    SpatialGesture::ViewOffset => {
                        self.layout
                            .view_offset_gesture_update(-since_last.x, timestamp, false)
                    }
                    SpatialGesture::WorkspaceSwitch => {
                        self.layout
                            .workspace_switch_gesture_update(-since_last.y, timestamp, false)
                    }
                };
                res.is_some()
            }
            Some(PointerGrab::Resize { window, start, .. }) => {
                self.windows.contains_key(window)
                    && self
                        .layout
                        .interactive_resize_update(window, delta(*start, position))
            }
            Some(PointerGrab::Move {
                window,
                start,
                start_output,
                start_pos_within_output,
                last,
                moving,
                ..
            }) => {
                let mut delta_since_last = delta(*last, position);
                *last = position;

                if !*moving {
                    // Check if the window has closed.
                    if !self.windows.contains_key(window) {
                        self.drop_grab();
                        return;
                    }

                    // Check if the gesture moved far enough to decide.
                    let c = delta(*start, position);
                    if c.x * c.x + c.y * c.y < MOVE_START_DISTANCE * MOVE_START_DISTANCE {
                        return;
                    }
                    if !self.layout.interactive_move_begin(
                        *window,
                        start_output,
                        *start_pos_within_output,
                    ) {
                        // Can no longer start the move.
                        self.drop_grab();
                        return;
                    }
                    *moving = true;
                    // Apply the whole delta that accumulated during recognizing.
                    delta_since_last = c;
                }

                let window = *window;
                // Between displays there is nothing to move over; wait for the pointer to
                // arrive somewhere.
                let Some((output, pos_within_output)) = self.output_under(position) else {
                    return;
                };
                self.layout.interactive_move_update(
                    &window,
                    delta_since_last,
                    output,
                    pos_within_output,
                )
            }
        };

        if !ongoing {
            self.drop_grab();
        }
    }

    /// niri's `MoveGrab::on_toggle_floating()`.
    fn toggle_floating_while_moving(&mut self, position: GlobalPoint) {
        let Some(PointerGrab::Move {
            window,
            start,
            start_output,
            start_pos_within_output,
            moving,
            ..
        }) = &mut self.pointer_grab
        else {
            return;
        };
        let window = *window;

        // Start move if still recognizing.
        if !*moving {
            let started =
                self.layout
                    .interactive_move_begin(window, start_output, *start_pos_within_output);
            if !started {
                self.drop_grab();
                return;
            }
            *moving = true;

            // Apply the delta accumulated during recognizing.
            let accumulated = delta(*start, position);
            let ongoing = self.output_under(position).is_some_and(|(output, pos)| {
                self.layout
                    .interactive_move_update(&window, accumulated, output, pos)
            });
            if !ongoing {
                self.drop_grab();
                return;
            }
        }

        self.layout.toggle_window_floating(Some(&window));
    }

    fn pointer_release(&mut self, button: MouseButton) {
        if self
            .pointer_grab
            .as_ref()
            .is_some_and(|grab| grab.button() == button)
        {
            self.drop_grab();
        }
    }

    /// Ends the grab, as when its button is released. niri's `on_ungrab()`.
    fn drop_grab(&mut self) {
        match self.pointer_grab.take() {
            None | Some(PointerGrab::Spent { .. }) => return,
            Some(PointerGrab::Move { window, moving, .. }) => {
                if moving {
                    debug!(id = window.0, "dropping moved window");
                    self.layout.interactive_move_end(&window);
                } else {
                    // Activate the window on release. This is most prominent in the
                    // overview where windows are not activated on click. In the overview,
                    // we also try to do a nice synchronized workspace animation.
                    if self.layout.is_overview_open() {
                        let res = self.layout.workspaces().find_map(|(mon, ws_idx, ws)| {
                            ws.windows()
                                .any(|w| w.window_id() == window)
                                .then(|| (mon.map(|mon| mon.output().clone()), ws_idx))
                        });
                        if let Some((Some(output), ws_idx)) = res {
                            self.layout.focus_output(&output);
                            self.layout.toggle_overview_to_workspace(ws_idx);
                        }
                    }
                    self.layout.activate_window(&window);
                }
            }
            Some(PointerGrab::Resize { window, .. }) => {
                self.layout.interactive_resize_end(&window);
            }
            Some(PointerGrab::Spatial { gesture, .. }) => match gesture {
                SpatialGesture::Recognizing => return,
                SpatialGesture::ViewOffset => {
                    self.layout.view_offset_gesture_end(Some(false));
                }
                SpatialGesture::WorkspaceSwitch => {
                    self.layout.workspace_switch_gesture_end(Some(false));
                }
            },
        }
        // Where the window was dropped decides what is focused now.
        self.focus_dirty = true;
    }
}
