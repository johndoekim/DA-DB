-- 탭 1: 몇 초 걸리는 쿼리(다른 탭 실행 중 알림 확인용)
WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c WHERE x < 30000000)
SELECT count(*) AS n FROM c;

DROP TABLE IF EXISTS tab_check;
