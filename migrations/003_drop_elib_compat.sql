-- 彻底集成：elib 老界面已并入主进程，SQL 直查规范表，不再需要兼容视图。
-- 002 保留建表/代码表/权限点等扩展；本迁移只移除视图与 INSTEAD OF 触发器。

DROP TRIGGER IF EXISTS book_usertime_sync;
DROP TRIGGER IF EXISTS categories_insert_sync;
DROP TRIGGER IF EXISTS placard_insert_sync;
DROP TRIGGER IF EXISTS placard_delete_sync;

DROP VIEW IF EXISTS book;
DROP VIEW IF EXISTS categories;
DROP VIEW IF EXISTS placard;
DROP VIEW IF EXISTS winpass;

-- 老界面查询的实际索引需求（002 的 idx_resources_ext 建在 res_type 上，
-- 而图书格式筛选走 resource_book_meta.file_ext）。
CREATE INDEX IF NOT EXISTS idx_book_meta_ext ON resource_book_meta(file_ext);
CREATE INDEX IF NOT EXISTS idx_resources_sn ON resources(sn);
