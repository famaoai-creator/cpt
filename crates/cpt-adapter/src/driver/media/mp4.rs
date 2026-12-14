//! MP4 (ISO BMFF) as cpt checks it before keeping a video: the approved encoder's
//! fragmented output, and a generated video from a media API. Only box headers are read,
//! inside bounded slices; nothing searches the encoded data or decodes a codec.

/// The box at the start of `data` (its kind and body), moving `data` past it. Its size is
/// 32-bit, 64-bit (size 1), or to the end of `data` (size 0). `None`: shorter than its
/// header, or longer than `data`.
pub fn next_box<'a>(data: &mut &'a [u8]) -> Option<([u8; 4], &'a [u8])> {
    let kind: [u8; 4] = data.get(4..8)?.try_into().ok()?;
    let (len, header) = match u32::from_be_bytes(data.get(..4)?.try_into().ok()?) {
        0 => (data.len() as u64, 8),
        1 => (u64::from_be_bytes(data.get(8..16)?.try_into().ok()?), 16),
        n => (u64::from(n), 8),
    };
    if len < header || len > data.len() as u64 {
        return None;
    }
    let body = &data[header as usize..len as usize];
    *data = &data[len as usize..];
    Some((kind, body))
}

/// The frames of a fragmented MP4 with one video track (the approved encoder's output):
/// `ftyp`, `moov`, then `moof`/`mdat` pairs, each fragment one `traf` whose `trun`s count
/// its frames, and `mfra` last. Box sizes are read as [`next_box`] reads them. `None`: not
/// that, or truncated.
pub fn fragmented_frames(mut bytes: &[u8]) -> Option<u64> {
    for expected in [b"ftyp", b"moov"] {
        if &next_box(&mut bytes)?.0 != expected {
            return None;
        }
    }
    let mut total = 0u64;
    loop {
        match next_box(&mut bytes)? {
            (kind, fragment) if &kind == b"moof" => {
                total = total.checked_add(fragment_frames(fragment)?)?;
                let (kind, data) = next_box(&mut bytes)?;
                if &kind != b"mdat" || data.is_empty() {
                    return None;
                }
            }
            (kind, _) if &kind == b"mfra" && bytes.is_empty() && total > 0 => return Some(total),
            _ => return None,
        }
    }
}

fn fragment_frames(mut fragment: &[u8]) -> Option<u64> {
    let mut frames = 0u64;
    let mut track = false;
    while !fragment.is_empty() {
        let (kind, mut data) = next_box(&mut fragment)?;
        if &kind != b"traf" {
            continue;
        }
        if track {
            return None;
        }
        track = true;
        while !data.is_empty() {
            let (kind, body) = next_box(&mut data)?;
            if &kind == b"trun" {
                // FullBox version/flags, then sample_count.
                let samples = u32::from_be_bytes(body.get(4..8)?.try_into().ok()?);
                frames = frames.checked_add(u64::from(samples))?;
            }
        }
    }
    (frames > 0).then_some(frames)
}

/// Whether `data` is a whole MP4 with a video track and media: `ftyp` first (its brands at
/// least 8 bytes), a `moov/trak/mdia/hdlr` whose handler is `vide`, and a non-empty `mdat`,
/// every box within its parent and nothing after the last.
pub fn is_video(data: &[u8]) -> bool {
    data.get(4..8) == Some(b"ftyp") && has_box(data, &[b"moov", b"trak", b"mdia", b"hdlr"]) && has_box(data, &[b"mdat"])
}

// Recurses only along `path` (at most its length deep), never into other boxes.
fn has_box(mut data: &[u8], path: &[&[u8; 4]]) -> bool {
    let mut found = false;
    while !data.is_empty() {
        let Some((kind, body)) = next_box(&mut data) else { return false };
        if &kind == b"ftyp" && body.len() < 8 {
            return false;
        }
        if &kind == path[0] {
            found |= match &kind {
                b"hdlr" => body.get(8..12) == Some(b"vide"),
                b"mdat" => !body.is_empty(),
                _ => has_box(body, &path[1..]),
            };
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn atom(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
        [((body.len() + 8) as u32).to_be_bytes().as_slice(), name, body].concat()
    }

    #[test]
    fn a_fragmented_mp4_needs_a_complete_fragment_and_trailer() {
        let run = atom(b"trun", &[0, 0, 0, 0, 0, 0, 0, 5]);
        let fragment = atom(b"moof", &atom(b"traf", &run));
        let pair = [fragment, atom(b"mdat", b"trun")].concat();
        let bytes = [atom(b"ftyp", &[]), atom(b"moov", &[]), pair.clone(), pair, atom(b"mfra", &[])].concat();
        for n in 0..bytes.len() {
            assert_eq!(fragmented_frames(&bytes[..n]), None);
        }
        assert_eq!(fragmented_frames(&bytes), Some(10));
        assert_eq!(fragment_frames(&atom(b"traf", &atom(b"trun", &[0; 7]))), None);
        assert_eq!(fragment_frames(&[0; 8]), None);
        // Two tracks in one fragment: not the approved encoder's.
        assert_eq!(fragment_frames(&[atom(b"traf", &run), atom(b"traf", &run)].concat()), None);
    }

    #[test]
    fn a_video_needs_a_video_track_and_media_and_no_truncated_box() {
        let audio = b"\0\0\0\x10ftypisom0000\0\0\0\x2cmoov\0\0\0\x24trak\0\0\0\x1cmdia\0\0\0\x14hdlr00000000soun\0\0\0\x09mdatY";
        assert!(!is_video(audio));
        let mut video = audio.to_vec();
        video[56..60].copy_from_slice(b"vide");
        assert!(is_video(&video));
        for i in 0..video.len() {
            assert!(!is_video(&video[..i]));
        }
        // A 64-bit size, and a last box that runs to the end.
        let large = [&[0, 0, 0, 1][..], b"mdat", &17u64.to_be_bytes(), b"Y"].concat();
        assert!(is_video(&[&video[..52 + 8], &large].concat()));
        assert!(is_video(&[&video[..52 + 8], &[0, 0, 0, 0][..], b"mdatY"].concat()));
        assert!(!is_video(&[&video[..], &[0, 0, 0]].concat()), "bytes after the last box");
    }

    #[test]
    fn a_box_is_never_read_past_its_parent() {
        let mut d: &[u8] = &[0, 0, 0, 9, b'a', b'b', b'c', b'd'];
        assert_eq!(next_box(&mut d), None);
        let mut d: &[u8] = &[0, 0, 0, 4, b'a', b'b', b'c', b'd'];
        assert_eq!(next_box(&mut d), None);
        let mut d: &[u8] = &[0, 0, 0, 1, b'a', b'b', b'c', b'd', 0, 0, 0, 0, 0, 0, 0, 8];
        assert_eq!(next_box(&mut d), None, "a 64-bit size smaller than its header");
    }

    // The same boxes written with 64-bit sizes, the last one running to the end.
    fn atom64(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
        [&[0, 0, 0, 1][..], name, &((body.len() + 16) as u64).to_be_bytes(), body].concat()
    }

    fn to_end(name: &[u8; 4], body: &[u8]) -> Vec<u8> {
        [&[0, 0, 0, 0][..], name, body].concat()
    }

    #[test]
    fn a_box_size_written_another_way_reads_the_same() {
        for (put, last) in [(atom as fn(&[u8; 4], &[u8]) -> Vec<u8>, atom as fn(&[u8; 4], &[u8]) -> Vec<u8>), (atom64, atom64), (atom, to_end)] {
            let fragment = put(b"moof", &put(b"traf", &put(b"trun", &[0, 0, 0, 0, 0, 0, 0, 3])));
            let bytes = [put(b"ftyp", &[]), put(b"moov", &[]), fragment, put(b"mdat", b"x"), last(b"mfra", &[])].concat();
            assert_eq!(fragmented_frames(&bytes), Some(3));
            let empty = [put(b"ftyp", &[]), put(b"moov", &[]), put(b"moof", &put(b"traf", &[])), put(b"mdat", b"x"), last(b"mfra", &[])].concat();
            assert_eq!(fragmented_frames(&empty), None, "a fragment without frames");
            let hdlr = put(b"hdlr", b"00000000vide");
            let video = [put(b"ftyp", b"isom0000"), put(b"moov", &put(b"trak", &put(b"mdia", &hdlr))), last(b"mdat", b"Y")].concat();
            assert!(is_video(&video));
            assert!(!is_video(&[put(b"ftyp", b"isom0000"), last(b"mdat", b"Y")].concat()), "no video track");
        }
    }

    #[test]
    fn any_change_to_one_byte_is_read_without_a_panic() {
        let run = atom(b"trun", &[0, 0, 0, 0, 0, 0, 0, 5]);
        let fragmented = [atom(b"ftyp", &[]), atom(b"moov", &[]), atom(b"moof", &atom(b"traf", &run)), atom(b"mdat", b"x"), atom(b"mfra", &[])].concat();
        let hdlr = atom(b"hdlr", b"00000000vide");
        let video = [atom(b"ftyp", b"isom0000"), atom(b"moov", &atom(b"trak", &atom(b"mdia", &hdlr))), atom(b"mdat", b"Y")].concat();
        // The trun's sample_count: the only bytes that may change the count read.
        let trun = fragmented.windows(4).position(|w| w == b"trun").unwrap();
        let count = trun + 8..trun + 12;
        for sample in [fragmented, video] {
            for i in 0..sample.len() {
                for byte in [0, 1, 7, 8, 0x7f, 0xff] {
                    let mut mutated = sample.clone();
                    mutated[i] = byte;
                    if let Some(frames) = fragmented_frames(&mutated) {
                        assert!(frames == 5 || count.contains(&i), "byte {i} set to {byte} read {frames} frames");
                    }
                    is_video(&mutated);
                    let mut rest = mutated.as_slice();
                    while next_box(&mut rest).is_some() {}
                }
            }
        }
    }
}
