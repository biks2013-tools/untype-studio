//! Where SwiftUI's `Text` breaks its lines.
//!
//! SwiftUI lays text out with the standard line-break strategy
//! (`NSParagraphStyle.LineBreakStrategy.standard`), which among other
//! things does not leave one short word alone on a paragraph's last line:
//! "…thank you for joining the product / review." becomes "…joining the /
//! product review.". GPUI wraps greedily. Here TextKit is asked for the
//! lines (the same font, the same width, the standard strategy), and the
//! text is handed to GPUI with those breaks in it.
//!
//! ```ignore
//! // `width`: what the text has to itself, from the last layout.
//! let broken = swiftui_text::with_line_breaks(&line, 13., swiftui_text::REGULAR, width);
//! div().whitespace_nowrap().child(broken)
//! ```

use objc2::rc::{Allocated, Retained, autoreleasepool};
use objc2::runtime::AnyObject;
use objc2::{class, msg_send};
use objc2_foundation::{NSDictionary, NSPoint, NSRange, NSRect, NSSize, NSString};

/// `NSFont.Weight.regular` … `.bold`.
pub const REGULAR: f64 = 0.0;
pub const MEDIUM: f64 = 0.23;
pub const SEMIBOLD: f64 = 0.3;
pub const BOLD: f64 = 0.4;

/// The lines TextKit makes of `text` in the system font at `point_size`
/// in a column `width` points wide, with the standard line-break strategy.
/// Each line keeps its trailing white space, as in the text.
pub fn lines(text: &str, point_size: f64, weight: f64, width: f64) -> Vec<String> {
    if text.is_empty() || !(width > 0.) {
        return vec![text.to_string()];
    }
    let ranges: Vec<NSRange> = autoreleasepool(|_| unsafe {
        let string = NSString::from_str(text);
        let font: Retained<AnyObject> = msg_send![class!(NSFont), systemFontOfSize: point_size, weight: weight];
        let style: Retained<AnyObject> = msg_send![class!(NSMutableParagraphStyle), new];
        // `.standard`
        let _: () = msg_send![&*style, setLineBreakStrategy: 0xFFFFusize];
        let (font_key, style_key) = (NSString::from_str("NSFont"), NSString::from_str("NSParagraphStyle"));
        let attributes: Retained<NSDictionary<NSString, AnyObject>> =
            NSDictionary::from_retained_objects(&[&*font_key, &*style_key], &[font, style]);
        let storage: Allocated<AnyObject> = msg_send![class!(NSTextStorage), alloc];
        let storage: Retained<AnyObject> = msg_send![storage, initWithString: &*string, attributes: &*attributes];
        let layout: Retained<AnyObject> = msg_send![class!(NSLayoutManager), new];
        let container: Allocated<AnyObject> = msg_send![class!(NSTextContainer), alloc];
        let container: Retained<AnyObject> = msg_send![container, initWithSize: NSSize::new(width, 1.0e6)];
        let _: () = msg_send![&*container, setLineFragmentPadding: 0.0f64];
        let _: () = msg_send![&*layout, addTextContainer: &*container];
        let _: () = msg_send![&*storage, addLayoutManager: &*layout];
        let glyphs: usize = msg_send![&*layout, numberOfGlyphs];
        let mut ranges = Vec::new();
        let mut glyph = 0usize;
        while glyph < glyphs {
            let mut fragment = NSRange::new(0, 0);
            let _: NSRect = msg_send![&*layout, lineFragmentRectForGlyphAtIndex: glyph, effectiveRange: &mut fragment];
            if fragment.length == 0 {
                break;
            }
            let characters: NSRange = msg_send![
                &*layout,
                characterRangeForGlyphRange: fragment,
                actualGlyphRange: std::ptr::null_mut::<NSRange>()
            ];
            ranges.push(characters);
            glyph = fragment.location + fragment.length;
        }
        let _ = NSPoint::new(0., 0.);
        ranges
    });
    if ranges.is_empty() {
        return vec![text.to_string()];
    }
    // UTF-16 offsets to byte offsets.
    let mut byte_at_utf16 = Vec::with_capacity(text.len() + 1);
    for (byte, ch) in text.char_indices() {
        for _ in 0..ch.len_utf16() {
            byte_at_utf16.push(byte);
        }
    }
    byte_at_utf16.push(text.len());
    let at = |utf16: usize| byte_at_utf16.get(utf16).copied().unwrap_or(text.len());
    ranges.iter().map(|r| text[at(r.location)..at(r.location + r.length)].to_string()).collect()
}

/// `text` with a line feed where SwiftUI wraps it in a column `width`
/// points wide (in place of the white space the line ends with). Draw the
/// result without wrapping.
pub fn with_line_breaks(text: &str, point_size: f64, weight: f64, width: f64) -> String {
    let lines = lines(text, point_size, weight, width);
    let mut out = String::with_capacity(text.len() + lines.len());
    let count = lines.len();
    for (index, line) in lines.into_iter().enumerate() {
        if index + 1 == count || line.ends_with('\n') {
            out.push_str(&line);
        } else {
            out.push_str(line.trim_end_matches([' ', '\t']));
            out.push('\n');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_line_is_not_one_short_word() {
        let text = "Good morning everyone, thank you for joining the product review.";
        assert_eq!(
            lines(text, 13., REGULAR, 380.),
            ["Good morning everyone, thank you for joining the ".to_string(), "product review.".to_string()]
        );
        assert_eq!(with_line_breaks(text, 13., REGULAR, 380.), "Good morning everyone, thank you for joining the\nproduct review.");
        assert_eq!(with_line_breaks("Yes, loud and clear.", 13., REGULAR, 380.), "Yes, loud and clear.");
        assert_eq!(with_line_breaks("", 13., REGULAR, 380.), "");
        assert_eq!(with_line_breaks("Καλημέρα σε όλους", 13., REGULAR, 0.), "Καλημέρα σε όλους");
    }

    #[test]
    fn lines_cover_the_text() {
        let text = "Before we start: the numbers of last week are in the shared folder, and I would like everyone to look at the third page, because the conversion rate there is not what we expected when we planned the quarter.";
        let lines = lines(text, 13., REGULAR, 380.);
        assert_eq!(lines.len(), 4);
        assert_eq!(lines.concat(), text);
        let greek = "Καλημέρα σε όλους, ευχαριστώ που ήρθατε στη σημερινή μας συνάντηση για την ανασκόπηση του προϊόντος.";
        assert_eq!(super::lines(greek, 13., REGULAR, 200.).concat(), greek);
    }
}
