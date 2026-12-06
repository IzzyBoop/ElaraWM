//! The "What's New" window: the changelog, newest release first.
//!
//! An ordinary window with a title bar, to read, scroll and select text in. It follows the
//! system's light or dark appearance. Escape or Command-W closes it.

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool};
use objc2::{define_class, msg_send, AllocAnyThread, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAppearance, NSAppearanceCustomization, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
    NSApplication, NSBackingStoreType, NSBitmapImageFileType, NSColor, NSEvent,
    NSEventModifierFlags, NSFont, NSFontAttributeName, NSFontWeightBold, NSFontWeightRegular,
    NSFontWeightSemibold, NSForegroundColorAttributeName, NSMutableParagraphStyle,
    NSParagraphStyleAttributeName, NSResponder, NSScrollView, NSTextAlignment, NSTextTab,
    NSTextView, NSWindow, NSWindowStyleMask,
};
use objc2_core_foundation::{CGPoint, CGRect, CGSize};
use objc2_foundation::{
    NSArray, NSDictionary, NSMutableAttributedString, NSObject, NSRange, NSString,
};

use crate::{ChangelogBlock, TextSpan, WhatsNew};

const WIDTH: f64 = 620.;
const HEIGHT: f64 = 700.;
/// Between the edge of the window and the text.
const MARGIN: (f64, f64) = (28., 24.);
/// How far each level of nesting under a bullet is indented.
const INDENT: f64 = 18.;
const BODY: f64 = 13.;

define_class!(
    // SAFETY: `NSWindow` has no subclassing requirements beyond its designated initializer,
    // which is the one used, and the class does not implement `Drop`.
    #[unsafe(super(NSWindow, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "ElaraWhatsNewWindow"]
    struct WhatsNewWindowClass;

    impl WhatsNewWindowClass {
        /// Escape, by way of the text view.
        #[unsafe(method(cancelOperation:))]
        fn cancel_operation(&self, _sender: Option<&AnyObject>) {
            self.performClose(None);
        }

        /// Command-W: there is no menu bar of ElaraWM's own to carry it.
        #[unsafe(method(performKeyEquivalent:))]
        fn perform_key_equivalent(&self, event: &NSEvent) -> Bool {
            let command = event.modifierFlags().contains(NSEventModifierFlags::Command);
            let w = event
                .charactersIgnoringModifiers()
                .is_some_and(|keys| keys.to_string() == "w");
            if command && w {
                self.performClose(None);
                return Bool::YES;
            }
            // SAFETY: the method is NSWindow's own, with the same argument.
            unsafe { msg_send![super(self), performKeyEquivalent: event] }
        }
    }
);

/// The "What's New" window. It is made the first time it is asked for and kept, closed or
/// not, so that opening it again is quick.
pub struct WhatsNewWindow {
    mtm: MainThreadMarker,
    window: Option<Retained<WhatsNewWindowClass>>,
}

impl WhatsNewWindow {
    /// # Panics
    ///
    /// Panics if called from a thread other than the main thread.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        let mtm = MainThreadMarker::new().expect("windows are made on the main thread");
        Self { mtm, window: None }
    }

    /// Shows `whats_new` in front of everything, with the keyboard.
    pub fn show(&mut self, whats_new: &WhatsNew) {
        let mtm = self.mtm;
        let window = self
            .window
            .get_or_insert_with(|| make_window(mtm, whats_new));
        window.center();
        // An accessory application is never the active one by itself.
        NSApplication::sharedApplication(mtm).activate();
        window.makeKeyAndOrderFront(None);
    }
}

fn make_window(mtm: MainThreadMarker, whats_new: &WhatsNew) -> Retained<WhatsNewWindowClass> {
    let rect = CGRect::new(CGPoint::new(0., 0.), CGSize::new(WIDTH, HEIGHT));
    let style = NSWindowStyleMask::Titled
        | NSWindowStyleMask::Closable
        | NSWindowStyleMask::Resizable
        | NSWindowStyleMask::Miniaturizable;
    let this = WhatsNewWindowClass::alloc(mtm).set_ivars(());
    // SAFETY: the designated initializer of `NSWindow`, with a valid rectangle and valid
    // constants.
    let window: Retained<WhatsNewWindowClass> = unsafe {
        msg_send![
            super(this),
            initWithContentRect: rect,
            styleMask: style,
            backing: NSBackingStoreType::Buffered,
            defer: false,
        ]
    };
    // SAFETY: the reference held by `WhatsNewWindow` is the owning one.
    unsafe { window.setReleasedWhenClosed(false) };
    window.setTitle(&NSString::from_str("What's New in ElaraWM"));
    window.setMinSize(CGSize::new(420., 320.));

    let scroll = NSScrollView::initWithFrame(NSScrollView::alloc(mtm), rect);
    scroll.setHasVerticalScroller(true);
    scroll.setAutohidesScrollers(true);
    let size = scroll.contentSize();
    let text = NSTextView::initWithFrame(
        NSTextView::alloc(mtm),
        CGRect::new(CGPoint::new(0., 0.), size),
    );
    text.setEditable(false);
    text.setSelectable(true);
    text.setDrawsBackground(true);
    text.setBackgroundColor(&NSColor::windowBackgroundColor());
    text.setTextContainerInset(CGSize::new(MARGIN.0, MARGIN.1));
    text.setVerticallyResizable(true);
    text.setHorizontallyResizable(false);
    text.setAutoresizingMask(objc2_app_kit::NSAutoresizingMaskOptions::ViewWidthSizable);
    if let Some(container) = unsafe { text.textContainer() } {
        container.setWidthTracksTextView(true);
    }
    // SAFETY: the text storage is the text view's own, changed here before it is shown.
    if let Some(storage) = unsafe { text.textStorage() } {
        storage.setAttributedString(&contents(whats_new));
    }
    scroll.setDocumentView(Some(&text));
    window.setContentView(Some(&scroll));
    window
}

/// Text in `font` and `color`, laid out with `paragraph`.
fn piece(
    text: &str,
    font: &NSFont,
    color: &NSColor,
    paragraph: &NSMutableParagraphStyle,
) -> Retained<NSMutableAttributedString> {
    let string = NSMutableAttributedString::from_nsstring(&NSString::from_str(text));
    let range = NSRange::new(0, text.encode_utf16().count());
    // SAFETY: the range is the whole string, the keys are valid statics, and a font, a color
    // and a paragraph style are what these keys take.
    unsafe {
        string.addAttribute_value_range(NSFontAttributeName, font, range);
        string.addAttribute_value_range(NSForegroundColorAttributeName, color, range);
        string.addAttribute_value_range(NSParagraphStyleAttributeName, paragraph, range);
    }
    string
}

/// A paragraph indented `indent` levels, with room above it. A bullet's first line starts
/// half a level further out, where the bullet goes, and its text lines up after it.
fn paragraph(indent: u8, bullet: bool, before: f64) -> Retained<NSMutableParagraphStyle> {
    let style = NSMutableParagraphStyle::new();
    let text_at = f64::from(indent) * INDENT + if bullet { INDENT } else { 0. };
    style.setHeadIndent(text_at);
    style.setFirstLineHeadIndent(if bullet { text_at - INDENT } else { text_at });
    style.setParagraphSpacingBefore(before);
    style.setLineSpacing(2.);
    if bullet {
        // SAFETY: a tab stop at a valid location, with no options.
        let tab = unsafe {
            NSTextTab::initWithTextAlignment_location_options(
                NSTextTab::alloc(),
                NSTextAlignment::Left,
                text_at,
                &NSDictionary::new(),
            )
        };
        style.setTabStops(Some(&NSArray::from_retained_slice(&[tab])));
    }
    style
}

fn body_font(span: &TextSpan) -> Retained<NSFont> {
    // SAFETY: the weights are valid statics.
    unsafe {
        if span.monospace {
            let weight = if span.bold {
                NSFontWeightSemibold
            } else {
                NSFontWeightRegular
            };
            NSFont::monospacedSystemFontOfSize_weight(BODY - 1., weight)
        } else if span.bold {
            NSFont::systemFontOfSize_weight(BODY, NSFontWeightSemibold)
        } else {
            NSFont::systemFontOfSize(BODY)
        }
    }
}

/// The text of the window.
fn contents(whats_new: &WhatsNew) -> Retained<NSMutableAttributedString> {
    let out = NSMutableAttributedString::new();
    let label = NSColor::labelColor();
    let secondary = NSColor::secondaryLabelColor();
    let newline = |paragraph: &NSMutableParagraphStyle| {
        out.appendAttributedString(&piece(
            "\n",
            &NSFont::systemFontOfSize(BODY),
            &label,
            paragraph,
        ));
    };

    let intro = paragraph(0, false, 0.);
    out.appendAttributedString(&piece(
        &format!("You're running ElaraWM {}.", whats_new.version),
        &NSFont::systemFontOfSize(12.),
        &secondary,
        &intro,
    ));
    newline(&intro);

    for (idx, release) in whats_new.releases.iter().enumerate() {
        let title = paragraph(0, false, if idx == 0 { 14. } else { 28. });
        // SAFETY: the weight is a valid static.
        let title_font = unsafe { NSFont::systemFontOfSize_weight(20., NSFontWeightBold) };
        out.appendAttributedString(&piece(&release.version, &title_font, &label, &title));
        if let Some(date) = &release.date {
            out.appendAttributedString(&piece(
                &format!("   {date}"),
                &NSFont::systemFontOfSize(12.),
                &secondary,
                &title,
            ));
        }
        newline(&title);

        for block in &release.blocks {
            match block {
                ChangelogBlock::Heading(heading) => {
                    let style = paragraph(0, false, 12.);
                    // SAFETY: the weight is a valid static.
                    let font =
                        unsafe { NSFont::systemFontOfSize_weight(12., NSFontWeightSemibold) };
                    out.appendAttributedString(&piece(
                        &heading.to_uppercase(),
                        &font,
                        &secondary,
                        &style,
                    ));
                    newline(&style);
                }
                ChangelogBlock::Paragraph { indent, text } => {
                    let style = paragraph(*indent, false, 6.);
                    for span in text {
                        out.appendAttributedString(&piece(
                            &span.text,
                            &body_font(span),
                            &label,
                            &style,
                        ));
                    }
                    newline(&style);
                }
                ChangelogBlock::Bullet { indent, text } => {
                    let style = paragraph(*indent, true, if *indent == 0 { 6. } else { 3. });
                    let mark = if *indent == 0 { "•\t" } else { "◦\t" };
                    out.appendAttributedString(&piece(
                        mark,
                        &NSFont::systemFontOfSize(BODY),
                        &secondary,
                        &style,
                    ));
                    for span in text {
                        out.appendAttributedString(&piece(
                            &span.text,
                            &body_font(span),
                            &label,
                            &style,
                        ));
                    }
                    newline(&style);
                }
                ChangelogBlock::Code { indent, text } => {
                    let style = paragraph(*indent + 1, false, 6.);
                    // SAFETY: the weight is a valid static.
                    let font = unsafe {
                        NSFont::monospacedSystemFontOfSize_weight(BODY - 1., NSFontWeightRegular)
                    };
                    out.appendAttributedString(&piece(text, &font, &label, &style));
                    newline(&style);
                }
            }
        }
    }
    out
}

/// Draws the window as it first shows `whats_new`, in the light or dark appearance, without
/// putting it on screen. Returns a PNG image. For checking what it looks like.
///
/// # Panics
///
/// Panics if called from a thread other than the main thread.
pub fn render_whats_new(whats_new: &WhatsNew, dark: bool) -> Option<Vec<u8>> {
    let mtm = MainThreadMarker::new().expect("windows are drawn on the main thread");
    let window = make_window(mtm, whats_new);
    // SAFETY: the names are valid statics.
    let name = unsafe {
        if dark {
            NSAppearanceNameDarkAqua
        } else {
            NSAppearanceNameAqua
        }
    };
    window.setAppearance(NSAppearance::appearanceNamed(name).as_deref());
    let view = window.contentView()?;
    view.layoutSubtreeIfNeeded();
    let bounds = view.bounds();
    let rep = view.bitmapImageRepForCachingDisplayInRect(bounds)?;
    view.cacheDisplayInRect_toBitmapImageRep(bounds, &rep);
    // SAFETY: PNG with no properties is a valid request.
    let data = unsafe {
        rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
    }?;
    window.close();
    Some(data.to_vec())
}
