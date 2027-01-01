//! Minimal binary save-state serialization.
//!
//! Hand-written (rather than serde) so the format is explicit, versioned per
//! component, and stable across compiler versions. Everything is little-endian.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateError {
    UnexpectedEof,
    BadMagic { expected: [u8; 4], found: [u8; 4] },
    UnsupportedVersion { section: [u8; 4], version: u16 },
    /// The system can't load states yet.
    NotYet,
    /// It was saved with another BIOS, which the player hasn't got now.
    OtherBios,
}

impl fmt::Display for StateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnexpectedEof => write!(f, "save state ended unexpectedly"),
            Self::BadMagic { expected, found } => write!(
                f,
                "expected section {:?}, found {:?}",
                String::from_utf8_lossy(expected),
                String::from_utf8_lossy(found)
            ),
            Self::UnsupportedVersion { section, version } => write!(
                f,
                "section {:?} version {version} is not supported",
                String::from_utf8_lossy(section)
            ),
            Self::NotYet => write!(f, "this system can't load save states yet"),
            Self::OtherBios => write!(f, "it was saved with a BIOS you don't have now"),
        }
    }
}

impl std::error::Error for StateError {}

#[derive(Debug, Default)]
pub struct StateWriter {
    buf: Vec<u8>,
}

impl StateWriter {
    pub fn new() -> Self {
        Self::default()
    }

    /// A writer into `buf`, emptied first: an old state's buffer, reused
    /// so a big state is written without allocating.
    pub fn reusing(mut buf: Vec<u8>) -> Self {
        buf.clear();
        Self { buf }
    }

    /// Begin a component section: a 4-byte tag plus a format version.
    pub fn section(&mut self, tag: [u8; 4], version: u16) {
        self.bytes(&tag);
        self.u16(version);
    }

    pub fn u8(&mut self, v: u8) {
        self.buf.push(v);
    }
    pub fn bool(&mut self, v: bool) {
        self.u8(v as u8);
    }
    pub fn u16(&mut self, v: u16) {
        self.bytes(&v.to_le_bytes());
    }
    pub fn u32(&mut self, v: u32) {
        self.bytes(&v.to_le_bytes());
    }
    pub fn u64(&mut self, v: u64) {
        self.bytes(&v.to_le_bytes());
    }
    pub fn bytes(&mut self, v: &[u8]) {
        self.buf.extend_from_slice(v);
    }
    /// Length-prefixed byte blob.
    pub fn blob(&mut self, v: &[u8]) {
        self.u32(v.len() as u32);
        self.bytes(v);
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.buf
    }
}

pub struct StateReader<'a> {
    buf: &'a [u8],
}

impl<'a> StateReader<'a> {
    pub fn new(buf: &'a [u8]) -> Self {
        Self { buf }
    }

    /// Read a section header, checking the tag. Returns its version.
    pub fn section(&mut self, tag: [u8; 4]) -> Result<u16, StateError> {
        let found: [u8; 4] = self.take(4)?.try_into().unwrap();
        if found != tag {
            return Err(StateError::BadMagic { expected: tag, found });
        }
        self.u16()
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8], StateError> {
        if self.buf.len() < n {
            return Err(StateError::UnexpectedEof);
        }
        let (head, tail) = self.buf.split_at(n);
        self.buf = tail;
        Ok(head)
    }

    pub fn u8(&mut self) -> Result<u8, StateError> {
        Ok(self.take(1)?[0])
    }
    pub fn bool(&mut self) -> Result<bool, StateError> {
        Ok(self.u8()? != 0)
    }
    pub fn u16(&mut self) -> Result<u16, StateError> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    pub fn u32(&mut self) -> Result<u32, StateError> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    pub fn u64(&mut self) -> Result<u64, StateError> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    /// Fill `out` exactly.
    pub fn bytes_into(&mut self, out: &mut [u8]) -> Result<(), StateError> {
        out.copy_from_slice(self.take(out.len())?);
        Ok(())
    }
    pub fn blob(&mut self) -> Result<&'a [u8], StateError> {
        let n = self.u32()? as usize;
        self.take(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let mut w = StateWriter::new();
        w.section(*b"TEST", 1);
        w.u8(7);
        w.u64(u64::MAX - 1);
        w.blob(b"hello");
        let bytes = w.into_bytes();

        let mut r = StateReader::new(&bytes);
        assert_eq!(r.section(*b"TEST"), Ok(1));
        assert_eq!(r.u8(), Ok(7));
        assert_eq!(r.u64(), Ok(u64::MAX - 1));
        assert_eq!(r.blob(), Ok(&b"hello"[..]));
        assert_eq!(r.u8(), Err(StateError::UnexpectedEof));
    }

    #[test]
    fn wrong_section_is_rejected() {
        let mut w = StateWriter::new();
        w.section(*b"AAAA", 1);
        let bytes = w.into_bytes();
        assert!(matches!(
            StateReader::new(&bytes).section(*b"BBBB"),
            Err(StateError::BadMagic { .. })
        ));
    }
}
