-- 수동 커밋 확인(#63): 실행하면 트랜잭션이 열리고, 커밋·롤백 버튼이나 Ctrl+Shift+C·R로 끝낸다
CREATE TABLE IF NOT EXISTS commit_check (id integer PRIMARY KEY, memo text);
INSERT INTO commit_check (memo) VALUES ('수동 커밋');
