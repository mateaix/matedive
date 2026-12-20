use bytes::{BufMut, Bytes, BytesMut};
use thiserror::Error;

/// Fixed 13-byte big-endian binary media header: `>BdI` (u8 kind, f64 ts, u32 seq).
pub const MEDIA_HEADER_LEN: usize = 13;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum MediaKind {
    ScreenFrame = 1,
    AudioIn = 2,
    VoiceOut = 3,
}

impl TryFrom<u8> for MediaKind {
    type Error = MediaError;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(MediaKind::ScreenFrame),
            2 => Ok(MediaKind::AudioIn),
            3 => Ok(MediaKind::VoiceOut),
            other => Err(MediaError::UnknownKind(other)),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MediaFrame {
    pub kind: MediaKind,
    pub ts: f64,
    pub seq: u32,
    pub payload: Bytes,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum MediaError {
    #[error("media frame too short: got {0} bytes, need at least {MEDIA_HEADER_LEN}")]
    TooShort(usize),
    #[error("unknown media frame kind: {0}")]
    UnknownKind(u8),
    #[error("non-finite timestamp in media frame")]
    NonFiniteTimestamp,
}

impl MediaFrame {
    pub fn encode(&self) -> Result<Bytes, MediaError> {
        if !self.ts.is_finite() {
            return Err(MediaError::NonFiniteTimestamp);
        }
        let mut buf = BytesMut::with_capacity(MEDIA_HEADER_LEN + self.payload.len());
        buf.put_u8(self.kind as u8);
        buf.put_f64(self.ts);
        buf.put_u32(self.seq);
        buf.extend_from_slice(&self.payload);
        Ok(buf.freeze())
    }

    pub fn decode(raw: Bytes) -> Result<Self, MediaError> {
        if raw.len() < MEDIA_HEADER_LEN {
            return Err(MediaError::TooShort(raw.len()));
        }
        let kind = MediaKind::try_from(raw[0])?;
        let ts_bytes: [u8; 8] = raw[1..9].try_into().expect("slice length is 8");
        let ts = f64::from_be_bytes(ts_bytes);
        if !ts.is_finite() {
            return Err(MediaError::NonFiniteTimestamp);
        }
        let seq_bytes: [u8; 4] = raw[9..13].try_into().expect("slice length is 4");
        let seq = u32::from_be_bytes(seq_bytes);
        let payload = raw.slice(MEDIA_HEADER_LEN..);
        Ok(Self { kind, ts, seq, payload })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_media_frame() {
        let frame = MediaFrame {
            kind: MediaKind::ScreenFrame,
            ts: 1234.5678,
            seq: 42,
            payload: Bytes::from_static(b"\xff\xd8\xff\xe0jpeg"),
        };
        let encoded = frame.encode().unwrap();
        assert_eq!(encoded.len(), MEDIA_HEADER_LEN + frame.payload.len());
        let decoded = MediaFrame::decode(encoded).unwrap();
        assert_eq!(decoded, frame);
    }

    #[test]
    fn rejects_invalid_media_frames() {
        assert_eq!(
            MediaFrame::decode(Bytes::from_static(&[1, 2, 3])),
            Err(MediaError::TooShort(3))
        );
        let mut bad_kind = [0u8; MEDIA_HEADER_LEN];
        bad_kind[0] = 99;
        assert_eq!(
            MediaFrame::decode(Bytes::copy_from_slice(&bad_kind)),
            Err(MediaError::UnknownKind(99))
        );
        let nan_frame =
            MediaFrame { kind: MediaKind::AudioIn, ts: f64::NAN, seq: 1, payload: Bytes::new() };
        assert_eq!(nan_frame.encode(), Err(MediaError::NonFiniteTimestamp));
    }
}
