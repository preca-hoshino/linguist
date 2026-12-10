//! Incremental, byte-preserving framing for server-sent events.

/// Incrementally frames SSE events across arbitrary transport chunk boundaries.
#[derive(Debug, Default)]
pub struct SseEventFramer {
    /// Accumulated incomplete event bytes.
    buffer: Vec<u8>,
    /// Maximum allowed bytes per single event frame.
    max_event_bytes: usize,
}

impl SseEventFramer {
    /// Creates a framer with a bounded maximum event size.
    #[must_use]
    pub const fn new(max_event_bytes: usize) -> Self {
        Self {
            buffer: Vec::new(),
            max_event_bytes,
        }
    }

    /// Adds a transport chunk and returns complete event frames, including their original delimiters.
    ///
    /// # Errors
    /// Returns an error if any complete or incomplete event exceeds the configured limit.
    pub fn push(&mut self, chunk: &[u8]) -> Result<Vec<Vec<u8>>, &'static str> {
        self.buffer.extend_from_slice(chunk);
        let mut events = Vec::new();
        while let Some((end, delimiter_len)) = sse_event_boundary(&self.buffer) {
            let frame_end = end + delimiter_len;
            if frame_end > self.max_event_bytes {
                return Err("SSE event exceeds configured size limit");
            }
            let tail = self.buffer.split_off(frame_end);
            events.push(std::mem::replace(&mut self.buffer, tail));
        }
        if self.buffer.len() > self.max_event_bytes {
            return Err("incomplete SSE event exceeds configured size limit");
        }
        Ok(events)
    }

    /// Takes the buffered incomplete suffix so a staged response can resume framing later.
    #[must_use]
    pub fn take_buffered(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.buffer)
    }

    /// Returns a final unterminated event, if present, when the upstream stream closes.
    #[must_use]
    pub fn finish(&mut self) -> Option<Vec<u8>> {
        if self.buffer.is_empty() {
            None
        } else {
            Some(std::mem::take(&mut self.buffer))
        }
    }
}

/// Finds a blank SSE line separator and returns its start and byte length.
fn sse_event_boundary(bytes: &[u8]) -> Option<(usize, usize)> {
    let mut line_start = 0;
    let mut cursor = 0;
    while cursor < bytes.len() {
        let current = bytes[cursor];
        if current != b'\r' && current != b'\n' {
            cursor += 1;
            continue;
        }
        // A CR at a transport chunk's end may be followed by LF. Leave it buffered until
        // the next push so a split CRLF cannot be mistaken for a blank event line.
        if current == b'\r' && cursor + 1 == bytes.len() {
            return None;
        }
        let line_ending_len = if current == b'\r' && bytes.get(cursor + 1) == Some(&b'\n') {
            2
        } else {
            1
        };
        if cursor == line_start {
            return Some((cursor, line_ending_len));
        }
        cursor += line_ending_len;
        line_start = cursor;
    }
    None
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::assert_is_empty, clippy::similar_names)]
mod tests {
    use super::SseEventFramer;

    #[test]
    fn sse_event_framer_handles_arbitrary_chunks_and_multiline_events() {
        let mut framer = SseEventFramer::new(128);
        assert!(framer.push(b"event: message\r").unwrap().is_empty());
        assert!(
            framer
                .push(b"\ndata: first\ndata: second\r\n")
                .unwrap()
                .is_empty()
        );
        let frames = framer.push(b"\r\ndata: [DONE]\n\n").unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(
            frames[0],
            b"event: message\r\ndata: first\ndata: second\r\n\r\n"
        );
        assert_eq!(frames[1], b"data: [DONE]\n\n");
        assert!(framer.finish().is_none());
    }

    #[test]
    fn sse_event_framer_supports_lf_cr_and_unterminated_tail() {
        let mut framer = SseEventFramer::new(64);
        let frames = framer.push(b": keepalive\r\rdata: partial\n").unwrap();
        assert_eq!(frames, vec![b": keepalive\r\r".to_vec()]);
        assert_eq!(framer.finish(), Some(b"data: partial\n".to_vec()));
    }

    #[test]
    fn sse_event_framer_does_not_treat_split_crlf_as_an_empty_line() {
        let mut framer = SseEventFramer::new(64);
        assert!(framer.push(b"data: payload\r").unwrap().is_empty());
        assert!(framer.push(b"\n\r").unwrap().is_empty());
        let frames = framer.push(b"\n").unwrap();
        assert_eq!(frames, vec![b"data: payload\r\n\r\n".to_vec()]);
    }

    #[test]
    fn sse_event_framer_rejects_oversized_complete_and_partial_events() {
        let mut framer = SseEventFramer::new(8);
        assert!(framer.push(b"data: too long\n\n").is_err());
        let mut framer = SseEventFramer::new(8);
        assert!(framer.push(b"data: 1234").is_err());
    }

    #[test]
    fn staged_suffix_replays_without_loss_for_each_transport_split() {
        let bytes = b": heartbeat\r\rdata: payload\r\n\r\ndata: [DONE]\n\ndata: tail";
        let expected = [
            b": heartbeat\r\r".to_vec(),
            b"data: payload\r\n\r\n".to_vec(),
            b"data: [DONE]\n\n".to_vec(),
            b"data: tail".to_vec(),
        ];
        for split in 0..=bytes.len() {
            let mut staging = SseEventFramer::new(64);
            let mut frames = staging.push(&bytes[..split]).unwrap();
            let suffix = staging.take_buffered();
            assert!(staging.finish().is_none());
            let mut streaming = SseEventFramer::new(64);
            frames.extend(streaming.push(&suffix).unwrap());
            frames.extend(streaming.push(&bytes[split..]).unwrap());
            frames.extend(streaming.finish());
            assert_eq!(frames, expected, "split at byte {split}");
        }
    }
}
