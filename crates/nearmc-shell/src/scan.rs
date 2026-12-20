//! Finds nearmc's prompt markers in the shell's output stream.
//!
//! The prompt hook prints `ESC ] 6973 ; <status> ; <cwd> BEL` (or `ESC \`,
//! the other string terminator: cmd's prompt cannot print BEL) before every
//! prompt. A private OSC number keeps it apart from the markers terminals and
//! prompt themes use themselves (OSC 7, OSC 133), and from nested shells.

/// The marker's start; the payload runs up to BEL.
pub const MARKER: &[u8] = b"\x1b]6973;";
const BEL: u8 = 0x07;
/// A longer "marker" is someone else's garbage: give it back as output.
const MAX_PAYLOAD: usize = 64 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum Piece {
    Output(Vec<u8>),
    /// The marker's payload: `<status>;<cwd>`.
    Marker(Vec<u8>),
}

/// Splits a byte stream into output and markers. Markers may arrive cut into
/// any number of reads.
#[derive(Debug, Default)]
pub struct Scanner {
    /// Bytes that may be the start of a marker, or a marker without its end.
    held: Vec<u8>,
}

impl Scanner {
    pub fn feed(&mut self, data: &[u8]) -> Vec<Piece> {
        let mut input = std::mem::take(&mut self.held);
        input.extend_from_slice(data);
        let mut pieces = Vec::new();
        let mut output = Vec::new();
        let mut rest = input.as_slice();
        loop {
            let Some(start) = find(rest, MARKER) else {
                // Hold back a tail that could grow into the marker.
                let keep = (1..MARKER.len()).rev().find(|&n| rest.ends_with(&MARKER[..n])).unwrap_or(0);
                output.extend_from_slice(&rest[..rest.len() - keep]);
                self.held.extend_from_slice(&rest[rest.len() - keep..]);
                break;
            };
            output.extend_from_slice(&rest[..start]);
            let payload = &rest[start + MARKER.len()..];
            match terminator(payload) {
                Some((end, len)) => {
                    if !output.is_empty() {
                        pieces.push(Piece::Output(std::mem::take(&mut output)));
                    }
                    pieces.push(Piece::Marker(payload[..end].to_vec()));
                    rest = &payload[end + len..];
                }
                None if payload.len() > MAX_PAYLOAD => {
                    // Not ours after all.
                    output.extend_from_slice(&rest[start..]);
                    break;
                }
                None => {
                    self.held.extend_from_slice(&rest[start..]);
                    break;
                }
            }
        }
        if !output.is_empty() {
            pieces.push(Piece::Output(output));
        }
        pieces
    }
}

/// Where the payload ends and how long its terminator is: BEL or `ESC \\`.
fn terminator(payload: &[u8]) -> Option<(usize, usize)> {
    payload.iter().enumerate().find_map(|(i, &b)| match b {
        BEL => Some((i, 1)),
        0x1b if payload.get(i + 1) == Some(&b'\\') => Some((i, 2)),
        _ => None,
    })
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(chunks: &[&[u8]]) -> Vec<Piece> {
        let mut scanner = Scanner::default();
        let mut pieces: Vec<Piece> = Vec::new();
        for chunk in chunks {
            for piece in scanner.feed(chunk) {
                // Glue neighbouring output for easy comparison.
                match (pieces.last_mut(), piece) {
                    (Some(Piece::Output(a)), Piece::Output(b)) => a.extend(b),
                    (_, piece) => pieces.push(piece),
                }
            }
        }
        pieces
    }

    #[test]
    fn markers_between_output() {
        let stream = b"ls\r\nfile\r\n\x1b]6973;0;/tmp\x07user$ ";
        let expected = vec![
            Piece::Output(b"ls\r\nfile\r\n".to_vec()),
            Piece::Marker(b"0;/tmp".to_vec()),
            Piece::Output(b"user$ ".to_vec()),
        ];
        assert_eq!(all(&[stream]), expected);
        // Cut anywhere, even inside the marker's start, the result is the same.
        for cut in 0..stream.len() {
            assert_eq!(all(&[&stream[..cut], &stream[cut..]]), expected, "cut at {cut}");
        }
        let bytes: Vec<&[u8]> = stream.chunks(1).collect();
        assert_eq!(all(&bytes), expected);
    }

    #[test]
    fn other_escape_sequences_pass_through() {
        let stream = b"\x1b]0;title\x07\x1b]7;file:///x\x07\x1b[1mbold\x1b[0m\x1b";
        let mut scanner = Scanner::default();
        let pieces = scanner.feed(stream);
        // The trailing ESC could start a marker: it waits for more.
        assert_eq!(pieces, vec![Piece::Output(stream[..stream.len() - 1].to_vec())]);
        assert_eq!(scanner.feed(b"[0m"), vec![Piece::Output(b"\x1b[0m".to_vec())]);
    }

    #[test]
    fn string_terminator_ends_a_marker_too() {
        assert_eq!(
            all(&[b"\x1b]6973;0;C:\\Users\x1b", b"\\C:\\Users>"]),
            vec![Piece::Marker(b"0;C:\\Users".to_vec()), Piece::Output(b"C:\\Users>".to_vec())]
        );
    }

    #[test]
    fn two_markers_in_a_row_and_a_runaway_one() {
        assert_eq!(
            all(&[b"\x1b]6973;1;/a\x07\x1b]6973;0;/b\x07"]),
            vec![Piece::Marker(b"1;/a".to_vec()), Piece::Marker(b"0;/b".to_vec())]
        );
        let mut runaway = MARKER.to_vec();
        runaway.extend(std::iter::repeat_n(b'x', MAX_PAYLOAD + 1));
        let pieces = all(&[&runaway]);
        assert_eq!(pieces, vec![Piece::Output(runaway)]);
    }
}
