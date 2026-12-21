"""完全集成端到端测试：单进程单端口、统一 edu_session 认证、规范表直查。

需要环境变量：
  ELIB_SCAN_EXE  elib-scan.exe 路径（--schema edu 写入规范表）
  BIN_DIR        本仓库 edu-resource-rs.exe / seed_admin.exe 所在目录（默认 target/debug）
  TEST_HTTPS     default / 1 时用 HTTPS 启动
"""
import base64
import json
import os
from pathlib import Path
import shutil
import socket
import sqlite3
import ssl
import subprocess
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request

ROOT = Path(__file__).resolve().parents[1]
BIN_DIR = Path(os.environ.get("BIN_DIR", str(ROOT / "target" / "debug")))
ELIB_SCAN = Path(os.environ["ELIB_SCAN_EXE"])
USERNAME = "sso_test"
PASSWORD = "SsoPass123"


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return None


def free_port():
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def main():
    tmp = Path(tempfile.mkdtemp(prefix="integration-", dir=ROOT / "testdata"))
    try:
        elib_root = tmp / "elib"
        library = elib_root / "elibrary"
        books = tmp / "书源"
        (books / "综合图书馆").mkdir(parents=True)
        (books / "新书架测试").mkdir()
        library.mkdir(parents=True)
        (elib_root / "download" / "tools").mkdir(parents=True)
        (elib_root / "images").mkdir()
        (elib_root / "css").mkdir()
        shutil.copytree(ROOT / "src" / "elib" / "templates", elib_root / "templates")
        (elib_root / "download" / "tools" / "PPView.exe").write_bytes(b"MZTOOL")
        (books / "综合图书馆" / "唐诗.pdf").write_bytes(b"%PDF-1.4\nintegration\n")
        (books / "综合图书馆" / "笔记.txt").write_text("笔记", encoding="utf-8")
        (books / "新书架测试" / "手册.caj").write_bytes(b"CAJTEST\x00\x01\x02")
        (books / "综合图书馆" / "页面.html").write_text("<script>x</script>", encoding="utf-8")
        (tmp / "outside-secret.txt").write_text("SECRET", encoding="utf-8")

        db = tmp / "edu.db"
        env = os.environ.copy()
        env.update({
            "MEDIA_DIR": str(library),
            "DATABASE_URL": str(db),
            "PORT": str(free_port()),
            "SESSION_KEY": "22" * 64,
            "HTTPS_ENABLED": "false",
            "ELIB_ROOT": str(elib_root),
            "TEMPLATE_RELOAD_SECS": "1",
        })
        https_mode = os.environ.get("TEST_HTTPS", "0")
        use_https = https_mode in ("1", "default")
        if use_https:
            env.update({"TLS_DIR": str(tmp / "tls")})
            if https_mode == "1":
                env["HTTPS_ENABLED"] = "true"
            else:
                env.pop("HTTPS_ENABLED", None)
        subprocess.run([str(BIN_DIR / "seed_admin.exe"), USERNAME, PASSWORD],
                       cwd=ROOT, env=env, check=True, capture_output=True)
        proc = subprocess.Popen([str(BIN_DIR / "edu-resource-rs.exe")], cwd=ROOT, env=env,
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        base = f"{'https' if use_https else 'http'}://127.0.0.1:{env['PORT']}"
        handlers = [NoRedirect]
        if use_https:
            handlers.append(urllib.request.HTTPSHandler(context=ssl._create_unverified_context()))
        opener = urllib.request.build_opener(*handlers)
        cookie = ""

        def http(path, *, method="GET", headers=None, data=None):
            req = urllib.request.Request(base + path, data=data, headers=headers or {}, method=method)
            try:
                r = opener.open(req, timeout=10)
                return r.status, r.headers, r.read()
            except urllib.error.HTTPError as e:
                return e.code, e.headers, e.read()

        try:
            deadline = time.time() + 25
            while True:
                try:
                    if http("/api/health")[0] == 200:
                        break
                except OSError:
                    pass
                if proc.poll() is not None or time.time() > deadline:
                    out = proc.stdout.read().decode("utf-8", "replace") if proc.stdout else ""
                    raise RuntimeError(f"服务启动失败: {out}")
                time.sleep(0.2)

            # 1. 兼容视图与触发器已被 003 迁移移除，规范表齐备
            conn = sqlite3.connect(db)
            views = [r[0] for r in conn.execute("SELECT name FROM sqlite_master WHERE type='view'")]
            triggers = [r[0] for r in conn.execute("SELECT name FROM sqlite_master WHERE type='trigger'")]
            versions = [r[0] for r in conn.execute("SELECT version FROM _sqlx_migrations ORDER BY version")]
            assert views == [] and triggers == [], (views, triggers)
            assert versions == [1, 2, 3], versions
            for t in ("resource_book_meta", "placards", "code_items", "users", "resources"):
                assert conn.execute("SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name=?", (t,)).fetchone()[0] == 1
            conn.close()

            # 2. 命名空间：统一前端在 /，老界面在 /elib，独立登录页已删除
            status, _, body = http("/")
            assert status == 200 and "教学资源库".encode() in body, (status, body[:200])
            assert http("/elib")[0] in (302, 303)
            assert http("/elib/")[0] in (302, 303)
            assert http("/elib/login")[0] == 404
            assert http("/elib/main")[0] in (302, 303)  # 未登录 → 统一前端

            # 3. 扫描器写入规范模型
            r = subprocess.run(
                [str(ELIB_SCAN), str(books), str(db), "--elib-root", str(library),
                 "--copy", "--schema", "edu", "--verbose"],
                capture_output=True, text=True)
            assert r.returncode == 0, r.stderr + r.stdout
            assert "新增:   4" in r.stdout, r.stdout
            conn = sqlite3.connect(db)
            rows = conn.execute(
                "SELECT r.sn, r.name, r.file_path, r.file_size, m.file_ext, m.shelf "
                "FROM resources r JOIN resource_book_meta m ON m.resource_id=r.id "
                "WHERE r.res_type='图书' ORDER BY r.name").fetchall()
            assert len(rows) == 4, rows
            sn = {r[1]: r[0] for r in rows}
            assert all(r[2].startswith(("综合图书馆/", "新书架测试/")) for r in rows), rows
            assert conn.execute("SELECT COUNT(*) FROM code_items ci JOIN code_categories cc "
                                "ON cc.id=ci.category_id WHERE cc.code='shelf' AND ci.name='新书架测试'").fetchone()[0] == 1
            conn.close()

            # 4. 一次登录，统一 Cookie 同时适用于 /api 与 /elib
            status, headers, body = http(
                "/api/auth/login", method="POST",
                headers={"Content-Type": "application/json"},
                data=json.dumps({"username": USERNAME, "password": PASSWORD}).encode())
            assert status == 200, (status, body)
            cookie = headers["Set-Cookie"].split(";")[0]
            assert cookie.startswith("edu_session="), cookie
            h = {"Cookie": cookie}
            basic = "Basic " + base64.b64encode(f"{USERNAME}:{PASSWORD}".encode()).decode()

            status, _, body = http("/api/codes/shelf", headers=h)
            assert status == 200 and "新书架测试" in body.decode(), body
            status, _, body = http("/api/placards", headers=h)
            assert status == 200 and json.loads(body)["data"] == [], body

            # 5. 老格式经媒体浏览器 / OPDS / WebDAV 可见；html 可达但只能作为附件下载
            status, _, body = http("/api/media?path=" + urllib.parse.quote("新书架测试"), headers=h)
            assert status == 200 and "手册.caj" in body.decode(), body
            status, _, body = http("/opds/" + urllib.parse.quote("新书架测试"),
                                   headers={"Authorization": basic})
            assert status == 200 and "手册.caj" in body.decode(), body
            status, _, body = http("/webdav/" + urllib.parse.quote("新书架测试/手册.caj"),
                                   headers={"Authorization": basic})
            assert status == 200 and body.startswith(b"CAJTEST"), (status, body)
            status, _, body = http("/api/media?path=" + urllib.parse.quote("综合图书馆"), headers=h)
            assert status == 200 and "页面.html" in body.decode(), body

            # 5b. HTML 三重防护：octet-stream + attachment + nosniff + CSP sandbox
            html_path = urllib.parse.quote("综合图书馆/页面.html")
            expected_headers = {
                "Content-Type": "application/octet-stream",
                "X-Content-Type-Options": "nosniff",
                "Content-Security-Policy": "sandbox",
            }
            for path, extra in (
                ("/api/media/file?path=" + html_path, h),
                ("/opds/file/" + html_path, {"Authorization": basic}),
                ("/webdav/" + html_path, {"Authorization": basic}),
                ("/elib/elibrary/" + html_path, h),
            ):
                status, headers, body = http(path, headers=extra)
                assert status == 200, (path, status, body[:200])
                assert headers.get("Content-Disposition", "").startswith("attachment"), (path, dict(headers))
                for key, value in expected_headers.items():
                    assert headers.get(key) == value, (path, key, headers.get(key))
                assert b"<script>" in body, (path, body[:200])

            # 6. 老界面直查规范表：首页 / 书架 / 详情 / 目录 / 用户管理 / 搜索 / 公告
            status, _, body = http("/elib/main", headers=h)
            assert status == 200 and "电子阅览室".encode() in body, (status, body[:300])
            assert "综合图书馆".encode() in body
            status, _, body = http("/elib/left", headers=h)
            assert status == 200 and "信息技术馆".encode() in body, body
            status, _, body = http("/elib/manage/users", headers=h)
            assert status == 200 and USERNAME.encode() in body, body
            status, _, body = http("/elib/read/more?code=" + sn["唐诗"], headers=h)
            assert status == 200 and "唐诗".encode() in body, body
            status, _, body = http("/elib/read/list?elib=" + urllib.parse.quote("综合图书馆"), headers=h)
            assert status == 200 and "唐诗.pdf".encode() in body, body
            status, _, body = http("/elib/read/search", headers=h)
            assert status == 200 and "pdf".encode() in body.lower(), body
            status, _, body = http("/elib/read/search", method="POST",
                                   headers={**h, "Content-Type": "application/x-www-form-urlencoded"},
                                   data=urllib.parse.urlencode({"name": "唐诗"}).encode())
            assert status == 200 and "唐诗".encode() in body, body
            status, _, body = http("/elib/placard", headers=h)
            assert status == 200, (status, body)
            status, _, body = http("/elib/dl/ppt", headers=h)
            assert status == 200 and b"PPView.exe" in body, body
            assert b"&#x2F;elib&#x2F;static&#x2F;tools" in body or b"/elib/static/tools" in body
            status, _, body = http("/elib/help", headers=h)
            assert status == 200, (status, body)

            # 7. 路径穿越防护与静态鉴权（统一重定向到 /）
            status, _, body = http("/elib/read/list?path=../../..", headers=h)
            assert status == 200 and b"SECRET" not in body, body
            status, headers, _ = http("/elib/elibrary/" + urllib.parse.quote("综合图书馆/唐诗.pdf"))
            assert status in (302, 303) and headers.get("Location") == "/", (status, headers.get("Location"))
            status, _, body = http("/elib/elibrary/" + urllib.parse.quote("综合图书馆/唐诗.pdf"), headers=h)
            assert status == 200 and body.startswith(b"%PDF"), (status, body)
            status, _, body = http("/elib/static/tools/PPView.exe", headers=h)
            assert status == 200 and body == b"MZTOOL", (status, body)

            # 8. 公告直写 placards，两处读到的都是同一份数据
            status, _, _ = http(
                "/elib/manage/pla/add", method="POST",
                headers={**h, "Content-Type": "application/x-www-form-urlencoded"},
                data=urllib.parse.urlencode({"title": "集成公告", "content": "内容"}).encode())
            assert status in (302, 303), status
            status, _, body = http("/api/placards", headers=h)
            data = json.loads(body)["data"]
            assert len(data) == 1 and data[0]["title"] == "集成公告", body
            status, _, body = http("/elib/placard", headers=h)
            assert "集成公告".encode() in body, body
            status, _, body = http("/elib/manage/plas", headers=h)
            assert "集成公告".encode() in body, body
            pla_id = data[0]["id"]
            assert http("/elib/manage/pla/del?id=" + str(pla_id), headers=h)[0] in (302, 303)
            assert json.loads(http("/api/placards", headers=h)[2])["data"] == []

            # 9. get_read 直接回写 resources.download_count（不再经触发器）
            before = sqlite3.connect(db).execute(
                "SELECT download_count FROM resources WHERE sn=?", (sn["唐诗"],)).fetchone()[0]
            status, headers, _ = http("/elib/read/read?code=" + sn["唐诗"], headers=h)
            location = urllib.parse.unquote(headers.get("Location", ""))
            assert status in (302, 303) and "唐诗.pdf" in location, (status, location)
            assert location.startswith("/elib/elibrary/"), location
            after = sqlite3.connect(db).execute(
                "SELECT download_count FROM resources WHERE sn=?", (sn["唐诗"],)).fetchone()[0]
            assert after == before + 1, (before, after)

            # 10. 模板运行时加载 + 热重载：改 HTML 无需重编译或重启
            (elib_root / "templates" / "help.html").write_text(
                "<h1>热重载标记 9F3A</h1>", encoding="utf-8")
            deadline = time.time() + 8
            while True:
                status, _, body = http("/elib/help", headers=h)
                if status == 200 and "热重载标记 9F3A".encode() in body:
                    break
                if time.time() > deadline:
                    raise AssertionError((status, body[:300]))
                time.sleep(0.5)

            print("PASS: single-process merge, edu_session cookie for /api + /elib, "
                  "003 drops compat views, direct SQL on canonical tables, "
                  "scan --schema edu, legacy formats OPDS/WebDAV, traversal & static guards, "
                  "html attachment guards, template hot reload")
        finally:
            if proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    proc.kill()
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    main()
