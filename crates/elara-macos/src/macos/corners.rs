//! Round bottom corners for the built-in display.
//!
//! The display of a recent MacBook has round corners at the top and square ones at the
//! bottom. Two small black windows, one in each bottom corner, round those off too, the way
//! the frame of newer MacBooks, or a bar such as quickshell's, does.
//!
//! The windows are above everything else, the menu bar, the Dock and full-screen apps
//! included, let every click through, and are left out of screenshots and recordings, as
//! the corners of the display itself are.

use std::ffi::c_void;

use objc2::rc::Retained;
use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSBackingStoreType, NSColor,
    NSScreenSaverWindowLevel, NSView, NSWindow, NSWindowCollectionBehavior, NSWindowSharingType,
    NSWindowStyleMask,
};
use objc2_core_foundation::{CFRetained, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGBitmapContextCreate, CGBitmapContextGetData, CGColorSpace, CGContext, CGDisplayIsBuiltin,
    CGImageAlphaInfo, CGMutablePath,
};
use objc2_quartz_core::{kCAFillRuleEvenOdd, CALayer, CAShapeLayer, CATransaction};

use super::overlay::{appkit_rect, cg_color};
use crate::{DisplayId, DisplayInfo, Rect};

/// Which bottom corner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Corner {
    Left,
    Right,
}

/// The black part of a corner of `radius`: a square of that side, with a quarter of a circle
/// taken out of it on the side towards the middle of the display. In the square's own
/// coordinates, measured from its bottom left as layers and Core Graphics measure.
fn corner_path(radius: f64, corner: Corner) -> CFRetained<CGMutablePath> {
    let path = CGMutablePath::new();
    let square = CGRect::new(CGPoint::new(0., 0.), CGSize::new(radius, radius));
    // The circle is centred on the corner of the square that faces the middle of the
    // display: its top right in the bottom-left corner of the display, its top left in the
    // bottom-right one. Filled with the even-odd rule, the part of the square inside the
    // circle is left clear. What of the circle lies outside the square is not drawn.
    let centre_x = match corner {
        Corner::Left => radius,
        Corner::Right => 0.,
    };
    let circle = CGRect::new(
        CGPoint::new(centre_x - radius, 0.),
        CGSize::new(2. * radius, 2. * radius),
    );
    // SAFETY: `path` is a valid mutable path and a null transform means none.
    unsafe {
        CGMutablePath::add_rect(Some(&path), std::ptr::null(), square);
        CGMutablePath::add_ellipse_in_rect(Some(&path), std::ptr::null(), circle);
    }
    path
}

/// Where a corner of `radius` goes on `display`, in global coordinates measured from the
/// top left.
fn corner_rect(display: &DisplayInfo, radius: f64, corner: Corner) -> Rect {
    let frame = display.frame;
    let x = match corner {
        Corner::Left => frame.x,
        Corner::Right => frame.max_x() - radius,
    };
    Rect::new(x, frame.max_y() - radius, radius, radius)
}

/// Whether `display` is the one built into the Mac, the one with round top corners.
fn is_builtin(display: &DisplayInfo) -> bool {
    CGDisplayIsBuiltin(display.id.0)
}

/// What is on screen: the radius, and the displays the corners are on and where.
type Shown = (f64, Vec<(DisplayId, Rect)>);

/// The corner windows, two for the built-in display.
pub struct ScreenCornerPanels {
    mtm: MainThreadMarker,
    windows: Vec<Retained<NSWindow>>,
    shown: Option<Shown>,
}

impl ScreenCornerPanels {
    /// Prepares to draw. No window is made until there is something to show.
    ///
    /// # Panics
    ///
    /// Panics if called from a thread other than the main thread.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        let mtm = MainThreadMarker::new().expect("screen corners are drawn on the main thread");
        // As for the outlines: a process needs an application object to own windows.
        let app = NSApplication::sharedApplication(mtm);
        app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
        Self {
            mtm,
            windows: Vec::new(),
            shown: None,
        }
    }

    /// Rounds the bottom corners of the built-in display among `displays` by `radius`
    /// points, or shows nothing with `None`.
    pub fn set(&mut self, displays: &[DisplayInfo], radius: Option<f64>) {
        let wanted = radius.filter(|r| *r >= 1.).map(|radius| {
            let on: Vec<(DisplayId, Rect)> = displays
                .iter()
                .filter(|display| is_builtin(display))
                .map(|display| (display.id, display.frame))
                .collect();
            (radius, on)
        });
        if wanted == self.shown {
            return;
        }

        for window in self.windows.drain(..) {
            window.close();
        }
        self.shown = wanted.clone();
        let Some((radius, _)) = wanted else {
            return;
        };
        // AppKit measures from the bottom of the primary display.
        let Some(primary_height) = displays.first().map(|d| d.frame.h) else {
            return;
        };

        CATransaction::begin();
        CATransaction::setDisableActions(true);
        for display in displays.iter().filter(|display| is_builtin(display)) {
            for corner in [Corner::Left, Corner::Right] {
                let rect = corner_rect(display, radius, corner);
                let window = corner_window(self.mtm, appkit_rect(rect, primary_height));
                let shape = CAShapeLayer::new();
                shape.setFrame(CGRect::new(
                    CGPoint::new(0., 0.),
                    CGSize::new(radius, radius),
                ));
                shape.setContentsScale(display.scale);
                // SAFETY: the fill rule is a valid static.
                shape.setFillRule(unsafe { kCAFillRuleEvenOdd });
                shape.setFillColor(Some(&cg_color([0., 0., 0., 1.])));
                shape.setPath(Some(&corner_path(radius, corner)));
                if let Some(root) = window.contentView().and_then(|view| view.layer()) {
                    root.addSublayer(&shape);
                }
                window.orderFrontRegardless();
                self.windows.push(window);
            }
        }
        CATransaction::commit();
        // The process runs a bare run loop, not AppKit's, so do not wait for one to notice.
        CATransaction::flush();
    }
}

impl Drop for ScreenCornerPanels {
    fn drop(&mut self) {
        for window in &self.windows {
            window.close();
        }
    }
}

fn corner_window(mtm: MainThreadMarker, rect: CGRect) -> Retained<NSWindow> {
    // SAFETY: the arguments are a valid rectangle and valid constants. The window is told
    // below not to release itself when closed, so the reference held here stays the owning
    // one.
    let window = unsafe {
        let window = NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            rect,
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            false,
        );
        window.setReleasedWhenClosed(false);
        window
    };
    window.setOpaque(false);
    window.setBackgroundColor(Some(&NSColor::clearColor()));
    window.setHasShadow(false);
    window.setIgnoresMouseEvents(true);
    // Over everything, as the edge of the display is.
    window.setLevel(NSScreenSaverWindowLevel);
    // On every Space, over full-screen apps, left where it is by Mission Control, and never
    // switched to.
    window.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
    // Not in screenshots or recordings, which do not show the corners of the display
    // either.
    window.setSharingType(NSWindowSharingType::None);

    let bounds = CGRect::new(CGPoint::new(0., 0.), rect.size);
    let root = CALayer::new();
    root.setFrame(bounds);
    let view = NSView::initWithFrame(NSView::alloc(mtm), bounds);
    view.setLayer(Some(&root));
    view.setWantsLayer(true);
    window.setContentView(Some(&view));
    window
}

/// Draws one corner of `radius` points at `scale` pixels per point, without putting
/// anything on screen.
///
/// Returns the side of the square in pixels and its pixels, top row first, four bytes each:
/// red, green, blue and alpha. For checking what the corners look like.
pub fn render_screen_corner(radius: f64, scale: f64, right: bool) -> (usize, Vec<u8>) {
    let side = (radius * scale).round().max(1.) as usize;
    let mut pixels = vec![0u8; side * side * 4];
    let space = CGColorSpace::new_device_rgb().expect("the device RGB color space exists");
    // SAFETY: the buffer is `side` rows of `side * 4` bytes, as described to the context,
    // and outlives it: the context is dropped before `pixels` is returned.
    let context: CFRetained<CGContext> = unsafe {
        CGBitmapContextCreate(
            pixels.as_mut_ptr().cast::<c_void>(),
            side,
            side,
            8,
            side * 4,
            Some(&space),
            CGImageAlphaInfo::PremultipliedLast.0,
        )
    }
    .expect("a plain RGBA bitmap context can be created");
    debug_assert!(!CGBitmapContextGetData(Some(&context)).is_null());

    // The bitmap's rows go from the top in memory, Core Graphics counts them from the
    // bottom, as the layer does: drawn as it is, the image comes out the right way up.
    CGContext::scale_ctm(Some(&context), scale, scale);
    let corner = if right { Corner::Right } else { Corner::Left };
    CGContext::set_fill_color_with_color(Some(&context), Some(&cg_color([0., 0., 0., 1.])));
    CGContext::add_path(Some(&context), Some(&corner_path(radius, corner)));
    CGContext::eo_fill_path(Some(&context));
    drop(context);
    (side, pixels)
}
