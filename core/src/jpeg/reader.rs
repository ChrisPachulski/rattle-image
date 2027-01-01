use super::error::JpegError;

/// Reads a file that is in memory. The position can go past the end, where nothing can be read.
pub(super) struct Reader<'a> {
    data: &'a [u8],
    position: usize,
}

/// How much of a segment is read at a time, which is only to be seen if the file ends in one.
const PIECE: usize = 4096;

impl<'a> Reader<'a> {
    pub(super) fn new(data: &'a [u8]) -> Reader<'a> {
        Reader { data, position: 0 }
    }

    pub(super) fn position(&self) -> usize {
        self.position
    }

    /// The next byte, if there is one.
    pub(super) fn next_u8(&mut self) -> Option<u8> {
        let byte = self.data.get(self.position)?;
        self.position += 1;
        Some(*byte)
    }

    pub(super) fn read_u8(&mut self) -> Result<u8, JpegError> {
        self.next_u8().ok_or(JpegError::NotEnoughBytes { found: 0, expected: 1 })
    }

    pub(super) fn read_u16(&mut self) -> Result<u16, JpegError> {
        let bytes = self.read_exact(2)?;
        Ok(u16::from(bytes[0]) << 8 | u16::from(bytes[1]))
    }

    /// The next four bytes as a big-endian number, if there are as many.
    #[inline]
    pub(super) fn peek_u32(&self) -> Option<u32> {
        let bytes = self.data.get(self.position..)?.get(..4)?;
        Some(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    /// The next six bytes as a big-endian number, if there are as many.
    #[inline]
    pub(super) fn peek_u48(&self) -> Option<u64> {
        let bytes = self.data.get(self.position..)?.get(..6)?;
        let bytes = [0, 0, bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5]];
        Some(u64::from_be_bytes(bytes))
    }

    /// The next `len` bytes. The position stays if there are fewer.
    fn read_exact(&mut self, len: usize) -> Result<&'a [u8], JpegError> {
        let left = self.data.get(self.position..).unwrap_or(&[]);
        let Some(bytes) = left.get(..len) else {
            return Err(JpegError::NotEnoughBytes { found: left.len(), expected: len });
        };
        self.position += len;
        Ok(bytes)
    }

    /// What is in a segment, which starts with its length.
    pub(super) fn segment(&mut self) -> Result<Body<'a>, JpegError> {
        let Some(len) = self.read_u16()?.checked_sub(2) else {
            return Err(JpegError::FormatStatic("Marker length < 2"));
        };
        let len = usize::from(len);
        let start = self.position;
        while self.position < start + len {
            self.read_exact(PIECE.min(start + len - self.position))?;
        }
        Ok(Body { left: self.data.get(start..start + len).unwrap_or(&[]) })
    }

    pub(super) fn skip(&mut self, len: usize) {
        self.position += len;
    }

    pub(super) fn eof(&self) -> bool {
        self.position >= self.data.len()
    }
}

/// What is left of a segment.
pub(super) struct Body<'a> {
    pub(super) left: &'a [u8],
}

impl<'a> Body<'a> {
    pub(super) fn take(&mut self, len: usize) -> Result<&'a [u8], JpegError> {
        if len > self.left.len() {
            return Err(JpegError::FormatStatic("Marker payload shorter than declared length"));
        }
        let (bytes, left) = self.left.split_at(len);
        self.left = left;
        Ok(bytes)
    }

    pub(super) fn read_u8(&mut self) -> Result<u8, JpegError> {
        Ok(self.take(1)?[0])
    }

    pub(super) fn read_u16(&mut self) -> Result<u16, JpegError> {
        let bytes = self.take(2)?;
        Ok(u16::from(bytes[0]) << 8 | u16::from(bytes[1]))
    }
}
