-- 常见资源分类 + 图书元数据扩展
-- 资源侧：学科 / 年级 / 资源类型统一由 code_items 驱动，前端下拉读取，支持增删改。
-- 图书侧：resource_book_meta.elib_file 记录同步到 elibrary 分类目录的文件名，
--         便于切换书架分类或删除资源时同步维护文件。

ALTER TABLE resource_book_meta ADD COLUMN elib_file TEXT NOT NULL DEFAULT '';

-- ---------- 学科 ----------
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '语文', '语文', 1 FROM code_categories WHERE code='subject';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '数学', '数学', 2 FROM code_categories WHERE code='subject';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '英语', '英语', 3 FROM code_categories WHERE code='subject';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '物理', '物理', 4 FROM code_categories WHERE code='subject';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '化学', '化学', 5 FROM code_categories WHERE code='subject';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '生物', '生物', 6 FROM code_categories WHERE code='subject';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '政治', '政治', 7 FROM code_categories WHERE code='subject';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '历史', '历史', 8 FROM code_categories WHERE code='subject';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '地理', '地理', 9 FROM code_categories WHERE code='subject';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '科学', '科学', 10 FROM code_categories WHERE code='subject';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '信息技术', '信息技术', 11 FROM code_categories WHERE code='subject';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '音乐', '音乐', 12 FROM code_categories WHERE code='subject';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '美术', '美术', 13 FROM code_categories WHERE code='subject';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '体育', '体育', 14 FROM code_categories WHERE code='subject';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '综合实践', '综合实践', 15 FROM code_categories WHERE code='subject';

-- ---------- 年级 ----------
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '小学一年级', '小学一年级', 1 FROM code_categories WHERE code='grade';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '小学二年级', '小学二年级', 2 FROM code_categories WHERE code='grade';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '小学三年级', '小学三年级', 3 FROM code_categories WHERE code='grade';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '小学四年级', '小学四年级', 4 FROM code_categories WHERE code='grade';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '小学五年级', '小学五年级', 5 FROM code_categories WHERE code='grade';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '小学六年级', '小学六年级', 6 FROM code_categories WHERE code='grade';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '初中一年级', '初中一年级', 7 FROM code_categories WHERE code='grade';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '初中二年级', '初中二年级', 8 FROM code_categories WHERE code='grade';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '初中三年级', '初中三年级', 9 FROM code_categories WHERE code='grade';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '高中一年级', '高中一年级', 10 FROM code_categories WHERE code='grade';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '高中二年级', '高中二年级', 11 FROM code_categories WHERE code='grade';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '高中三年级', '高中三年级', 12 FROM code_categories WHERE code='grade';

-- ---------- 资源类型（在 001 的课件/视频/音频/动画/文本基础上补充） ----------
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '电子书', '电子书', 6 FROM code_categories WHERE code='filetype';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '文档', '文档', 7 FROM code_categories WHERE code='filetype';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '图片', '图片', 8 FROM code_categories WHERE code='filetype';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '试卷', '试卷', 9 FROM code_categories WHERE code='filetype';
INSERT OR IGNORE INTO code_items(category_id, code, name, sort_order)
    SELECT id, '其他', '其他', 10 FROM code_categories WHERE code='filetype';
