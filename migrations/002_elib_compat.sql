-- elib-rs / elib-scan 集成兼容层
-- edu.db 为唯一主库，resources 为唯一真实数据源；elib 侧通过视图读取、通过触发器写入。
-- elib-rs 启动时执行的 SCHEMA 中 CREATE TABLE IF NOT EXISTS 遇到同名视图会静默跳过。

-- ============ 规范模型扩展 ============

-- 图书扩展元数据（resources 表结构保持不变，避免影响 sqlx FromRow）
CREATE TABLE IF NOT EXISTS resource_book_meta (
    resource_id INTEGER PRIMARY KEY REFERENCES resources(id) ON DELETE CASCADE,
    isbn        TEXT    NOT NULL DEFAULT '',
    publisher   TEXT    NOT NULL DEFAULT '',
    pages       INTEGER NOT NULL DEFAULT 0,
    price       REAL    NOT NULL DEFAULT 0,
    introduce   TEXT    NOT NULL DEFAULT '',
    file_ext    TEXT    NOT NULL DEFAULT '',
    shelf       TEXT    NOT NULL DEFAULT ''
);

-- 公告（规范模型）
CREATE TABLE IF NOT EXISTS placards (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    title      TEXT    NOT NULL,
    content    TEXT    NOT NULL DEFAULT '',
    created_at TEXT    NOT NULL DEFAULT (datetime('now')),
    created_by INTEGER REFERENCES users(id)
);
CREATE INDEX IF NOT EXISTS idx_placards_created ON placards(created_at);

-- 书架分类接入代码表
INSERT OR IGNORE INTO code_categories(code, name) VALUES ('shelf', '书架分类');
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '综合图书馆', '综合图书馆', 1  FROM code_categories WHERE code='shelf';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '教育图书馆', '教育图书馆', 2  FROM code_categories WHERE code='shelf';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '文学图书馆', '文学图书馆', 3  FROM code_categories WHERE code='shelf';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '哲学图书馆', '哲学图书馆', 4  FROM code_categories WHERE code='shelf';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '理论图书馆', '理论图书馆', 5  FROM code_categories WHERE code='shelf';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '医学图书馆', '医学图书馆', 6  FROM code_categories WHERE code='shelf';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '法律图书馆', '法律图书馆', 7  FROM code_categories WHERE code='shelf';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '军事图书馆', '军事图书馆', 8  FROM code_categories WHERE code='shelf';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '旅游图书馆', '旅游图书馆', 9  FROM code_categories WHERE code='shelf';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '经济图书馆', '经济图书馆', 10 FROM code_categories WHERE code='shelf';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '传记图书馆', '传记图书馆', 11 FROM code_categories WHERE code='shelf';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '建筑图书馆', '建筑图书馆', 12 FROM code_categories WHERE code='shelf';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '交通图书馆', '交通图书馆', 13 FROM code_categories WHERE code='shelf';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '科学图书馆', '科学图书馆', 14 FROM code_categories WHERE code='shelf';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '信息技术馆', '信息技术馆', 15 FROM code_categories WHERE code='shelf';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '音乐影视馆', '音乐影视馆', 16 FROM code_categories WHERE code='shelf';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '历史图书馆', '历史图书馆', 17 FROM code_categories WHERE code='shelf';

-- elib-scan --schema edu 写入的 res_type 值
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '图书', '图书', 6 FROM code_categories WHERE code='filetype';

INSERT OR IGNORE INTO permissions(code, name, module) VALUES
    ('placard.manage', '公告管理',     'placard'),
    ('book.sync',      '图书目录同步', 'resource'),
    ('code.manage',    '代码表管理',   'code');

-- 替代 elib-rs SCHEMA 中不可在视图上建立的三个索引
CREATE INDEX IF NOT EXISTS idx_resources_name  ON resources(name);
CREATE INDEX IF NOT EXISTS idx_resources_author ON resources(author);
CREATE INDEX IF NOT EXISTS idx_resources_ext    ON resources(res_type);

-- ============ elib 兼容视图 ============

-- book：12 列与 elib-rs 的 BookView / 全部 SELECT 保持一致
CREATE VIEW IF NOT EXISTS book AS
SELECT r.sn                       AS code,
       r.name                     AS name,
       COALESCE(m.isbn, '')       AS isbn,
       r.author                   AS author,
       COALESCE(m.publisher, '')  AS publisher,
       COALESCE(m.pages, 0)       AS pages,
       COALESCE(m.price, 0)       AS price,
       r.download_count           AS usertime,
       COALESCE(m.shelf, '')      AS fenlei,
       COALESCE(m.introduce, '')  AS introduce,
       COALESCE(m.file_ext, '')   AS type,
       r.file_path                AS path
FROM resources r
LEFT JOIN resource_book_meta m ON m.resource_id = r.id
WHERE r.is_deleted = 0;

-- get_read 的阅读计数回写到规范表
CREATE TRIGGER IF NOT EXISTS book_usertime_sync
INSTEAD OF UPDATE OF usertime ON book
BEGIN
    UPDATE resources SET download_count = NEW.usertime WHERE sn = OLD.code;
END;

-- categories：书架分类不再双份，直接读 code_items('shelf')
CREATE VIEW IF NOT EXISTS categories AS
SELECT ci.id AS id, ci.name AS name, ci.sort_order AS sort
FROM code_items ci
JOIN code_categories cc ON cc.id = ci.category_id
WHERE cc.code = 'shelf';

CREATE TRIGGER IF NOT EXISTS categories_insert_sync
INSTEAD OF INSERT ON categories
BEGIN
    INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT cc.id, NEW.name, NEW.name, COALESCE(NEW.sort, 0)
    FROM code_categories cc WHERE cc.code = 'shelf';
END;

-- placard：公告写入 placards，ptime 为 UTC 秒
CREATE VIEW IF NOT EXISTS placard AS
SELECT id, title, content,
       CAST(strftime('%s', created_at) AS INTEGER) AS ptime
FROM placards;

CREATE TRIGGER IF NOT EXISTS placard_insert_sync
INSTEAD OF INSERT ON placard
BEGIN
    INSERT INTO placards(title, content, created_at)
    VALUES (NEW.title, NEW.content,
            datetime(COALESCE(NEW.ptime, strftime('%s', 'now')), 'unixepoch'));
END;

CREATE TRIGGER IF NOT EXISTS placard_delete_sync
INSTEAD OF DELETE ON placard
BEGIN
    DELETE FROM placards WHERE id = OLD.id;
END;

-- winpass：只读兼容视图，杜绝 elib 侧生成第二套账号表。
-- SSO 后 elib-rs 的登录与用户管理直接使用 users 表 + Argon2。
CREATE VIEW IF NOT EXISTS winpass AS
SELECT username AS yonghu, password_hash AS mima, 1 AS mima_is_bcrypt
FROM users WHERE account_valid = 1;
