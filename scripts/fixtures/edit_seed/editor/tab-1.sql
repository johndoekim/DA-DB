-- 셀 편집 확인(#71): 기본 키가 있는 테이블을 만들고 읽는다. key:ctrl+a, key:ctrl+enter로 모두 실행한다
CREATE TABLE IF NOT EXISTS items (id INTEGER PRIMARY KEY, name TEXT NOT NULL, qty INTEGER, memo TEXT);
INSERT OR IGNORE INTO items VALUES
  (1, '사과', 12, NULL), (2, '배', 5, '달다'), (3, '귤', 40, '겨울'), (4, '포도', 7, NULL), (5, '감', 21, '말랑');
SELECT * FROM items ORDER BY id;
