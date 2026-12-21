-- 教学资源库与管理系统 - 初始化 schema
-- 基于原 ASP 系统 (cscedc 库) 的表结构重新设计，保留核心字段并补齐约束。

-- ============ 用户与权限 ============

CREATE TABLE IF NOT EXISTS users (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    username        TEXT    NOT NULL UNIQUE,
    truename        TEXT    NOT NULL DEFAULT '',
    password_hash   TEXT    NOT NULL,
    account_valid   INTEGER NOT NULL DEFAULT 1,
    is_system       INTEGER NOT NULL DEFAULT 0,
    domain_id       INTEGER NOT NULL DEFAULT 1,
    description     TEXT    NOT NULL DEFAULT '',
    must_change_pwd INTEGER NOT NULL DEFAULT 0,
    created_at      TEXT    NOT NULL DEFAULT (datetime('now')),
    last_login_at   TEXT
);

CREATE TABLE IF NOT EXISTS groups (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    groupname   TEXT    NOT NULL UNIQUE,
    domain_id   INTEGER NOT NULL DEFAULT 1,
    is_system   INTEGER NOT NULL DEFAULT 0,
    description TEXT    NOT NULL DEFAULT ''
);

CREATE TABLE IF NOT EXISTS user_groups (
    user_id  INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    group_id INTEGER NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, group_id)
);

CREATE TABLE IF NOT EXISTS permissions (
    id       INTEGER PRIMARY KEY AUTOINCREMENT,
    code     TEXT NOT NULL UNIQUE,   -- 例如 resource.upload, user.manage
    name     TEXT NOT NULL,
    module   TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS role_permissions (
    group_id     INTEGER NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
    permission_id INTEGER NOT NULL REFERENCES permissions(id) ON DELETE CASCADE,
    PRIMARY KEY (group_id, permission_id)
);

-- ============ 代码表（原 code_detail / codetablecontrol） ============

CREATE TABLE IF NOT EXISTS code_categories (
    id   INTEGER PRIMARY KEY AUTOINCREMENT,
    code TEXT NOT NULL UNIQUE,   -- subject / grade / eduperiod / filetype ...
    name TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS code_items (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    category_id INTEGER NOT NULL REFERENCES code_categories(id) ON DELETE CASCADE,
    code        TEXT NOT NULL,
    name        TEXT NOT NULL,
    sort_order  INTEGER NOT NULL DEFAULT 0,
    UNIQUE (category_id, code)
);

-- ============ 资源库（原 res_parent / res_type / res_child） ============

CREATE TABLE IF NOT EXISTS resources (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    sn            TEXT    NOT NULL UNIQUE,          -- 原系统资源编号
    name          TEXT    NOT NULL,
    res_type      TEXT    NOT NULL DEFAULT '',      -- 课件/视频/音频/动画/文本
    file_path     TEXT    NOT NULL DEFAULT '',
    file_size     INTEGER NOT NULL DEFAULT 0,
    subject       TEXT    NOT NULL DEFAULT '',
    grade         TEXT    NOT NULL DEFAULT '',
    edutype       TEXT    NOT NULL DEFAULT '',
    knowledge_tag TEXT    NOT NULL DEFAULT '',
    keyword       TEXT    NOT NULL DEFAULT '',
    author        TEXT    NOT NULL DEFAULT '',
    description   TEXT    NOT NULL DEFAULT '',
    download_count INTEGER NOT NULL DEFAULT 0,
    is_checked    INTEGER NOT NULL DEFAULT 0,
    is_deleted    INTEGER NOT NULL DEFAULT 0,
    owner_id      INTEGER REFERENCES users(id),
    created_at    TEXT    NOT NULL DEFAULT (datetime('now')),
    updated_at    TEXT    NOT NULL DEFAULT (datetime('now'))
);

CREATE INDEX IF NOT EXISTS idx_resources_type   ON resources(res_type);
CREATE INDEX IF NOT EXISTS idx_resources_subject ON resources(subject);
CREATE INDEX IF NOT EXISTS idx_resources_grade  ON resources(grade);
CREATE INDEX IF NOT EXISTS idx_resources_deleted ON resources(is_deleted);

-- ============ 题库（原 st_* / test_*） ============

CREATE TABLE IF NOT EXISTS question_sets (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    name        TEXT NOT NULL,
    subject     TEXT NOT NULL DEFAULT '',
    description TEXT NOT NULL DEFAULT '',
    created_by  INTEGER REFERENCES users(id),
    created_at  TEXT NOT NULL DEFAULT (datetime('now'))
);

CREATE TABLE IF NOT EXISTS questions (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    set_id      INTEGER NOT NULL REFERENCES question_sets(id) ON DELETE CASCADE,
    qtype       TEXT NOT NULL DEFAULT 'single',  -- single/multi/judge
    title       TEXT NOT NULL,
    options     TEXT NOT NULL DEFAULT '[]',      -- JSON 数组
    answer      TEXT NOT NULL DEFAULT '',
    analysis    TEXT NOT NULL DEFAULT '',
    score       REAL NOT NULL DEFAULT 1.0,
    sort_order  INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS exam_scores (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    set_id     INTEGER NOT NULL REFERENCES question_sets(id),
    user_id    INTEGER NOT NULL REFERENCES users(id),
    score      REAL NOT NULL,
    submitted_at TEXT NOT NULL DEFAULT (datetime('now'))
);

-- ============ 统计（原 Tongji） ============

CREATE TABLE IF NOT EXISTS access_logs (
    id         INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id    INTEGER REFERENCES users(id),
    action     TEXT NOT NULL,
    resource_id INTEGER REFERENCES resources(id),
    ip         TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL DEFAULT (datetime('now'))
);

-- ============ 初始数据 ============

INSERT OR IGNORE INTO code_categories(code, name) VALUES
    ('subject', '学科'), ('grade', '年级'), ('eduperiod', '学段'), ('filetype', '资源类型');

INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '课件', '课件', 1 FROM code_categories WHERE code='filetype';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '视频', '视频', 2 FROM code_categories WHERE code='filetype';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '音频', '音频', 3 FROM code_categories WHERE code='filetype';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '动画', '动画', 4 FROM code_categories WHERE code='filetype';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '文本', '文本', 5 FROM code_categories WHERE code='filetype';

INSERT OR IGNORE INTO permissions(code, name, module) VALUES
    ('resource.view',   '查看资源',   'resource'),
    ('resource.upload', '上传资源',   'resource'),
    ('resource.edit',   '编辑资源',   'resource'),
    ('resource.delete', '删除资源',   'resource'),
    ('user.manage',     '用户管理',   'user'),
    ('group.manage',    '用户组管理', 'user'),
    ('stats.view',      '查看统计',   'stats');
