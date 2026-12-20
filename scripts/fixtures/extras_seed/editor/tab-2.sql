-- COPY 10만 행(Ctrl+Home 뒤 ↓)과 도중 취소(↓ 두 번, 행마다 10 ms라 첫 묶음 전에 취소한다). 끝 문장으로 연결을 확인한다.
COPY (SELECT g, 'row ' || g FROM generate_series(1, 100000) AS g) TO STDOUT;
COPY (SELECT g, pg_sleep(0.01) FROM generate_series(1, 100000) AS g) TO STDOUT;
SELECT 1 AS still_connected;
