//! Multipart JPEG (`mpjpeg`), the camera stream of the approved encoder's `camera-video`
//! plan: each frame a boundary and headers, one of them `Content-Length`, a blank line,
//! then that many bytes of JPEG. Only the headers are read here, inside bounded lines; the
//! host bounds the frame, reads it and checks it is a JPEG.
use std::io::{BufRead, Read};

/// The longest header line read, its line end included.
pub const LINE_BYTES: u64 = 256;
/// The most header lines read before a frame, the boundary and the blank line included.
pub const LINES: usize = 8;

/// Why no frame length was read.
#[derive(Debug)]
pub enum HeaderError {
    /// The stream ended, or a line was longer than [`LINE_BYTES`].
    Ended,
    /// [`LINES`] lines passed without a `Content-Length` and the blank line after it.
    Invalid,
    /// The stream could not be read, or a line was not UTF-8.
    Read(std::io::Error),
}

/// Read the headers of the next frame from `stream` and return its `Content-Length`,
/// leaving `stream` at the frame's first byte. The length is as the stream says it; the
/// host decides how long a frame may be.
pub fn frame_length(stream: &mut impl BufRead) -> Result<usize, HeaderError> {
    let mut length = None;
    for _ in 0..LINES {
        let mut line = String::new();
        let n = stream.take(LINE_BYTES).read_line(&mut line).map_err(HeaderError::Read)?;
        if n == 0 || !line.ends_with('\n') {
            return Err(HeaderError::Ended);
        }
        if let Some((_, value)) = line.split_once(':').filter(|(name, _)| name.eq_ignore_ascii_case("content-length")) {
            length = value.trim().parse::<usize>().ok();
        }
        if line.trim().is_empty() {
            if let Some(length) = length {
                return Ok(length);
            }
        }
    }
    Err(HeaderError::Invalid)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(bytes: &[u8]) -> (Result<usize, HeaderError>, Vec<u8>) {
        let mut stream = bytes;
        let length = frame_length(&mut stream);
        (length, stream.to_vec())
    }

    #[test]
    fn a_frame_length_is_read_and_the_stream_left_at_its_bytes() {
        let (length, rest) = read(b"--ffmpeg\r\nContent-Type: image/jpeg\r\nContent-Length: 4\r\n\r\n\xff\xd8\xff\xd9--ffmpeg\r\n");
        assert_eq!(length.unwrap(), 4);
        assert_eq!(rest, b"\xff\xd8\xff\xd9--ffmpeg\r\n");
        // Any case of the name, and a bare line feed.
        assert_eq!(read(b"content-LENGTH:  10 \n\n").0.unwrap(), 10);
        // A blank line before the length is a part boundary's gap, not the end.
        assert_eq!(read(b"\r\n--b\r\nContent-Length: 3\r\n\r\nabc").0.unwrap(), 3);
        // The last length before the blank line counts.
        assert_eq!(read(b"Content-Length: 3\r\nContent-Length: 5\r\n\r\n").0.unwrap(), 5);
        // The host decides what is too long or empty.
        assert_eq!(read(b"Content-Length: 0\r\n\r\n").0.unwrap(), 0);
        assert_eq!(read(b"Content-Length: 16777217\r\n\r\n").0.unwrap(), 16_777_217);
    }

    #[test]
    fn a_stream_that_ends_or_has_a_long_line_has_no_frame() {
        assert!(matches!(read(b"").0, Err(HeaderError::Ended)));
        assert!(matches!(read(b"Content-Length: 3\r\n").0, Err(HeaderError::Ended)));
        assert!(matches!(read(b"Content-Length: 3").0, Err(HeaderError::Ended)));
        assert!(matches!(read(&[b'x'; 257]).0, Err(HeaderError::Ended)));
        let mut long = vec![b'x'; LINE_BYTES as usize - 1];
        long.extend_from_slice(b"\nContent-Length: 1\n\n");
        assert_eq!(read(&long).0.unwrap(), 1);
        let mut longer = vec![b'x'; LINE_BYTES as usize];
        longer.extend_from_slice(b"\nContent-Length: 1\n\n");
        assert!(matches!(read(&longer).0, Err(HeaderError::Ended)));
    }

    #[test]
    fn headers_without_a_length_end_after_their_bound() {
        assert!(matches!(read(&b"\r\n".repeat(LINES + 1)).0, Err(HeaderError::Invalid)));
        assert!(matches!(read(b"Content-Length: many\r\n\r\n\r\n\r\n\r\n\r\n\r\n\r\n\r\n").0, Err(HeaderError::Invalid)));
        // A length past the eighth line is not read.
        let mut late = b"X: y\r\n".repeat(LINES - 1);
        late.extend_from_slice(b"Content-Length: 1\r\n\r\n");
        assert!(matches!(read(&late).0, Err(HeaderError::Invalid)));
        let mut last = b"X: y\r\n".repeat(LINES - 2);
        last.extend_from_slice(b"Content-Length: 1\r\n\r\n");
        assert_eq!(read(&last).0.unwrap(), 1);
    }

    #[test]
    fn a_header_that_is_not_text_is_a_read_error() {
        assert!(matches!(read(b"Content-Length: \xff\r\n\r\n").0, Err(HeaderError::Read(_))));
    }
}
