-- 테마 확인: 키워드, 문자열, 숫자, 주석, NULL
SELECT 1 AS n, 'DA-DB' AS name, 3.14 AS pi, NULL AS empty_value, 'x' || 'y' AS joined
UNION ALL SELECT 2, '한글 글자', 2.72, NULL, upper('z')
UNION ALL SELECT 3, 'it''s', -1e3, NULL, lower('W');

/* 위험 SQL 확인 창 */
DROP TABLE IF EXISTS theme_check;
