//! Rewriting a name-keyed `CFF ` table as a CID-keyed one.
//!
//! # Why this exists
//!
//! PDF embeds a CFF font through `CIDFontType0`, and the specification says
//! that when the embedded font is *not* CID-keyed the CIDs are glyph indices.
//! That is a rule a reader has to know and apply, and readers were observed
//! disagreeing about it (ADR-0008). A font that really *is* CID-keyed, with an
//! identity mapping from CID to glyph, asks nothing of anyone: it says what it
//! means in the font itself.
//!
//! So this is a correctness measure rather than a workaround for a particular
//! reader — ADR-0008 records that the failure which prompted it could not be
//! reproduced once there was something to compare against. What it unlocks is
//! real either way: a PostScript-flavoured font can be embedded as *text*
//! rather than drawn as outlines.
//!
//! # What changes, and what does not
//!
//! The charstrings are copied **byte for byte**, as are the global and local
//! subroutines and the operands of the private dictionary. Nothing about any
//! glyph's shape is re-encoded, so nothing about it can be got wrong. What is
//! rewritten is the scaffolding around them:
//!
//! - a `ROS` operator naming the Adobe-Identity-0 character collection,
//! - a `charset` mapping glyph *n* to CID *n*,
//! - an `FDSelect` sending every glyph to a single font dictionary,
//! - an `FDArray` holding that dictionary, which carries the private DICT that
//!   the top dictionary used to carry itself.
//!
//! # Offsets, and the trick that makes them tractable
//!
//! A CFF top dictionary holds absolute offsets to things that come after it, so
//! its own length changes what those offsets are. CFF also encodes an integer
//! in as few bytes as it can, which makes the length depend on the values.
//!
//! Every offset here is written in the five-byte form regardless of magnitude.
//! The dictionary's length is then fixed before its contents are known, so two
//! passes suffice: one to learn the sizes, one to write the answers.

use crate::cff::{Index, dict_get, parse_dict};

// DICT operators this module writes or looks for.
const CHARSET: u16 = 15;
const CHARSTRINGS: u16 = 17;
const PRIVATE: u16 = 18;
const SUBRS: u16 = 19;
const FONT_MATRIX: u16 = 1207;
const ROS: u16 = 1230;
const CID_COUNT: u16 = 1234;
const FD_ARRAY: u16 = 1236;
const FD_SELECT: u16 = 1237;

/// The two strings added so `ROS` can name Adobe-Identity-0.
///
/// The standard strings run to SID 390, so the first added one is 391.
const REGISTRY_SID: f64 = 391.0;
const ORDERING_SID: f64 = 392.0;

/// Rewrites a name-keyed `CFF ` table as a CID-keyed one.
///
/// Returns `None` for a font that is already CID-keyed — it needs nothing done
/// to it — and for one this cannot read.
pub fn to_cid_keyed(data: &[u8]) -> Option<Vec<u8>> {
    let header_size = usize::from(*data.get(2)?);
    let (names, pos) = Index::parse(data, header_size)?;
    let (top_dicts, pos) = Index::parse(data, pos)?;
    let (_strings, pos) = Index::parse(data, pos)?;
    let (_global, global_end) = Index::parse(data, pos)?;
    let global_bytes = data.get(pos..global_end)?;

    let top = parse_dict(top_dicts.get(0)?);
    if dict_get(&top, ROS).is_some() {
        return None;
    }

    let charstrings_at = *dict_get(&top, CHARSTRINGS)?.first()? as usize;
    let (charstrings, charstrings_end) = Index::parse(data, charstrings_at)?;
    let charstrings_bytes = data.get(charstrings_at..charstrings_end)?;
    let glyphs = charstrings.len();
    if glyphs < 2 {
        return None;
    }

    // The private dictionary, and the local subroutines it points at. Both are
    // copied; only the Subrs offset inside the dictionary has to be restated,
    // because it is relative to the dictionary's own position and the
    // dictionary is about to move.
    let private = dict_get(&top, PRIVATE)?;
    let (private_size, private_at) = (*private.first()? as usize, *private.get(1)? as usize);
    let private_data = data.get(private_at..private_at.checked_add(private_size)?)?;
    let private_dict = parse_dict(private_data);
    let local_bytes: &[u8] = match dict_get(&private_dict, SUBRS).and_then(|v| v.first()) {
        Some(offset) => {
            let at = private_at.checked_add(*offset as usize)?;
            let (_, end) = Index::parse(data, at)?;
            data.get(at..end)?
        }
        None => &[],
    };
    let private_dict_bytes = rebuild_private(&private_dict, !local_bytes.is_empty());

    let strings = write_index(&[b"Adobe".as_slice(), b"Identity".as_slice()]);
    let name = write_index(&[names.get(0).unwrap_or(b"Converted")]);
    let charset = identity_charset(glyphs);
    let fdselect = single_fdselect(glyphs);

    // Two passes over the same fixed-width layout: the first learns where
    // everything lands, the second writes those answers into the dictionaries.
    let mut at = Offsets::default();
    for _ in 0..2 {
        let top_dict = write_top_dict(&top, glyphs, at);
        let mut cursor = HEADER_SIZE
            + name.len()
            + write_index(&[top_dict.as_slice()]).len()
            + strings.len()
            + global_bytes.len();
        at.charset = cursor;
        cursor += charset.len();
        at.fdselect = cursor;
        cursor += fdselect.len();
        at.charstrings = cursor;
        cursor += charstrings_bytes.len();
        at.fdarray = cursor;
        cursor += write_index(&[write_font_dict(private_dict_bytes.len(), 0).as_slice()]).len();
        at.private = cursor;
    }

    let top_dict = write_top_dict(&top, glyphs, at);
    let fdarray = write_index(&[write_font_dict(private_dict_bytes.len(), at.private).as_slice()]);

    let mut out = Vec::with_capacity(data.len() + 64);
    out.extend_from_slice(&[1, 0, HEADER_SIZE as u8, 4]);
    out.extend_from_slice(&name);
    out.extend_from_slice(&write_index(&[top_dict.as_slice()]));
    out.extend_from_slice(&strings);
    out.extend_from_slice(global_bytes);
    debug_assert_eq!(out.len(), at.charset, "the charset did not land where it was promised");
    out.extend_from_slice(&charset);
    out.extend_from_slice(&fdselect);
    out.extend_from_slice(charstrings_bytes);
    out.extend_from_slice(&fdarray);
    debug_assert_eq!(out.len(), at.private, "the private DICT did not land where it was promised");
    out.extend_from_slice(&private_dict_bytes);
    out.extend_from_slice(local_bytes);
    Some(out)
}

/// A CFF header is four bytes: major, minor, its own size, and the offset size.
const HEADER_SIZE: usize = 4;

/// Where each part of the rewritten table starts.
#[derive(Clone, Copy, Default)]
struct Offsets {
    charset: usize,
    fdselect: usize,
    charstrings: usize,
    fdarray: usize,
    private: usize,
}

/// The private dictionary, with its Subrs offset restated.
///
/// Written with a fixed-width offset so the dictionary's own length is known
/// before the offset it must contain is — the local subroutines follow
/// immediately, so that length *is* the offset.
fn rebuild_private(source: &[(u16, Vec<f64>)], has_subrs: bool) -> Vec<u8> {
    let mut out = Vec::new();
    for (key, operands) in source {
        if *key == SUBRS {
            continue;
        }
        for operand in operands {
            encode_number(*operand, &mut out);
        }
        encode_operator(*key, &mut out);
    }
    if has_subrs {
        // Five operand bytes plus one or two operator bytes, all known.
        let subrs_at = out.len() + 6;
        encode_fixed(subrs_at as i32, &mut out);
        encode_operator(SUBRS, &mut out);
    }
    out
}

/// The top dictionary of the rewritten font.
fn write_top_dict(source: &[(u16, Vec<f64>)], glyphs: usize, at: Offsets) -> Vec<u8> {
    let mut out = Vec::new();
    encode_number(REGISTRY_SID, &mut out);
    encode_number(ORDERING_SID, &mut out);
    encode_number(0.0, &mut out);
    encode_operator(ROS, &mut out);

    // Copied rather than assumed: a font is free to declare a different em, and
    // every coordinate in every glyph would be wrong by that factor.
    if let Some(matrix) = dict_get(source, FONT_MATRIX) {
        for value in matrix {
            encode_real(*value, &mut out);
        }
        encode_operator(FONT_MATRIX, &mut out);
    }
    encode_number(glyphs as f64, &mut out);
    encode_operator(CID_COUNT, &mut out);

    for (key, value) in [
        (CHARSET, at.charset),
        (CHARSTRINGS, at.charstrings),
        (FD_ARRAY, at.fdarray),
        (FD_SELECT, at.fdselect),
    ] {
        encode_fixed(value as i32, &mut out);
        encode_operator(key, &mut out);
    }
    out
}

/// The single font dictionary every glyph is routed to.
fn write_font_dict(private_size: usize, private_at: usize) -> Vec<u8> {
    let mut out = Vec::new();
    encode_fixed(private_size as i32, &mut out);
    encode_fixed(private_at as i32, &mut out);
    encode_operator(PRIVATE, &mut out);
    out
}

/// A charset mapping glyph *n* to CID *n*.
///
/// Format 2, one range. Glyph zero is `.notdef` and is not listed: its CID is
/// zero by definition, which is why the range starts at one.
fn identity_charset(glyphs: usize) -> Vec<u8> {
    let mut out = vec![2];
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&((glyphs - 2) as u16).to_be_bytes());
    out
}

/// An FDSelect sending every glyph to font dictionary zero.
fn single_fdselect(glyphs: usize) -> Vec<u8> {
    let mut out = vec![3];
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.push(0);
    out.extend_from_slice(&(glyphs as u16).to_be_bytes());
    out
}

/// Writes an INDEX around a list of entries.
fn write_index(entries: &[&[u8]]) -> Vec<u8> {
    if entries.is_empty() {
        return vec![0, 0];
    }
    let total: usize = entries.iter().map(|entry| entry.len()).sum();
    // Offsets are one-based, so the last is `total + 1` and that is what has to
    // fit.
    let offset_size = match total + 1 {
        n if n <= 0xFF => 1usize,
        n if n <= 0xFFFF => 2,
        n if n <= 0x00FF_FFFF => 3,
        _ => 4,
    };
    let mut out = Vec::new();
    out.extend_from_slice(&(entries.len() as u16).to_be_bytes());
    out.push(offset_size as u8);
    let push = |value: usize, out: &mut Vec<u8>| {
        let bytes = value.to_be_bytes();
        out.extend_from_slice(&bytes[bytes.len() - offset_size..]);
    };
    let mut offset = 1usize;
    push(offset, &mut out);
    for entry in entries {
        offset += entry.len();
        push(offset, &mut out);
    }
    for entry in entries {
        out.extend_from_slice(entry);
    }
    out
}

/// Encodes a DICT operator, one byte or two.
fn encode_operator(key: u16, out: &mut Vec<u8>) {
    if key >= 1200 {
        out.push(12);
        out.push((key - 1200) as u8);
    } else {
        out.push(key as u8);
    }
}

/// Encodes a DICT operand as compactly as it goes.
fn encode_number(value: f64, out: &mut Vec<u8>) {
    if value.fract() != 0.0 || !value.is_finite() {
        encode_real(value, out);
        return;
    }
    let v = value as i32;
    match v {
        -107..=107 => out.push((v + 139) as u8),
        108..=1131 => {
            let d = v - 108;
            out.push(((d >> 8) + 247) as u8);
            out.push((d & 0xFF) as u8);
        }
        -1131..=-108 => {
            let d = -v - 108;
            out.push(((d >> 8) + 251) as u8);
            out.push((d & 0xFF) as u8);
        }
        -32768..=32767 => {
            out.push(28);
            out.extend_from_slice(&(v as i16).to_be_bytes());
        }
        _ => encode_fixed(v, out),
    }
}

/// Encodes an operand in the five-byte form, whatever its magnitude.
///
/// Used for every offset, so that a dictionary's length does not depend on the
/// values it happens to hold — which is what makes it possible to know where
/// something lands before deciding what to write there.
fn encode_fixed(value: i32, out: &mut Vec<u8>) {
    out.push(29);
    out.extend_from_slice(&value.to_be_bytes());
}

/// Encodes a real operand in CFF's nibble form.
fn encode_real(value: f64, out: &mut Vec<u8>) {
    let mut nibbles: Vec<u8> = Vec::new();
    let text = format!("{value:?}");
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '0'..='9' => nibbles.push(c as u8 - b'0'),
            '.' => nibbles.push(0xA),
            '-' => nibbles.push(0xE),
            'e' | 'E' => {
                if chars.peek() == Some(&'-') {
                    chars.next();
                    nibbles.push(0xC);
                } else {
                    if chars.peek() == Some(&'+') {
                        chars.next();
                    }
                    nibbles.push(0xB);
                }
            }
            _ => {}
        }
    }
    nibbles.push(0xF);
    if nibbles.len() % 2 == 1 {
        nibbles.push(0xF);
    }
    out.push(30);
    for pair in nibbles.chunks(2) {
        out.push((pair[0] << 4) | pair[1]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_index_of_nothing_is_two_zero_bytes() {
        assert_eq!(write_index(&[]), vec![0, 0]);
    }

    #[test]
    fn an_index_round_trips_through_the_parser() {
        let entries: Vec<&[u8]> = vec![b"one", b"", b"three three three"];
        let bytes = write_index(&entries);
        let (index, end) = Index::parse(&bytes, 0).expect("parses");
        assert_eq!(end, bytes.len(), "the parser must consume exactly what was written");
        assert_eq!(index.len(), 3);
        for (n, expected) in entries.iter().enumerate() {
            assert_eq!(index.get(n), Some(*expected), "entry {n}");
        }
    }

    #[test]
    fn numbers_round_trip_through_the_dict_parser() {
        for value in [0.0, 1.0, -1.0, 107.0, 108.0, -108.0, 1131.0, 32767.0, -32768.0, 70000.0] {
            let mut bytes = Vec::new();
            encode_number(value, &mut bytes);
            encode_operator(CHARSTRINGS, &mut bytes);
            let dict = parse_dict(&bytes);
            assert_eq!(
                dict_get(&dict, CHARSTRINGS).and_then(|v| v.first().copied()),
                Some(value),
                "{value} did not survive"
            );
        }
    }

    #[test]
    fn a_five_byte_offset_is_always_five_bytes() {
        for value in [0, 1, 1000, 1_000_000] {
            let mut bytes = Vec::new();
            encode_fixed(value, &mut bytes);
            assert_eq!(bytes.len(), 5, "{value} was not written in the fixed form");
        }
    }

    #[test]
    fn reals_round_trip_through_the_dict_parser() {
        for value in [0.001, -0.5, 1.5, 0.0001] {
            let mut bytes = Vec::new();
            encode_real(value, &mut bytes);
            encode_operator(FONT_MATRIX, &mut bytes);
            let dict = parse_dict(&bytes);
            let back = dict_get(&dict, FONT_MATRIX).and_then(|v| v.first().copied());
            let back = back.unwrap_or(f64::NAN);
            assert!((back - value).abs() < 1e-12, "{value} came back as {back}");
        }
    }

    #[test]
    fn a_two_byte_operator_is_written_the_way_it_is_read() {
        let mut bytes = Vec::new();
        encode_number(3.0, &mut bytes);
        encode_operator(ROS, &mut bytes);
        assert_eq!(parse_dict(&bytes), vec![(ROS, vec![3.0])]);
    }
}
