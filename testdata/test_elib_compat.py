"""验证 001+002+003 迁移：规范表齐备、兼容视图与触发器已移除（内存 SQLite）。"""
import sqlite3
from pathlib import Path

MIGRATIONS = Path(__file__).resolve().parents[1] / "migrations"
FILES = ("001_init.sql", "002_elib_compat.sql", "003_drop_elib_compat.sql")


def build():
    conn = sqlite3.connect(":memory:")
    conn.execute("PRAGMA foreign_keys=ON")
    for name in FILES:
        conn.executescript((MIGRATIONS / name).read_text(encoding="utf-8"))
    return conn


def main():
    # 002 单独应用时兼容层存在，003 之后必须被清空。
    c2 = sqlite3.connect(":memory:")
    for name in FILES[:2]:
        c2.executescript((MIGRATIONS / name).read_text(encoding="utf-8"))
    views_2 = [r[0] for r in c2.execute("SELECT name FROM sqlite_master WHERE type='view'")]
    trigs_2 = [r[0] for r in c2.execute("SELECT name FROM sqlite_master WHERE type='trigger'")]
    assert sorted(views_2) == ["book", "categories", "placard", "winpass"], views_2
    assert len(trigs_2) == 4, trigs_2
    c2.close()

    c = build()
    views = [r[0] for r in c.execute("SELECT name FROM sqlite_master WHERE type='view'")]
    trigs = [r[0] for r in c.execute("SELECT name FROM sqlite_master WHERE type='trigger'")]
    assert views == [] and trigs == [], (views, trigs)

    tables = {r[0] for r in c.execute("SELECT name FROM sqlite_master WHERE type='table'")}
    for name in ("resource_book_meta", "placards", "code_items", "code_categories",
                 "users", "resources", "permissions", "role_permissions", "user_groups"):
        assert name in tables, name

    shelves = c.execute(
        "SELECT ci.id, ci.name FROM code_items ci JOIN code_categories cc ON cc.id=ci.category_id "
        "WHERE cc.code='shelf' ORDER BY ci.sort_order, ci.id").fetchall()
    assert len(shelves) == 17, shelves
    assert c.execute("SELECT COUNT(*) FROM permissions").fetchone()[0] == 10
    idx = {r[0] for r in c.execute("SELECT name FROM sqlite_master WHERE type='index'")}
    for name in ("idx_book_meta_ext", "idx_resources_sn", "idx_resources_name",
                 "idx_resources_author", "idx_placards_created"):
        assert name in idx, name

    c.execute(
        "INSERT INTO resources (sn,name,author,file_path,res_type) VALUES (?,?,?,?,?)",
        ("code1", "唐诗", "李白", "综合图书馆/唐诗.pdf", "图书"),
    )
    c.execute(
        "INSERT INTO resource_book_meta (resource_id,isbn,publisher,pages,price,introduce,file_ext,shelf) "
        "VALUES (?,?,?,?,?,?,?,?)",
        (1, "9787", "中华书局", 320, 45.0, "简介", "pdf", "综合图书馆"),
    )

    # elib.rs 的 BOOK_VIEW_SELECT + BOOK_FROM 等价查询
    row = c.execute(
        "SELECT r.sn AS code, r.name, COALESCE(m.isbn,'') AS isbn, r.author, "
        "COALESCE(m.publisher,'') AS publisher, COALESCE(m.pages,0) AS pages, "
        "COALESCE(m.price,0) AS price, r.download_count AS usertime, "
        "COALESCE(m.shelf,'') AS fenlei, COALESCE(m.introduce,'') AS introduce, "
        "COALESCE(m.file_ext,'') AS type, r.file_path AS path "
        "FROM resources r LEFT JOIN resource_book_meta m ON m.resource_id=r.id "
        "WHERE r.is_deleted=0 AND r.sn=?", ("code1",)).fetchone()
    assert row == ("code1", "唐诗", "9787", "李白", "中华书局", 320, 45.0, 0,
                   "综合图书馆", "简介", "pdf", "综合图书馆/唐诗.pdf"), row

    # 阅读计数由 handler 直写规范表
    c.execute("UPDATE resources SET download_count = download_count + 1 WHERE sn=?", ("code1",))
    assert c.execute("SELECT download_count FROM resources WHERE sn=?", ("code1",)).fetchone()[0] == 1

    # 公告直写 placards，ptime 由 created_at 换算
    c.execute("INSERT INTO placards(title,content) VALUES (?,?)", ("公告", "内容"))
    pla = c.execute("SELECT id,title,content,CAST(strftime('%s',created_at) AS INTEGER) "
                    "FROM placards").fetchone()
    assert pla[1:3] == ("公告", "内容") and isinstance(pla[3], int) and pla[3] > 0, pla
    c.execute("DELETE FROM placards WHERE id=1")
    assert c.execute("SELECT COUNT(*) FROM placards").fetchone()[0] == 0

    # 软删除资源不应对老界面可见
    c.execute("UPDATE resources SET is_deleted=1 WHERE sn=?", ("code1",))
    assert c.execute("SELECT COUNT(*) FROM resources WHERE is_deleted=0").fetchone()[0] == 0

    print("PASS: 003 drops compat views/triggers, canonical tables + shelves + permissions + "
          "direct SQL used by merged elib module")


if __name__ == "__main__":
    main()
