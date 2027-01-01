use super::error::JpegError;

/// Reads a file that is in memory. The position can go past the end, where nothing can be read.
pub(super) struct Reader<'a> {
    data: &'a [u8],
    position: usize,
}

impl<'a> Reader<'a> {
    pub(super) fn new(data: &'a [u8]) -> Reader<'a> {
        Reader { data, position: 0 }
    }

    /// The next byte, or 0 at the end.
    pub(super) fn read_u8(&mut self) -> u8 {
        match self.data.get(self.position) {
            Some(byte) => {
                self.position += 1;
                *byte
            }
            None => 0,
        }
    }

    pub(super) fn read_u8_err(&mut self) -> Result<u8, JpegError> {
        Ok(self.read_exact(1)?[0])
    }

    pub(super) fn get_u16_be(&mut self) -> u16 {
        let high = self.read_u8();
        u16::from(high) << 8 | u16::from(self.read_u8())
    }

    pub(super) fn get_u16_be_err(&mut self) -> Result<u16, JpegError> {
        let bytes = self.read_exact(2)?;
        Ok(u16::from(bytes[0]) << 8 | u16::from(bytes[1]))
    }

    /// The next four bytes as a big-endian number, if there are as many.
    pub(super) fn read_u32_be(&mut self) -> Option<u32> {
        let bytes = self.data.get(self.position..self.position + 4)?;
        self.position += 4;
        Some(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    /// The next `len` bytes. The position stays if there are fewer.
    pub(super) fn read_exact(&mut self, len: usize) -> Result<&'a [u8], JpegError> {
        let bytes = self.peek_at(0, len)?;
        self.position += len;
        Ok(bytes)
    }

    pub(super) fn peek_at(&self, skip: usize, len: usize) -> Result<&'a [u8], JpegError> {
        let start = (self.position + skip).min(self.data.len());
        let left = &self.data[start..];
        if left.len() < len {
            return Err(JpegError::NotEnoughBytes { found: left.len(), expected: len });
        }
        Ok(&left[..len])
    }

    pub(super) fn skip(&mut self, len: usize) {
        self.position += len;
    }

    pub(super) fn rewind(&mut self, len: usize) {
        self.position -= len;
    }

    pub(super) fn eof(&self) -> bool {
        self.position >= self.data.len()
    }
}
