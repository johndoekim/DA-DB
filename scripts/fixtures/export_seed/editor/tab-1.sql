-- 내보내기 확인(#83). capture_app.ps1 -Connect(PostgreSQL)와 함께 쓴다. 탭 2의 문장으로 export_src(10만 행)를 먼저 만든다.
-- 첫 문장(Ctrl+Home): 첫 묶음 1,000행만 표에 받는다. 관계 하나를 읽어 SQL INSERT의 테이블 이름이 export_src로 채워진다.
SELECT * FROM export_src ORDER BY id;

-- 끝 문장(Ctrl+End): 행마다 0.5 ms 자서 10만 행에 약 50초 걸린다. 다시 실행해 내보내다 취소한다.
SELECT g AS id, concat('행 ', g) AS label, pg_sleep(0.0005) AS slept FROM generate_series(1, 100000) AS g;
