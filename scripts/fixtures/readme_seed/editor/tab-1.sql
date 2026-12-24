SELECT o.id, o.ordered_at, c.name AS customer, c.city, p.name AS product, o.quantity, o.quantity * p.price AS total, o.status, o.memo
FROM orders o
JOIN customers c ON c.id = o.customer_id
JOIN products p ON p.id = o.product_id
ORDER BY o.ordered_at DESC;

SELECT * FROM monthly_sales;
