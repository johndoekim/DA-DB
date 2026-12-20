-- 문장 하나의 결과 여럿 확인(#76). capture_app.ps1 -Driver sqlserver -Connect(SQL Server)와 함께 쓴다.
-- 첫 문장(Ctrl+Home): 변수가 묶는 한 문장이 결과 셋을 낸다(탭 1-1, 1-2, 1-3).
DECLARE @t TABLE (id int, name nvarchar(40), at datetime2(7), zone datetimeoffset(0));
INSERT @t VALUES (1, N'가나다', '2026-12-19T09:30:00.1234567', '2026-12-19T09:30:00+09:00'),
                 (2, N'라마바', '2026-12-19T10:30:00.5', '2026-12-19T10:30:00-05:00');
SELECT * FROM @t;
SELECT COUNT(*) AS n, SUM(CAST(id AS decimal(10, 2))) AS total FROM @t;
SELECT name, CONVERT(varbinary(8), id) AS raw, CAST(1.5 AS money) AS price FROM @t ORDER BY id DESC;
GO
-- 둘째 문장: GO로 나뉜 배치. 앞 배치의 @t는 보이지 않는다.
SELECT @@VERSION AS version;
GO
-- 끝 문장(Ctrl+End): BEGIN으로 묶어 하나다. NOWAIT로 첫 결과를 바로 보낸 뒤 나머지를 기다린다. 그동안 취소할 수 있다.
BEGIN SELECT 1 AS first_result; RAISERROR('', 0, 1) WITH NOWAIT; WAITFOR DELAY '00:00:10'; SELECT 2 AS second_result; END
