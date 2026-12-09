-- 값 패널 확인: 셋째 열은 JSON 글자, 넷째 열은 바이트, 다섯째 열은 NULL과 빈 문자열
WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 40)
SELECT i AS id,
       '사용자 ' || i AS name,
       json_object('id', i, 'name', '사용자 ' || i, 'tags', json_array('admin', 'ko'),
                   'profile', json_object('city', '서울', 'since', 2020 + i % 5, 'active', json('true'))) AS profile,
       x'48656c6c6f2c20444120444221' AS raw,
       CASE WHEN i % 2 = 0 THEN NULL ELSE '' END AS memo
FROM n;

-- 큰 값: 8번째 행에 약 3.6 MB 한 줄 글자(앞 1 MiB만 보인다)와 70,000바이트(앞 64 KiB만 보인다)
WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 40)
SELECT i AS id,
       '사용자 ' || i AS name,
       CASE WHEN i = 8 THEN replace(hex(zeroblob(600000)), '00', 'lorem ') ELSE 'x' END AS big_text,
       CASE WHEN i = 8 THEN zeroblob(70000) ELSE x'00' END AS big_bytes
FROM n;
