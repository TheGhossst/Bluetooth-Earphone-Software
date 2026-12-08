use thiserror::Error;

/// Largest frame body we will buffer. Longer declarations are treated as desync.
const MAX_BODY: usize = 4096;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub cmd: u16,
    pub seq: u8,
    pub payload: Vec<u8>,
}

impl Frame {
    /// A reply uses the request command with the high bit set, and the same sequence.
    pub fn is_reply_to(&self, cmd: u16, seq: u8) -> bool {
        self.cmd == (cmd | 0x8000) && self.seq == seq
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CodecError {
    #[error("truncated frame")]
    Truncated,
    #[error("frame payload length {payload} does not fit frame body {body}")]
    LengthMismatch { payload: usize, body: usize },
    #[error("varint length is malformed")]
    BadVarint,
    #[error("frame is larger than {MAX_BODY} bytes")]
    TooLarge,
    #[error("battery payload is not component/level pairs")]
    BadBattery,
}

#[derive(Debug, Default)]
pub struct Decoder {
    buf: Vec<u8>,
}

impl Decoder {
    pub fn new() -> Self {
        Self { buf: Vec::new() }
    }

    pub fn push_bytes(&mut self, data: &[u8]) {
        self.buf.extend_from_slice(data);
    }

    /// Pull the next complete frame.
    ///
    /// `Ok(None)` means the buffer needs more bytes. A length mismatch consumes
    /// the bad frame so the caller can keep reading.
    pub fn next_frame(&mut self) -> Result<Option<Frame>, CodecError> {
        if self.buf.len() > MAX_BODY + 16 {
            self.buf.clear();
            return Err(CodecError::TooLarge);
        }
        if let Some(pos) = self.buf.iter().position(|byte| *byte == 0xAA) {
            if pos > 0 {
                self.buf.drain(..pos);
            }
        } else {
            self.buf.clear();
            return Ok(None);
        }

        if self.buf.len() < 2 {
            return Ok(None);
        }
        let (len, varint_len) = match read_varint(&self.buf[1..]) {
            Varint::NeedMore => return Ok(None),
            Varint::Bad => {
                self.buf.drain(..1);
                return Err(CodecError::BadVarint);
            }
            Varint::Done(len, varint_len) => (len, varint_len),
        };
        if len > MAX_BODY {
            self.buf.drain(..1);
            return Err(CodecError::TooLarge);
        }
        let total = 1 + varint_len + len;
        if self.buf.len() < total {
            return Ok(None);
        }
        let body = self.buf[1 + varint_len..total].to_vec();
        self.buf.drain(..total);
        parse_body(&body).map(Some)
    }
}

pub fn encode(frame: &Frame) -> Result<Vec<u8>, CodecError> {
    let payload_len = u16::try_from(frame.payload.len()).map_err(|_| CodecError::TooLarge)?;
    let body_len = 7 + frame.payload.len();
    if body_len > MAX_BODY {
        return Err(CodecError::TooLarge);
    }
    let mut out = Vec::with_capacity(1 + 2 + body_len);
    out.push(0xAA);
    write_varint(&mut out, body_len);
    out.extend_from_slice(&[0x00, 0x00]);
    out.extend_from_slice(&frame.cmd.to_le_bytes());
    out.push(frame.seq);
    out.extend_from_slice(&payload_len.to_le_bytes());
    out.extend_from_slice(&frame.payload);
    Ok(out)
}

/// Decode a buffer that should contain only complete frames.
pub fn decode_all(bytes: &[u8]) -> Result<Vec<Frame>, CodecError> {
    let mut decoder = Decoder::new();
    decoder.push_bytes(bytes);
    let mut frames = Vec::new();
    loop {
        match decoder.next_frame()? {
            Some(frame) => frames.push(frame),
            None => {
                if decoder.buf.is_empty() {
                    return Ok(frames);
                }
                return Err(CodecError::Truncated);
            }
        }
    }
}

fn parse_body(body: &[u8]) -> Result<Frame, CodecError> {
    if body.len() < 7 {
        return Err(CodecError::LengthMismatch {
            payload: 0,
            body: body.len(),
        });
    }
    let cmd = u16::from_le_bytes([body[2], body[3]]);
    let seq = body[4];
    let payload_len = usize::from(u16::from_le_bytes([body[5], body[6]]));
    if payload_len + 7 != body.len() {
        return Err(CodecError::LengthMismatch {
            payload: payload_len,
            body: body.len(),
        });
    }
    Ok(Frame {
        cmd,
        seq,
        payload: body[7..].to_vec(),
    })
}

enum Varint {
    NeedMore,
    Bad,
    Done(usize, usize),
}

fn read_varint(buf: &[u8]) -> Varint {
    let mut value = 0usize;
    let mut shift = 0;
    for (index, byte) in buf.iter().copied().enumerate() {
        if index >= 4 {
            return Varint::Bad;
        }
        value |= usize::from(byte & 0x7F) << shift;
        if byte & 0x80 == 0 {
            return Varint::Done(value, index + 1);
        }
        shift += 7;
    }
    if buf.len() >= 4 {
        Varint::Bad
    } else {
        Varint::NeedMore
    }
}

fn write_varint(out: &mut Vec<u8>, mut value: usize) {
    loop {
        let mut byte = u8::try_from(value & 0x7F).expect("seven-bit varint piece");
        value >>= 7;
        if value != 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if value == 0 {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{decode_all, encode, CodecError, Decoder, Frame};

    fn sample() -> Frame {
        Frame {
            cmd: 0x0106,
            seq: 0x25,
            payload: Vec::new(),
        }
    }

    #[test]
    fn round_trip_and_published_battery_query() {
        let bytes = encode(&sample()).expect("encode");
        assert_eq!(
            bytes,
            [0xAA, 0x07, 0x00, 0x00, 0x06, 0x01, 0x25, 0x00, 0x00]
        );
        let frames = decode_all(&bytes).expect("decode");
        assert_eq!(frames, vec![sample()]);
        assert!(!frames[0].is_reply_to(0x0106, 0x25));
        let reply = Frame {
            cmd: 0x8106,
            seq: 0x25,
            payload: vec![0x01, 0x5A],
        };
        assert!(reply.is_reply_to(0x0106, 0x25));
    }

    #[test]
    fn truncated_buffer_waits_for_the_rest() {
        let bytes = encode(&sample()).expect("encode");
        let mut decoder = Decoder::new();
        decoder.push_bytes(&bytes[..bytes.len() - 1]);
        assert_eq!(decoder.next_frame().expect("partial"), None);
        assert!(matches!(
            decode_all(&bytes[..bytes.len() - 1]),
            Err(CodecError::Truncated)
        ));
        decoder.push_bytes(&bytes[bytes.len() - 1..]);
        assert_eq!(decoder.next_frame().expect("rest"), Some(sample()));
    }

    #[test]
    fn multi_frame_buffer_and_resync() {
        let first = encode(&sample()).expect("first");
        let second = encode(&Frame {
            cmd: 0x0100,
            seq: 1,
            payload: vec![0x12],
        })
        .expect("second");
        let mut blob = first.clone();
        blob.extend_from_slice(&second);
        assert_eq!(decode_all(&blob).expect("both").len(), 2);

        let mut prefixed = vec![0x00, 0xFF];
        prefixed.extend_from_slice(&first);
        let frames = decode_all(&prefixed).expect("resync");
        assert_eq!(frames, vec![sample()]);
    }

    #[test]
    fn varint_length_above_127() {
        let frame = Frame {
            cmd: 0x0103,
            seq: 9,
            payload: vec![0x11; 121],
        };
        let bytes = encode(&frame).expect("encode");
        assert_eq!(&bytes[..3], &[0xAA, 0x80, 0x01]);
        assert_eq!(decode_all(&bytes).expect("decode"), vec![frame]);
    }

    #[test]
    fn payload_length_must_match_the_frame() {
        // Body is 7 bytes, but the payload length field says 1.
        let bytes = [0xAA, 0x07, 0x00, 0x00, 0x06, 0x01, 0x01, 0x01, 0x00];
        assert!(matches!(
            decode_all(&bytes),
            Err(CodecError::LengthMismatch {
                payload: 1,
                body: 7
            })
        ));
    }
}
