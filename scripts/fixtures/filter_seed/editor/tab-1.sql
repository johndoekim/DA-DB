-- 결과 거르기 확인(#67): 수·글자·NULL·timetz 열 200행. capture_app.ps1 -Connect(PostgreSQL)와 함께 쓴다.
SELECT i AS id,
       '사용자 ' || i AS name,
       CASE WHEN i % 3 = 0 THEN NULL ELSE i * 1.5 END AS amount,
       time with time zone '09:30:00+09' + i * interval '1 minute' AS at_tz,
       CASE WHEN i % 2 = 0 THEN 'user' || i || '@example.com' END AS email
FROM generate_series(1, 200) AS i;
