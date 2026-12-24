-- README의 화면에 쓰는 지어낸 가게 데이터. 실행할 때마다 같은 값이 나온다.
CREATE TABLE customers (id INTEGER PRIMARY KEY, name TEXT NOT NULL, city TEXT NOT NULL, joined_on DATE NOT NULL);
CREATE TABLE products (id INTEGER PRIMARY KEY, name TEXT NOT NULL, category TEXT NOT NULL, price INTEGER NOT NULL);
CREATE TABLE orders (
  id INTEGER PRIMARY KEY,
  customer_id INTEGER NOT NULL REFERENCES customers (id),
  product_id INTEGER NOT NULL REFERENCES products (id),
  quantity INTEGER NOT NULL,
  status TEXT NOT NULL,
  ordered_at DATETIME NOT NULL,
  memo TEXT
);
CREATE INDEX orders_by_customer ON orders (customer_id, ordered_at);
CREATE VIEW monthly_sales AS
SELECT strftime('%Y-%m', o.ordered_at) AS month, count(*) AS orders, sum(o.quantity * p.price) AS total
FROM orders o JOIN products p ON p.id = o.product_id
GROUP BY month;

WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 40)
INSERT INTO customers
SELECT i, '고객 ' || printf('%03d', i),
  CASE i % 6 WHEN 0 THEN '서울' WHEN 1 THEN '부산' WHEN 2 THEN '대전' WHEN 3 THEN '광주' WHEN 4 THEN '인천' ELSE '제주' END,
  date('2025-01-01', '+' || (i * 11) || ' days')
FROM n;

INSERT INTO products VALUES
  (1, '원두 1kg', '커피', 28000), (2, '드리퍼', '도구', 15000), (3, '종이 필터 100매', '도구', 6000),
  (4, '머그잔', '잔', 12000), (5, '전기 주전자', '도구', 69000), (6, '콜드브루 500ml', '커피', 9500);

WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 1200)
INSERT INTO orders
SELECT i, 1 + (i * 7) % 40, 1 + (i * 5) % 6, 1 + (i * 3) % 4,
  CASE i % 9 WHEN 0 THEN '취소' WHEN 1 THEN '준비' WHEN 2 THEN '준비' ELSE '배송 완료' END,
  datetime('2026-01-02 09:00:00', '+' || (i * 397) || ' minutes'),
  CASE i % 8 WHEN 3 THEN '문 앞에 놓아 주세요' WHEN 6 THEN '선물 포장' END
FROM n;
