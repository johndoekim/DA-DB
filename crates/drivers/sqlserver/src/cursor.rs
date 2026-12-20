//! 받은 바이트를 앞에서부터 읽는 커서. 모자라면 [`Short`](ReadError::Short)로 알리고, 부르는 쪽이 더 받아 마지막으로 확정한
//! 자리([`Cursor::commit`])부터 다시 읽는다.

/// 커서로 읽지 못한 까닭.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ReadError {
    /// 바이트가 모자라다. 더 받으면 읽을 수 있다.
    Short,
    /// 프로토콜과 맞지 않는다.
    Invalid(&'static str),
}

/// 커서.
#[derive(Debug, Clone)]
pub(crate) struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
    committed: usize,
}

impl<'a> Cursor<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            at: 0,
            committed: 0,
        }
    }

    /// 여기까지 읽은 것을 확정한다.
    pub(crate) fn commit(&mut self) {
        self.committed = self.at;
    }

    /// 확정한 바이트 수.
    pub(crate) fn committed(&self) -> usize {
        self.committed
    }

    /// 남은 바이트 수.
    pub(crate) fn left(&self) -> usize {
        self.bytes.len() - self.at
    }

    pub(crate) fn take(&mut self, len: usize) -> Result<&'a [u8], ReadError> {
        let end = self.at.checked_add(len).ok_or(ReadError::Short)?;
        let taken = self.bytes.get(self.at..end).ok_or(ReadError::Short)?;
        self.at = end;
        Ok(taken)
    }

    pub(crate) fn array<const N: usize>(&mut self) -> Result<[u8; N], ReadError> {
        let mut out = [0; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }

    pub(crate) fn u8(&mut self) -> Result<u8, ReadError> {
        self.array().map(|[byte]| byte)
    }

    pub(crate) fn u16(&mut self) -> Result<u16, ReadError> {
        self.array().map(u16::from_le_bytes)
    }

    pub(crate) fn u32(&mut self) -> Result<u32, ReadError> {
        self.array().map(u32::from_le_bytes)
    }

    pub(crate) fn i32(&mut self) -> Result<i32, ReadError> {
        self.array().map(i32::from_le_bytes)
    }

    pub(crate) fn u64(&mut self) -> Result<u64, ReadError> {
        self.array().map(u64::from_le_bytes)
    }

    /// 글자 수(1바이트)와 UTF-16 글자.
    pub(crate) fn short_text(&mut self) -> Result<Box<str>, ReadError> {
        let chars = usize::from(self.u8()?);
        self.take(chars * 2).map(utf16)
    }

    /// 글자 수(2바이트)와 UTF-16 글자.
    pub(crate) fn long_text(&mut self) -> Result<Box<str>, ReadError> {
        let chars = usize::from(self.u16()?);
        self.take(chars * 2).map(utf16)
    }
}

/// UTF-16 리틀 엔디언 바이트를 글자로. 짝이 맞지 않는 서로게이트는 `U+FFFD`가 된다. `nvarchar`는 그런 값도 담는다.
pub(crate) fn utf16(bytes: &[u8]) -> Box<str> {
    let (units, _) = bytes.as_chunks::<2>();
    char::decode_utf16(units.iter().copied().map(u16::from_le_bytes))
        .map(|unit| unit.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect::<String>()
        .into()
}

/// 글자를 UTF-16 리틀 엔디언으로 `out` 뒤에 쓴다.
pub(crate) fn push_utf16(out: &mut Vec<u8>, text: &str) {
    out.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
}
