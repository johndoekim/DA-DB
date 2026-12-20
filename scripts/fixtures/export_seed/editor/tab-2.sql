-- 내보내기 확인용 원본(#83). 글자(한글, 따옴표, 쉼표, 줄바꿈), 수, 시각, 참거짓, NULL, 바이트열이 든 10만 행.
CREATE TABLE IF NOT EXISTS export_src AS
SELECT g AS id,
       concat('사용자 ', g) AS name_ko,
       g * 1.5 AS amount,
       timestamptz '2026-12-13 09:30:00+09' + g * interval '1 second' AS at,
       g % 2 = 0 AS flag,
       CASE WHEN g % 10 = 0 THEN NULL ELSE concat('메모 "', g, '",', chr(10), '둘째 줄') END AS memo,
       decode(lpad(to_hex(g), 8, '0'), 'hex') AS raw
FROM generate_series(1, 100000) AS g;
