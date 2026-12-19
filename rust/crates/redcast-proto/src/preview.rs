//! Binary preview frames (API section 5): a 24-byte header, then the payload.

pub const HEADER_LEN: usize = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    Jpeg = 1,
    Bgra8 = 2,
    I420 = 3,
    /// native clients only
    SharedMemory = 4,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Stream {
    /// what the virtual camera outputs
    Processed = 0,
    /// the raw source, only sent while compare is on
    Raw = 1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub kind: Kind,
    pub stream: Stream,
    pub width: u32,
    pub height: u32,
    pub timestamp_us: u64,
    pub seq: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum PreviewError {
    #[error("preview frame shorter than the {HEADER_LEN}-byte header")]
    TooShort,
    #[error("unknown preview kind {0}")]
    Kind(u8),
    #[error("unknown preview stream {0}")]
    Stream(u8),
}

impl Header {
    pub fn encode(&self) -> [u8; HEADER_LEN] {
        let mut b = [0u8; HEADER_LEN];
        b[0] = self.kind as u8;
        b[1] = self.stream as u8;
        // bytes 2..4 are reserved and stay 0
        b[4..8].copy_from_slice(&self.width.to_le_bytes());
        b[8..12].copy_from_slice(&self.height.to_le_bytes());
        b[12..20].copy_from_slice(&self.timestamp_us.to_le_bytes());
        b[20..24].copy_from_slice(&self.seq.to_le_bytes());
        b
    }

    /// Split a frame into its header and payload.
    pub fn decode(frame: &[u8]) -> Result<(Header, &[u8]), PreviewError> {
        if frame.len() < HEADER_LEN {
            return Err(PreviewError::TooShort);
        }
        let kind = match frame[0] {
            1 => Kind::Jpeg,
            2 => Kind::Bgra8,
            3 => Kind::I420,
            4 => Kind::SharedMemory,
            k => return Err(PreviewError::Kind(k)),
        };
        let stream = match frame[1] {
            0 => Stream::Processed,
            1 => Stream::Raw,
            s => return Err(PreviewError::Stream(s)),
        };
        let u32_at =
            |i: usize| u32::from_le_bytes([frame[i], frame[i + 1], frame[i + 2], frame[i + 3]]);
        let mut ts = [0u8; 8];
        ts.copy_from_slice(&frame[12..20]);
        Ok((
            Header {
                kind,
                stream,
                width: u32_at(4),
                height: u32_at(8),
                timestamp_us: u64::from_le_bytes(ts),
                seq: u32_at(20),
            },
            &frame[HEADER_LEN..],
        ))
    }

    /// Header followed by payload, ready to send as one binary frame.
    pub fn frame(&self, payload: &[u8]) -> Vec<u8> {
        let mut v = Vec::with_capacity(HEADER_LEN + payload.len());
        v.extend_from_slice(&self.encode());
        v.extend_from_slice(payload);
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_byte_vector() {
        let h = Header {
            kind: Kind::Jpeg,
            stream: Stream::Raw,
            width: 1280,
            height: 720,
            timestamp_us: 0x0102_0304_0506_0708,
            seq: 9,
        };
        assert_eq!(
            h.encode(),
            [
                1, 1, 0, 0, // kind, stream (byte 1), reserved
                0x00, 0x05, 0, 0, // width 1280 LE
                0xD0, 0x02, 0, 0, // height 720 LE
                8, 7, 6, 5, 4, 3, 2, 1, // timestamp LE
                9, 0, 0, 0 // seq LE
            ]
        );
    }

    #[test]
    fn round_trip_with_payload() {
        let h = Header {
            kind: Kind::Bgra8,
            stream: Stream::Processed,
            width: 3,
            height: 2,
            timestamp_us: u64::MAX,
            seq: u32::MAX,
        };
        let f = h.frame(&[1, 2, 3]);
        let (h2, p) = Header::decode(&f).unwrap();
        assert_eq!((h2, p), (h, &[1u8, 2, 3][..]));
    }

    #[test]
    fn bad_frames_are_rejected() {
        assert_eq!(Header::decode(&[0; 10]), Err(PreviewError::TooShort));
        let mut f = [0u8; 24];
        f[0] = 9;
        assert_eq!(Header::decode(&f), Err(PreviewError::Kind(9)));
        f[0] = 1;
        f[1] = 5;
        assert_eq!(Header::decode(&f), Err(PreviewError::Stream(5)));
    }
}
