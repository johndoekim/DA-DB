//! 응답 토큰 읽기. 행(`ROW`, `NBCROW`)은 [`crate::rows`]가 이어 읽는다.

use dadb_core::tr;

use crate::cursor::{Cursor, ReadError};
use crate::types::{Column, columns};

const COLUMN_METADATA: u8 = 0x81;
const TABLE_NAME: u8 = 0xA4;
const COLUMN_INFO: u8 = 0xA5;
const ORDER: u8 = 0xA9;
const ERROR: u8 = 0xAA;
const INFO: u8 = 0xAB;
const LOGIN_ACK: u8 = 0xAD;
const FEATURE_ACK: u8 = 0xAE;
const ROW: u8 = 0xD1;
const NULLS_ROW: u8 = 0xD2;
const SSPI: u8 = 0xED;
const ENV_CHANGE: u8 = 0xE3;
const RETURN_STATUS: u8 = 0x79;
const DONE: u8 = 0xFD;
const DONE_PROC: u8 = 0xFE;
const DONE_IN_PROC: u8 = 0xFF;

/// 토큰 하나.
#[derive(Debug, PartialEq)]
pub(crate) enum Token {
    /// 결과의 열. 열이 없는 문장(`NoMetaData`)은 `None`이다.
    Columns(Option<Vec<Column>>),
    /// 앞의 열 가운데 보이지 않을 것의 자리.
    HiddenColumns(Vec<usize>),
    /// 행 하나가 시작한다. 값은 [`crate::rows::RowReader`]가 읽는다.
    Row(RowKind),
    Done(Done),
    /// 취소 요청(Attention)의 확인.
    AttentionAcknowledged,
    Error(ServerMessage),
    /// `PRINT`, 낮은 심각도의 `RAISERROR`, 서버의 알림.
    Info(ServerMessage),
    EnvChange(EnvChange),
    LoginAck,
    /// Windows 로그인에서 서버가 답한 토큰(#181).
    Sspi(Vec<u8>),
    /// 쓰지 않는 토큰.
    Skipped,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RowKind {
    /// 열마다 값이 있다.
    Full,
    /// 앞에 NULL 비트가 있고 NULL인 열은 값이 없다.
    Nulls,
}

/// 문장 하나의 끝.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Done {
    /// 영향받은 행 수. 서버가 세지 않았으면(`SET NOCOUNT ON`, DDL) `None`이다. 조회도 `None`이다. 서버는 조회한 행도 세고
    /// 변수에 넣는 문장(`DECLARE @a int = 1`)도 조회 1행으로 알린다.
    pub rows: Option<u64>,
    /// 프로시저 안의 문장이다.
    pub in_procedure: bool,
    /// 뒤에 문장의 답이 더 온다.
    pub more: bool,
    /// 그 문장이 실패했다. 에러는 앞의 `Error` 토큰이다.
    pub failed: bool,
}

/// 서버 에러나 알림.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ServerMessage {
    pub number: i32,
    /// 심각도. 20 이상이면 서버가 연결을 끊는다.
    pub class: u8,
    pub text: Box<str>,
    /// 메시지를 낸 프로시저. 배치면 비어 있다.
    pub procedure: Box<str>,
    /// 배치나 프로시저 안의 줄(1부터). 0이면 모른다.
    pub line: u32,
}

/// 연결 환경의 바뀜 가운데 쓰는 것.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum EnvChange {
    /// 쓰는 DB가 바뀌었다(로그인, `USE`). 서버가 아는 이름이다.
    Database(Box<str>),
    PacketSize(Option<u16>),
    /// 트랜잭션이 열렸다. 뒤의 요청은 이 번호를 붙인다.
    TransactionBegan(u64),
    TransactionEnded,
    /// 다른 서버로 가라고 한다(가용성 그룹의 읽기 전용 라우팅, Azure SQL).
    Routing {
        host: Box<str>,
        port: u16,
    },
    Other,
}

/// 토큰 하나를 읽는다.
pub(crate) fn token(cursor: &mut Cursor<'_>) -> Result<Token, ReadError> {
    Ok(match cursor.u8()? {
        COLUMN_METADATA => Token::Columns(columns(cursor)?),
        ROW => Token::Row(RowKind::Full),
        NULLS_ROW => Token::Row(RowKind::Nulls),
        DONE | DONE_PROC => done(cursor, false)?,
        DONE_IN_PROC => done(cursor, true)?,
        ERROR => Token::Error(message(cursor)?),
        INFO => Token::Info(message(cursor)?),
        ENV_CHANGE => {
            let len = usize::from(cursor.u16()?);
            Token::EnvChange(env_change(cursor.take(len)?)?)
        }
        LOGIN_ACK => {
            skip(cursor)?;
            Token::LoginAck
        }
        SSPI => {
            let len = usize::from(cursor.u16()?);
            Token::Sspi(cursor.take(len)?.to_vec())
        }
        FEATURE_ACK => {
            while cursor.u8()? != 0xFF {
                let len = cursor.u32()?;
                cursor.take(usize::try_from(len).map_err(|_| invalid_length())?)?;
            }
            Token::Skipped
        }
        RETURN_STATUS => {
            cursor.take(4)?;
            Token::Skipped
        }
        COLUMN_INFO => {
            let len = usize::from(cursor.u16()?);
            let mut body = Cursor::new(cursor.take(len)?);
            Token::HiddenColumns(hidden_columns(&mut body).map_err(|_| invalid_length())?)
        }
        ORDER | TABLE_NAME => {
            skip(cursor)?;
            Token::Skipped
        }
        _ => {
            return Err(ReadError::Invalid(tr!(
                "모르는 응답 토큰입니다",
                "Unknown response token"
            )));
        }
    })
}

/// 열의 바로 뒤에 와서 그 열들을 설명하는 토큰의 첫 바이트인지. 커서의 `FETCH`와 `FOR BROWSE`에만 온다.
pub(crate) fn describes_columns(first: u8) -> bool {
    matches!(first, TABLE_NAME | COLUMN_INFO)
}

fn invalid_length() -> ReadError {
    ReadError::Invalid(tr!("길이가 맞지 않습니다", "The length is not valid"))
}

/// 길이(2바이트)와 내용을 지나간다.
fn skip(cursor: &mut Cursor<'_>) -> Result<(), ReadError> {
    let len = usize::from(cursor.u16()?);
    cursor.take(len).map(|_| ())
}

/// `COLINFO`: 열마다 하나씩, 열의 순서로 온다. 열 번호는 한 바이트라 255를 넘으면 맞지 않으므로 순서로 센다.
fn hidden_columns(body: &mut Cursor<'_>) -> Result<Vec<usize>, ReadError> {
    const HIDDEN: u8 = 0x10;
    const OTHER_NAME: u8 = 0x20;
    let mut hidden = Vec::new();
    let mut index = 0;
    while body.left() > 0 {
        let [_column, _table, status] = body.array()?;
        if status & OTHER_NAME != 0 {
            body.short_text()?;
        }
        if status & HIDDEN != 0 {
            hidden.push(index);
        }
        index += 1;
    }
    Ok(hidden)
}

fn done(cursor: &mut Cursor<'_>, in_procedure: bool) -> Result<Token, ReadError> {
    const MORE: u16 = 0x01;
    /// 에러, 또는 결과를 버려야 할 만큼 심한 에러(`DONE_SRVERROR`).
    const FAILED: u16 = 0x0102;
    const COUNT: u16 = 0x10;
    const ATTENTION: u16 = 0x20;
    const SELECT: u16 = 0xC1;
    let status = cursor.u16()?;
    let command = cursor.u16()?;
    let rows = cursor.u64()?;
    if status & ATTENTION != 0 {
        return Ok(Token::AttentionAcknowledged);
    }
    Ok(Token::Done(Done {
        rows: (status & COUNT != 0 && command != SELECT).then_some(rows),
        in_procedure,
        more: status & MORE != 0,
        failed: status & FAILED != 0,
    }))
}

fn message(cursor: &mut Cursor<'_>) -> Result<ServerMessage, ReadError> {
    let len = usize::from(cursor.u16()?);
    let mut body = Cursor::new(cursor.take(len)?);
    // 안의 길이가 토큰의 길이를 넘으면 더 받아도 읽을 수 없다.
    read_message(&mut body).map_err(|_| invalid_length())
}

fn read_message(body: &mut Cursor<'_>) -> Result<ServerMessage, ReadError> {
    let number = body.i32()?;
    let _state = body.u8()?;
    let class = body.u8()?;
    let text = body.long_text()?;
    let _server = body.short_text()?;
    Ok(ServerMessage {
        number,
        class,
        text,
        procedure: body.short_text()?,
        line: body.u32()?,
    })
}

fn env_change(body: &[u8]) -> Result<EnvChange, ReadError> {
    const DATABASE: u8 = 1;
    const PACKET_SIZE: u8 = 4;
    const BEGIN: u8 = 8;
    const COMMIT: u8 = 9;
    const ROLLBACK: u8 = 10;
    const ENDED: u8 = 17;
    const ROUTING: u8 = 20;
    let mut cursor = Cursor::new(body);
    let read = |cursor: &mut Cursor<'_>| {
        Ok(match cursor.u8()? {
            DATABASE => EnvChange::Database(cursor.short_text()?),
            PACKET_SIZE => EnvChange::PacketSize(cursor.short_text()?.parse().ok()),
            BEGIN => {
                let len = usize::from(cursor.u8()?);
                let descriptor = cursor.take(len)?;
                let mut bytes = [0; 8];
                if descriptor.len() != bytes.len() {
                    return Err(invalid_length());
                }
                bytes.copy_from_slice(descriptor);
                EnvChange::TransactionBegan(u64::from_le_bytes(bytes))
            }
            COMMIT | ROLLBACK | ENDED => EnvChange::TransactionEnded,
            ROUTING => {
                let _len = cursor.u16()?;
                let _protocol = cursor.u8()?;
                let port = cursor.u16()?;
                EnvChange::Routing {
                    host: cursor.long_text()?,
                    port,
                }
            }
            _ => EnvChange::Other,
        })
    };
    read(&mut cursor).map_err(|_: ReadError| invalid_length())
}

#[cfg(test)]
mod tests {
    use super::hidden_columns;
    use crate::cursor::Cursor;

    /// 열 번호는 한 바이트라 256번째 열부터 다시 센다. 온 순서가 열의 자리다.
    #[test]
    fn hidden_column_beyond_one_byte_is_found() {
        let notes: Vec<u8> = (1..=300_u16)
            .flat_map(|column| {
                let status = if column == 300 { 0x10 } else { 0 };
                [column.to_le_bytes()[0], 1, status]
            })
            .collect();

        assert_eq!(hidden_columns(&mut Cursor::new(&notes)), Ok(vec![299]));
    }
}
