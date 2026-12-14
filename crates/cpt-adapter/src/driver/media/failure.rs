//! Why the approved media tool (ffmpeg) failed, read from the phrases of its standard error.
//! The host bounds and runs the process and words the message shown to the person; only
//! the tool's phrases are known here. Nothing of the tool's own output is returned.

/// The most of the tool's standard error [`diagnose`] reads: the host keeps no more of it.
pub const STDERR_BYTES: usize = 16 * 1024;

/// What a failed capture's standard error says went wrong.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Diagnosis {
    /// The camera does not take the frame rate asked for.
    FrameRate,
    /// The operating system refused access to the device.
    Refused,
    /// Another program holds the device.
    Busy,
    /// None of the above: the input could not be opened or gave no valid sample.
    Unknown,
}

/// Classify the tool's standard error, reading at most its first [`STDERR_BYTES`] bytes,
/// case-insensitively (ASCII). Bytes that are not UTF-8 never match a phrase.
pub fn diagnose(stderr: &[u8]) -> Diagnosis {
    let message = stderr[..stderr.len().min(STDERR_BYTES)].to_ascii_lowercase();
    let says = |phrase: &str| message.windows(phrase.len()).any(|window| window == phrase.as_bytes());
    if says("selected framerate") && says("not supported") {
        Diagnosis::FrameRate
    } else if ["permission denied", "not authorized", "access denied", "operation not permitted"].into_iter().any(says) {
        Diagnosis::Refused
    } else if says("device or resource busy") || says("in use") {
        Diagnosis::Busy
    } else {
        Diagnosis::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_failure_is_read_from_the_tools_phrases() {
        assert_eq!(diagnose(b"Selected framerate (30.000000) is not supported by the device."), Diagnosis::FrameRate);
        assert_eq!(diagnose(b"[video4linux2,v4l2 @ 0x1] Cannot open video device /dev/video0: Permission denied"), Diagnosis::Refused);
        assert_eq!(diagnose(b"Error opening input: Operation not permitted"), Diagnosis::Refused);
        assert_eq!(diagnose(b"Failed to authorize: not authorized to capture video"), Diagnosis::Refused);
        assert_eq!(diagnose(b"Could not run graph: ACCESS DENIED"), Diagnosis::Refused);
        assert_eq!(diagnose(b"ioctl(VIDIOC_STREAMON): Device or resource busy"), Diagnosis::Busy);
        assert_eq!(diagnose(b"The device is in use by another application"), Diagnosis::Busy);
        assert_eq!(diagnose(b"Input/output error"), Diagnosis::Unknown);
        assert_eq!(diagnose(b""), Diagnosis::Unknown);
    }

    #[test]
    fn the_first_phrase_in_order_wins() {
        // A frame rate both refused and busy is the frame rate; refused before busy.
        assert_eq!(diagnose(b"Selected framerate is not supported\nDevice or resource busy"), Diagnosis::FrameRate);
        assert_eq!(diagnose(b"Device or resource busy\nPermission denied"), Diagnosis::Refused);
        // The frame rate needs both of its phrases.
        assert_eq!(diagnose(b"Selected framerate (30.000000)"), Diagnosis::Unknown);
        assert_eq!(diagnose(b"pixel format not supported"), Diagnosis::Unknown);
    }

    #[test]
    fn only_the_bounded_start_is_read() {
        let mut late = vec![b'x'; STDERR_BYTES];
        late.extend_from_slice(b"Permission denied");
        assert_eq!(diagnose(&late), Diagnosis::Unknown);
        let mut split = vec![b'x'; STDERR_BYTES - 10];
        split.extend_from_slice(b"Permission denied");
        assert_eq!(diagnose(&split), Diagnosis::Unknown);
        let mut edge = vec![b'x'; STDERR_BYTES - 17];
        edge.extend_from_slice(b"Permission denied");
        assert_eq!(diagnose(&edge), Diagnosis::Refused);
    }

    #[test]
    fn bytes_that_are_not_text_do_not_match_or_break_a_phrase() {
        assert_eq!(diagnose(b"\xff\xfe Permission denied \xc3"), Diagnosis::Refused);
        assert_eq!(diagnose(b"Permission\xff denied"), Diagnosis::Unknown);
        assert_eq!(diagnose(&[0xff; 64]), Diagnosis::Unknown);
    }
}
