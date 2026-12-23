//! `data:` URIs, which is how an SVG file carries a raster image inside itself.
//!
//! `rgb.svg` in the reference decks is a 35 KB PNG wrapped in an `<image>`
//! element, and `TernaryArrow.svg` embeds a JPEG the same way. Neither can be
//! drawn without decoding the base64.

/// Decodes a `data:` URI's payload.
///
/// Returns `None` for anything that is not a base64 `data:` URI — a reference
/// to a file beside the SVG is legal and none of the decks' assets use one, so
/// the caller reports it rather than guessing at a path.
///
/// The media type is deliberately ignored. What the bytes are is decided by
/// sniffing them, which is what the image decoder does anyway and is right more
/// often than the label: exporters mislabel PNGs as JPEGs.
pub fn decode(uri: &str) -> Option<Vec<u8>> {
    let rest = uri.trim().strip_prefix("data:")?;
    let comma = rest.find(',')?;
    let meta = &rest[..comma];
    if !meta.split(';').any(|part| part.trim().eq_ignore_ascii_case("base64")) {
        // Percent-encoded text payloads are legal and hold SVG or text, never
        // the raster images this exists for.
        return None;
    }
    base64(&rest[comma + 1..])
}

/// Decodes base64, ignoring whitespace.
///
/// Whitespace matters here rather than being pedantry: exporters wrap the
/// payload at seventy-six columns, so a decoder that rejects newlines rejects
/// every real file.
pub fn base64(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let mut accumulator: u32 = 0;
    let mut bits = 0u32;
    let mut padding = 0usize;

    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => u32::from(byte - b'A'),
            b'a'..=b'z' => u32::from(byte - b'a') + 26,
            b'0'..=b'9' => u32::from(byte - b'0') + 52,
            b'+' => 62,
            b'/' => 63,
            // The URL-safe alphabet. Not what an SVG exporter writes, but
            // accepting it costs two lines and rejecting it would be a puzzle.
            b'-' => 62,
            b'_' => 63,
            b'=' => {
                padding += 1;
                continue;
            }
            b' ' | b'\t' | b'\r' | b'\n' => continue,
            _ => return None,
        };
        if padding > 0 {
            // Data after the padding means the payload is malformed.
            return None;
        }
        accumulator = (accumulator << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((accumulator >> bits) as u8);
            accumulator &= (1 << bits) - 1;
        }
    }

    // Leftover bits must be zero and fewer than a byte; anything else is a
    // truncated payload rather than a complete one.
    if bits >= 8 || accumulator != 0 {
        return None;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_decodes_the_classic_examples() {
        assert_eq!(base64("TWFu").as_deref(), Some(&b"Man"[..]));
        assert_eq!(base64("TWE=").as_deref(), Some(&b"Ma"[..]));
        assert_eq!(base64("TQ==").as_deref(), Some(&b"M"[..]));
        assert_eq!(base64("").as_deref(), Some(&b""[..]));
    }

    #[test]
    fn whitespace_is_ignored() {
        // Exporters wrap the payload at seventy-six columns. A decoder that
        // rejects newlines rejects every real file.
        assert_eq!(base64("TWFu\n TWFu\r\n").as_deref(), Some(&b"ManMan"[..]));
    }

    #[test]
    fn the_url_safe_alphabet_works_too() {
        assert_eq!(base64("--__"), base64("++//"));
    }

    #[test]
    fn invalid_characters_are_refused() {
        assert!(base64("TW*u").is_none());
        assert!(base64("TWFu.").is_none());
    }

    #[test]
    fn data_after_padding_is_refused() {
        assert!(base64("TQ==TQ==").is_none());
    }

    #[test]
    fn a_data_uri_yields_its_payload() {
        assert_eq!(decode("data:image/png;base64,TWFu").as_deref(), Some(&b"Man"[..]));
        assert_eq!(decode("data:;base64,TWFu").as_deref(), Some(&b"Man"[..]));
        assert_eq!(
            decode("data:image/jpeg;charset=utf-8;base64,TWFu").as_deref(),
            Some(&b"Man"[..])
        );
    }

    #[test]
    fn a_non_base64_uri_is_refused_rather_than_guessed_at() {
        assert!(decode("Figures/beside.png").is_none());
        assert!(decode("data:text/plain,hello").is_none());
        assert!(decode("http://example/x.png").is_none());
    }

    #[test]
    fn hostile_input_never_panics() {
        for uri in ["", "data:", "data:,", "data:;base64", "data:;base64,", "data:;base64,="] {
            let _ = decode(uri);
        }
    }
}
