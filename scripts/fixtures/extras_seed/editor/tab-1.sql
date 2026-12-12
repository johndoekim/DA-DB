-- 결과 표 다듬기 확인(#82). capture_app.ps1 -Connect(PostgreSQL)와 함께 쓴다.
-- 첫 문장(Ctrl+Home): 2,500행이라 첫 묶음 뒤에 더 받을 행이 남는다. 받은 행 정렬 뒤 서버에서 정렬, 범위 선택, 고정.
-- 고정 탭 이름에 SQL 머리가 들어가므로 이 문장에는 '|'를 쓰지 않는다(capture_app.ps1이 '|'로 단계를 나눈다).
SELECT i AS id,
       concat('사용자 ', i) AS name,
       i * 1.5 AS amount,
       concat('user', i, '@example.com') AS email
FROM generate_series(1, 2500) AS i;

-- 끝 문장(Ctrl+End): COPY … TO STDOUT의 CSV 결과(머리글 줄이 열 이름).
COPY (SELECT i AS id, '사용자 ' || i AS name FROM generate_series(1, 2500) AS i) TO STDOUT WITH (FORMAT csv, HEADER);
