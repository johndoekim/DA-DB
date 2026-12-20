//! 가짜 서버로 연결의 상태를 본다. 실제 서버로 만들기 어려운 순서(어느 바이트에서든 버리기, 같은 메시지에 온 취소 확인)를 여기서 본다.

use std::time::Duration;

use dadb_core::{
    AccessMode, ChunkLimit, Connection as _, Execution, QueryError, TransactionStatus, Transport,
    Value,
};
use dadb_driver_net::NetStream;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _, DuplexStream, duplex, split};
use tokio::time::timeout;

use super::SqlServerConnection;
use crate::cancel::CANCEL_TIMEOUT;
use crate::cursor::push_utf16;
use crate::handshake::Established;
use crate::packet::{HEADER, Message, PACKET_SIZE, Reader, Sender};
use crate::stream::Stream;

const ALL: ChunkLimit = ChunkLimit {
    rows: 1_000,
    bytes: usize::MAX,
};

const MORE: u16 = 0x01;
const FAILED: u16 = 0x02;
const COUNT: u16 = 0x10;
const ATTENTION: u16 = 0x20;
const SERVER_ERROR: u16 = 0x100;

/// 서버 쪽.
struct Server(DuplexStream);

fn connection() -> (SqlServerConnection, Server) {
    connection_with(AccessMode::ReadWrite, 1 << 20)
}

/// `room`은 상대가 읽지 않아도 보낼 수 있는 바이트 수다.
fn connection_with(access: AccessMode, room: usize) -> (SqlServerConnection, Server) {
    let (near, far) = duplex(room);
    let (read, write) = split(Stream::Plain(NetStream::Tunnel(Box::new(near))));
    let established = Established {
        reader: Reader::new(read),
        sender: Sender::new(write, PACKET_SIZE),
        transport: Transport::Plain,
        database: "app".into(),
    };
    (SqlServerConnection::new(established, access), Server(far))
}

impl Server {
    async fn send(&mut self, bytes: &[u8]) {
        self.0.write_all(bytes).await.unwrap();
    }

    /// 클라이언트가 보낸 메시지 하나의 종류. 온 것이 없으면 `None`.
    async fn request(&mut self) -> Option<u8> {
        let mut header = [0; HEADER];
        timeout(Duration::from_millis(1), self.0.read_exact(&mut header))
            .await
            .ok()?
            .unwrap();
        let len = usize::from(u16::from_be_bytes([header[2], header[3]]));
        let mut body = vec![0; len - HEADER];
        self.0.read_exact(&mut body).await.unwrap();
        Some(header[0])
    }

    async fn requests(&mut self) -> Vec<u8> {
        let mut kinds = Vec::new();
        while let Some(kind) = self.request().await {
            kinds.push(kind);
        }
        kinds
    }
}

/// 응답 메시지 하나. 토큰이 패킷 경계에서 잘리도록 내용을 13바이트씩 나눈다.
fn message(tokens: &[Vec<u8>]) -> Vec<u8> {
    let body = tokens.concat();
    let count = body.chunks(13).count();
    body.chunks(13)
        .enumerate()
        .flat_map(|(index, part)| {
            let len = u16::try_from(part.len() + HEADER).unwrap().to_be_bytes();
            let mut packet = vec![4, u8::from(index + 1 == count), len[0], len[1], 0, 0, 1, 0];
            packet.extend_from_slice(part);
            packet
        })
        .collect()
}

fn text(value: &str) -> Vec<u8> {
    let mut out = Vec::new();
    push_utf16(&mut out, value);
    out
}

/// 열 셋: `int`(NULL 없음), `nvarchar(20)`, `varbinary(max)`.
fn columns() -> Vec<u8> {
    let mut out = vec![0x81, 3, 0];
    for (name, info) in [
        ("a", &[0x38][..]),
        ("b", &[0xE7, 40, 0, 0x09, 0x04, 0xD0, 0x00, 0x34]),
        ("c", &[0xA5, 0xFF, 0xFF]),
    ] {
        out.extend([0, 0, 0, 0, 0, 0]);
        out.extend(info);
        out.push(1);
        out.extend(text(name));
    }
    out
}

/// `(a, "한글", 0x0102030405)`. 긴 값은 조각 둘로 온다.
fn row(a: i32) -> Vec<u8> {
    let mut out = vec![0xD1];
    out.extend(a.to_le_bytes());
    out.extend([4, 0]);
    out.extend(text("한글"));
    out.extend(5_u64.to_le_bytes());
    out.extend([2, 0, 0, 0, 1, 2, 3, 0, 0, 0, 3, 4, 5, 0, 0, 0, 0]);
    out
}

/// `(a, NULL, NULL)`. 앞의 비트가 NULL인 열을 알린다.
fn nulls_row(a: i32) -> Vec<u8> {
    let mut out = vec![0xD2, 0b110];
    out.extend(a.to_le_bytes());
    out
}

fn done(status: u16, rows: u64) -> Vec<u8> {
    let mut out = vec![0xFD];
    out.extend(status.to_le_bytes());
    out.extend([0, 0]);
    out.extend(rows.to_le_bytes());
    out
}

fn error(number: i32) -> Vec<u8> {
    let mut body = number.to_le_bytes().to_vec();
    body.extend([1, 16, 3, 0]);
    body.extend(text("bad"));
    body.extend([0, 0]);
    body.extend(1_u32.to_le_bytes());
    let mut out = vec![0xAA];
    out.extend(u16::try_from(body.len()).unwrap().to_le_bytes());
    out.extend(body);
    out
}

fn transaction_began(id: u64) -> Vec<u8> {
    let mut out = vec![0xE3, 11, 0, 8, 8];
    out.extend(id.to_le_bytes());
    out.push(0);
    out
}

/// 결과 둘과 알림이 섞인 응답.
fn long_response() -> Vec<u8> {
    message(&[
        transaction_began(7),
        done(MORE, 0),
        columns(),
        row(1),
        nulls_row(2),
        row(3),
        done(MORE | COUNT, 3),
        columns(),
        row(4),
        done(COUNT, 1),
    ])
}

fn short_response() -> Vec<u8> {
    message(&[columns(), row(9), done(COUNT, 1)])
}

fn full(a: i64) -> Vec<Value> {
    vec![
        Value::Int(a),
        Value::Text("한글".into()),
        Value::Bytes([1, 2, 3, 4, 5].into()),
    ]
}

/// 결과마다 행의 목록. 어디서든 에러면 그 에러다.
async fn run(conn: &mut SqlServerConnection) -> Result<Vec<Vec<Vec<Value>>>, QueryError> {
    let Execution::Rows(mut stream) = conn.execute("SELECT 1").await? else {
        return Ok(Vec::new());
    };
    let mut results = Vec::new();
    loop {
        let mut rows = Vec::new();
        while let Some(chunk) = stream.next_chunk(ALL).await? {
            rows.extend((0..chunk.row_count()).map(|ix| chunk.row(ix).unwrap().to_vec()));
        }
        results.push(rows);
        if !stream.next_result().await? {
            return Ok(results);
        }
    }
}

/// 응답이 어느 바이트에서 멈추든, 멈춘 자리에서 읽기를 버리든, 다음 문장이 제 답을 받는다.
#[tokio::test(start_paused = true)]
async fn reads_can_be_dropped_at_every_byte() {
    let response = long_response();
    for cut in 0..=response.len() {
        let (mut conn, mut server) = connection();
        server.send(&response[..cut]).await;

        // 더 올 것이 없으면 시간 제한이 읽기를 버린다.
        let first = timeout(Duration::from_millis(1), run(&mut conn)).await;

        assert_eq!(first.is_ok(), cut == response.len(), "{cut}");
        server.send(&response[cut..]).await;
        server.send(&short_response()).await;
        assert_eq!(run(&mut conn).await.unwrap(), [[full(9)]], "{cut}");
        assert_eq!(conn.transaction_id, 7);
        assert_eq!(
            conn.transaction_watch().get(),
            TransactionStatus::InTransaction
        );
    }
}

/// 한 바이트씩 와도 결과가 같다. 받는 사이에 `next_chunk`를 자꾸 버리면 버린 묶음의 행만 잃고 뒤 결과는 그대로다.
#[tokio::test(start_paused = true)]
async fn bytes_can_arrive_one_at_a_time() {
    for dropping in [false, true] {
        let (mut conn, mut server) = connection();
        let feeder = tokio::spawn(async move {
            for byte in long_response() {
                server.send(&[byte]).await;
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
            server
        });

        if dropping {
            let Execution::Rows(mut stream) = conn.execute("SELECT 1").await.unwrap() else {
                panic!("열이 있는 결과여야 한다");
            };
            while !stream.finished() {
                let _ = timeout(Duration::from_millis(1), stream.next_chunk(ALL)).await;
            }
            while timeout(Duration::from_millis(1), stream.next_result())
                .await
                .is_err()
            {}
            let chunk = stream.next_chunk(ALL).await.unwrap().unwrap();
            assert_eq!(chunk.row(0).unwrap(), full(4));
            assert!(!stream.next_result().await.unwrap());
        } else {
            let nulls = vec![Value::Int(2), Value::Null, Value::Null];
            assert_eq!(
                run(&mut conn).await.unwrap(),
                [vec![full(1), nulls, full(3)], vec![full(4)]]
            );
        }
        drop(feeder.await.unwrap());
    }
}

/// 묶음 한도는 행 수와 바이트 가운데 먼저 닿는 쪽이다. 한도보다 큰 행도 하나는 준다.
#[tokio::test]
async fn chunks_stop_at_either_limit() {
    let (mut conn, mut server) = connection();
    server
        .send(&message(&[
            columns(),
            row(1),
            row(2),
            row(3),
            row(4),
            done(COUNT, 4),
        ]))
        .await;
    let Execution::Rows(mut stream) = conn.execute("SELECT 1").await.unwrap() else {
        panic!("열이 있는 결과여야 한다");
    };

    // 행 하나는 13바이트다(4 + 4 + 5).
    for (rows, bytes, expected) in [(1, usize::MAX, 1), (10, 1, 1), (10, 14, 2)] {
        let chunk = stream
            .next_chunk(ChunkLimit { rows, bytes })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(chunk.row_count(), expected, "{rows} {bytes}");
    }
    assert!(stream.next_chunk(ALL).await.unwrap().is_none());
    assert!(stream.finished());
}

/// 서버가 숨김으로 표시한 열은 값까지 빠진다. 커서의 `FETCH`가 행의 상태를 이렇게 보낸다.
#[tokio::test]
async fn hidden_columns_are_left_out() {
    let (mut conn, mut server) = connection();
    let table_names = vec![0xA4, 2, 0, 0, 0];
    // 열마다 번호, 테이블, 상태. 둘째 열은 원래 이름(`x`)이 따라온다. 첫 열이 숨김이다.
    let notes = vec![0xA5, 12, 0, 1, 0, 0x10, 2, 1, 0x20, 1, b'x', 0, 3, 1, 0x08];
    server
        .send(&message(&[
            columns(),
            table_names,
            notes,
            row(1),
            nulls_row(2),
            done(COUNT, 2),
        ]))
        .await;

    let Execution::Rows(mut stream) = conn.execute("SELECT 1").await.unwrap() else {
        panic!("열이 있는 결과여야 한다");
    };

    let names: Vec<_> = stream.columns().iter().map(|c| c.name.clone()).collect();
    assert_eq!(names, ["b".into(), "c".into()]);
    let chunk = stream.next_chunk(ALL).await.unwrap().unwrap();
    assert_eq!(chunk.row(0).unwrap(), &full(1)[1..]);
    assert_eq!(chunk.row(1).unwrap(), [Value::Null, Value::Null]);
}

/// 서버가 에러 메시지 없이 실패로 끝낸 문장은 성공이 아니다.
#[tokio::test]
async fn failure_without_error_message_is_an_error() {
    for status in [FAILED, SERVER_ERROR] {
        let (mut conn, mut server) = connection();
        server.send(&message(&[done(status, 0)])).await;

        let result = run(&mut conn).await;

        assert!(matches!(result, Err(QueryError::Server(_))), "{result:?}");
        server.send(&short_response()).await;
        assert_eq!(run(&mut conn).await.unwrap(), [[full(9)]]);
    }
}

/// 프로토콜과 맞지 않는 응답이면 연결을 더 쓰지 않는다. 어긋난 자리에서 이어 읽으면 다른 문장의 답을 주게 된다.
#[tokio::test]
async fn malformed_responses_end_the_connection() {
    for tokens in [
        // 모르는 토큰.
        vec![vec![0x42]],
        // 메시지가 행 중간에서 끝난다.
        vec![columns(), row(1)[..9].to_vec()],
        // 메시지가 토큰 중간에서 끝난다.
        vec![done(0, 0)[..5].to_vec()],
        // 조각의 길이가 2 GiB를 넘는다.
        vec![columns(), {
            let mut broken = row(1);
            let at = broken.len() - 17;
            broken[at..at + 4].copy_from_slice(&[0xFF; 4]);
            broken
        }],
    ] {
        let (mut conn, mut server) = connection();
        server.send(&message(&tokens)).await;
        server.send(&short_response()).await;

        assert!(run(&mut conn).await.is_err(), "{tokens:?}");
        assert!(
            matches!(run(&mut conn).await, Err(QueryError::ConnectionLost(_))),
            "{tokens:?}"
        );
    }
}

/// 취소한 문장을 실행한다. 서버는 `answer`를 첫 답으로 준다.
async fn cancelled_run(
    answer: &[u8],
) -> (
    Result<Vec<Vec<Vec<Value>>>, QueryError>,
    SqlServerConnection,
    Server,
) {
    let (mut conn, mut server) = connection();
    let cancel = conn.cancel_handle();
    let result = {
        let running = run(&mut conn);
        tokio::pin!(running);
        assert!(
            timeout(Duration::from_millis(1), &mut running)
                .await
                .is_err()
        );
        cancel.cancel().await.unwrap();
        // 두 번 눌러도 요청은 한 번만 나간다. 두 번째 확인을 기다리면 영영 멈춘다.
        cancel.cancel().await.unwrap();
        server.send(answer).await;
        running.await
    };
    assert_eq!(
        server.requests().await,
        [Message::SqlBatch as u8, Message::Attention as u8]
    );
    cancel.reset();
    (result, conn, server)
}

/// 취소 요청이 끊은 응답은 취소이고, 이미 다 돌았으면 성공이다. 확인이 어느 메시지로 오든 다음 문장이 제 답을 받는다.
#[tokio::test(start_paused = true)]
async fn cancelled_responses_are_told_from_finished_ones() {
    let acknowledged = || message(&[done(ATTENTION, 0)]);
    for (name, answer, cancelled) in [
        (
            "실패로 끝낸 응답, 확인은 다음 메시지(실제 서버)",
            [
                message(&[columns(), row(1), done(FAILED, 0)]),
                acknowledged(),
            ]
            .concat(),
            true,
        ),
        (
            "앞 문장까지만 돈 응답",
            [
                message(&[columns(), row(1), done(MORE | COUNT, 1)]),
                acknowledged(),
            ]
            .concat(),
            true,
        ),
        (
            "같은 메시지의 확인",
            message(&[columns(), row(1), done(ATTENTION, 0)]),
            true,
        ),
        (
            "앞 문장의 에러 뒤에 취소",
            [
                message(&[error(8134), done(MORE | FAILED, 0), done(FAILED, 0)]),
                acknowledged(),
            ]
            .concat(),
            true,
        ),
        (
            "다 돈 뒤에 닿은 취소",
            [short_response(), acknowledged()].concat(),
            false,
        ),
        (
            "다 돈 응답과 같은 메시지의 확인",
            message(&[columns(), row(9), done(COUNT, 1), done(ATTENTION, 0)]),
            false,
        ),
    ] {
        let (result, mut conn, mut server) = cancelled_run(&answer).await;

        if cancelled {
            assert!(
                matches!(result, Err(QueryError::Cancelled)),
                "{name}: {result:?}"
            );
        } else {
            assert_eq!(result.unwrap(), [[full(9)]], "{name}");
        }
        server.send(&short_response()).await;
        assert_eq!(run(&mut conn).await.unwrap(), [[full(9)]], "{name}");
        assert_eq!(server.requests().await, [Message::SqlBatch as u8], "{name}");
    }
}

/// 문장과 거의 동시에 닿은 취소는 서버가 문장이 끝난 뒤에야 본다(2025). 문장을 보낸 지 0.1초가 지나기 전에는 보내지 않고,
/// 그사이 문장이 끝나면 아예 보내지 않는다.
#[tokio::test(start_paused = true)]
async fn cancel_waits_until_statement_has_started() {
    const SETTLE: Duration = Duration::from_millis(100);
    for finishes in [false, true] {
        let (mut conn, mut server) = connection();
        let cancel = conn.cancel_handle();
        let press = async {
            let start = tokio::time::Instant::now();
            cancel.cancel().await.unwrap();
            start.elapsed()
        };
        let serve = async {
            assert_eq!(server.request().await, Some(Message::SqlBatch as u8));
            tokio::time::sleep(Duration::from_millis(50)).await;
            assert_eq!(server.request().await, None, "아직 보내면 안 된다");
            if finishes {
                server.send(&short_response()).await;
                return;
            }
            tokio::time::sleep(Duration::from_millis(60)).await;
            assert_eq!(server.request().await, Some(Message::Attention as u8));
            server
                .send(&[message(&[done(FAILED, 0)]), message(&[done(ATTENTION, 0)])].concat())
                .await;
        };

        let (result, waited, ()) = tokio::join!(run(&mut conn), press, serve);

        assert!(waited >= SETTLE, "{waited:?}");
        cancel.reset();
        if finishes {
            assert_eq!(result.unwrap(), [[full(9)]]);
            assert_eq!(server.requests().await, Vec::<u8>::new());
        } else {
            assert!(matches!(result, Err(QueryError::Cancelled)), "{result:?}");
        }
        server.send(&short_response()).await;
        assert_eq!(run(&mut conn).await.unwrap(), [[full(9)]]);
    }
}

/// 0.1초를 기다리는 사이 문장이 끝나고 다음 문장이 나갔으면, 앞 문장에 누른 취소가 그 문장을 멈추지 않는다.
#[tokio::test(start_paused = true)]
async fn waiting_cancel_does_not_reach_next_statement() {
    let (mut conn, mut server) = connection();
    let cancel = conn.cancel_handle();
    let press = async {
        tokio::time::sleep(Duration::from_millis(10)).await;
        cancel.cancel().await.unwrap();
    };
    let statements = async {
        run(&mut conn).await.unwrap();
        cancel.reset();
        run(&mut conn).await
    };
    let serve = async {
        assert_eq!(server.request().await, Some(Message::SqlBatch as u8));
        tokio::time::sleep(Duration::from_millis(20)).await;
        server.send(&short_response()).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(server.requests().await, [Message::SqlBatch as u8]);
        server.send(&short_response()).await;
    };

    let (result, (), ()) = tokio::join!(statements, press, serve);

    assert_eq!(result.unwrap(), [[full(9)]]);
}

/// 실행 중이 아니면 취소를 보내지 않는다. 보내면 다음 문장이 그 확인을 제 답으로 읽는다.
#[tokio::test(start_paused = true)]
async fn idle_connection_is_not_interrupted() {
    let (mut conn, mut server) = connection();
    server.send(&short_response()).await;
    run(&mut conn).await.unwrap();
    let cancel = conn.cancel_handle();

    cancel.cancel().await.unwrap();

    assert_eq!(server.requests().await, [Message::SqlBatch as u8]);
    // 지우기 전에 누른 취소는 그 뒤의 문장을 보내지 않고 끝낸다.
    assert!(matches!(run(&mut conn).await, Err(QueryError::Cancelled)));
    cancel.reset();
    server.send(&short_response()).await;
    assert_eq!(run(&mut conn).await.unwrap(), [[full(9)]]);
    drop(conn);
    // 닫힌 연결의 취소는 할 일이 없다.
    cancel.cancel().await.unwrap();
}

/// 응답을 다 읽지 않은 채 취소하면(행을 보는 동안) 남은 행이 취소로 끝난다.
#[tokio::test(start_paused = true)]
async fn open_result_is_cancelled() {
    let (mut conn, mut server) = connection();
    let cancel = conn.cancel_handle();
    server.send(&message(&[columns(), row(1), row(2)])).await;
    let Execution::Rows(mut stream) = conn.execute("SELECT 1").await.unwrap() else {
        panic!("열이 있는 결과여야 한다");
    };
    let one = ChunkLimit {
        rows: 1,
        bytes: usize::MAX,
    };
    stream.next_chunk(one).await.unwrap().unwrap();

    cancel.cancel().await.unwrap();
    server.send(&message(&[done(ATTENTION, 0)])).await;

    stream.next_chunk(one).await.unwrap().unwrap();
    let end = stream.next_chunk(one).await;
    assert!(matches!(end, Err(QueryError::Cancelled)), "{end:?}");
    drop(stream);
    cancel.reset();
    server.send(&short_response()).await;
    assert_eq!(run(&mut conn).await.unwrap(), [[full(9)]]);
}

/// 긴 SQL을 보내는 동안 누른 취소는 다 보낸 뒤에 나간다. 취소 핸들이 기다리다 포기했어도 그렇다.
#[tokio::test(start_paused = true)]
async fn cancel_pressed_while_sending_is_not_lost() {
    let (mut conn, mut server) = connection_with(AccessMode::ReadWrite, 64);
    let cancel = conn.cancel_handle();
    let sql = format!("SELECT '{}'", "x".repeat(1_000));
    let serve = async {
        tokio::time::sleep(CANCEL_TIMEOUT + Duration::from_secs(1)).await;
        assert_eq!(server.request().await, Some(Message::SqlBatch as u8));
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert_eq!(server.request().await, Some(Message::Attention as u8));
        server
            .send(&[message(&[done(FAILED, 0)]), message(&[done(ATTENTION, 0)])].concat())
            .await;
    };

    let (result, pressed, ()) = tokio::join!(conn.execute(&sql), cancel.cancel(), serve);

    assert!(pressed.is_err(), "보내지 못한 채 시간이 다 되어야 한다");
    assert!(matches!(result, Err(QueryError::Cancelled)));
}

/// 읽기 전용 배치는 서버가 늘 3998과 실패 표시로 끝낸다. 취소가 늦게 닿았어도 다 돈 문장은 성공이고, 드라이버가 배치마다 여닫는
/// 트랜잭션은 사용자의 트랜잭션으로 보이지 않는다.
#[tokio::test(start_paused = true)]
async fn read_only_batches_end_with_rollback() {
    for late_cancel in [false, true] {
        let (mut conn, mut server) = connection_with(AccessMode::ReadOnly, 1 << 20);
        let cancel = conn.cancel_handle();
        let transaction = conn.transaction_watch();
        server
            .send(&message(&[
                transaction_began(7),
                done(MORE, 0),
                columns(),
                row(9),
                done(MORE | COUNT, 1),
                error(3998),
                done(FAILED, 0),
            ]))
            .await;
        let Execution::Rows(mut stream) = conn.execute("SELECT 1").await.unwrap() else {
            panic!("열이 있는 결과여야 한다");
        };
        assert_eq!(transaction.get(), TransactionStatus::Idle);

        if late_cancel {
            cancel.cancel().await.unwrap();
            server.send(&message(&[done(ATTENTION, 0)])).await;
        }

        let chunk = stream.next_chunk(ALL).await.unwrap().unwrap();
        assert_eq!(chunk.row(0).unwrap(), full(9));
        assert!(!stream.next_result().await.unwrap(), "{late_cancel}");
    }
}
