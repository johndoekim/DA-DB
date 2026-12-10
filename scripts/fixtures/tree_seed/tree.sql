-- tree.db를 만든 SQL(scripts/fixtures/tree_seed). 바꾸면 tree.db도 다시 만든다:
--   python -c "import sqlite3; c = sqlite3.connect('tree.db'); c.executescript(open('tree.sql', encoding='utf-8').read()); c.execute('VACUUM')"
-- 테이블은 제약·인덱스·트리거 폴더, 뷰는 트리거 폴더가 보인다. SQLite 제약은 이름이 없다.
CREATE TABLE customers(
  id INTEGER PRIMARY KEY,
  email TEXT NOT NULL UNIQUE,
  name TEXT
);
CREATE TABLE orders(
  id INTEGER PRIMARY KEY,
  customer_id INTEGER NOT NULL REFERENCES customers(id),
  total NUMERIC CHECK (total >= 0),
  created TEXT
);
CREATE INDEX orders_customer ON orders(customer_id, created DESC);
CREATE INDEX orders_day ON orders(substr(created, 1, 10));
CREATE TABLE order_items(
  order_id INTEGER,
  line INTEGER,
  product TEXT,
  PRIMARY KEY (order_id, line),
  FOREIGN KEY (order_id) REFERENCES orders(id)
) WITHOUT ROWID;
CREATE TRIGGER orders_touch AFTER UPDATE OF total ON orders BEGIN SELECT 1; END;
CREATE TRIGGER "주문 기록" BEFORE INSERT ON orders BEGIN SELECT 1; END;
CREATE VIEW order_totals AS SELECT customer_id, sum(total) AS total FROM orders GROUP BY customer_id;
CREATE TRIGGER order_totals_delete INSTEAD OF DELETE ON order_totals BEGIN SELECT 1; END;
INSERT INTO customers(id, email, name) VALUES (1, 'kim@example.com', '김'), (2, 'lee@example.com', '이');
INSERT INTO orders(id, customer_id, total, created) VALUES (1, 1, 1200, '2026-12-01 09:00'), (2, 2, 300, '2026-12-02 10:30');
INSERT INTO order_items VALUES (1, 1, '연필'), (1, 2, '공책'), (2, 1, '지우개');
