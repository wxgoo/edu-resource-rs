"""目录搜索、OPDS 1.2、WebDAV 只读端到端测试（使用本地临时目录和账号）。"""
import base64
import json
import os
from pathlib import Path
import socket
import ssl
import subprocess
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
import xml.etree.ElementTree as ET

ROOT = Path(__file__).resolve().parents[1]
BIN_DIR = Path(os.environ.get("BIN_DIR", str(ROOT / "target" / "debug")))
USERNAME = "protocol_test"
PASSWORD = "ProtocolPass123"
NS = {"a": "http://www.w3.org/2005/Atom", "d": "DAV:"}


def free_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def main():
    with tempfile.TemporaryDirectory(prefix="protocol-test-", dir=ROOT / "testdata") as tmp:
        tmp = Path(tmp)
        media = tmp / "媒体库"
        (media / "books" / "nested").mkdir(parents=True)
        (media / "audio").mkdir()
        (media / "readme.txt").write_text("hello", encoding="utf-8")
        (media / "books" / "sample.pdf").write_bytes(b"%PDF-1.4\nprotocol-test\n")
        (media / "books" / "nested" / "课文 & 笔记.txt").write_text("笔记", encoding="utf-8")
        (media / "audio" / "tone.wav").write_bytes(bytes(range(256)) * 4)
        (media / "evil.asp").write_text("<% Execute request('x') %>", encoding="utf-8")
        try:
            (media / "outside-link").symlink_to(tmp / "媒体库" / "readme.txt", target_is_directory=False)
        except OSError:
            print("SKIP: 当前 Windows 账号无创建符号链接权限")

        env = os.environ.copy()
        env.update({
            "MEDIA_DIR": str(media),
            "DATABASE_URL": str(tmp / "test.db"),
            "PORT": str(free_port()),
            "SESSION_KEY": "11" * 64,
            "HTTPS_ENABLED": "false",
        })
        port = env["PORT"]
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
        proc = subprocess.Popen([str(BIN_DIR / "edu-resource-rs.exe")],
                                cwd=ROOT, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        base = f"{'https' if use_https else 'http'}://127.0.0.1:{port}"
        unverified = ssl._create_unverified_context() if use_https else None
        trusted = None
        basic = "Basic " + base64.b64encode(f"{USERNAME}:{PASSWORD}".encode()).decode()
        cookie = ""

        def request(path, *, method="GET", headers=None, data=None, auth=False, trusted_chain=True):
            h = dict(headers or {})
            if auth:
                h["Authorization"] = basic
            elif cookie:
                h["Cookie"] = cookie
            req = urllib.request.Request(base + path, data=data, headers=h, method=method)
            try:
                context = trusted if trusted_chain and trusted is not None else unverified
                resp = urllib.request.urlopen(req, timeout=10, context=context)
            except urllib.error.HTTPError as exc:
                resp = exc
            return resp.status, resp.headers, resp.read()

        try:
            deadline = time.time() + 20
            while True:
                try:
                    if request("/api/health")[0] == 200:
                        break
                except OSError:
                    pass
                if proc.poll() is not None or time.time() > deadline:
                    raise RuntimeError("服务启动失败: " + proc.stdout.read().decode("utf-8", "replace"))
                time.sleep(0.1)

            if use_https:
                cert_file = tmp / "tls" / "cert.pem"
                key_file = tmp / "tls" / "key.pem"
                assert cert_file.exists() and key_file.exists()
                cert_before = cert_file.read_bytes()
                key_before = key_file.read_bytes()
                assert b"PRIVATE KEY" in key_before
                trusted = ssl.create_default_context(cafile=str(cert_file))
                assert request("/api/health", trusted_chain=True)[0] == 200
                try:
                    urllib.request.urlopen(base + "/api/health", timeout=5)
                    raise AssertionError("未信任自签名证书的客户端不应连接成功")
                except urllib.error.URLError as exc:
                    assert isinstance(exc.reason, ssl.SSLCertVerificationError), exc
                with socket.create_connection(("127.0.0.1", int(port)), timeout=5) as raw:
                    raw.sendall(b"GET /api/health HTTP/1.1\r\nHost: localhost\r\n\r\n")
                    try:
                        plain = raw.recv(256)
                    except ConnectionResetError:
                        plain = b""
                    assert not plain.startswith(b"HTTP/1.1 200"), plain

            assert request("/opds")[0] == 401
            assert request("/opds/")[0] == 401
            assert request("/opds", headers={"Authorization": "Basic wrong"})[0] == 401
            unauthenticated_propfind = request("/webdav/", method="PROPFIND", headers={"Depth": "1"})
            assert unauthenticated_propfind[0] == 401, (unauthenticated_propfind[0], unauthenticated_propfind[2], request("/webdav/"), request("/webdav"))
            assert request("/api/media/search?q=pdf")[0] == 401
            status, login_headers, body = request("/api/auth/login", method="POST", data=json.dumps({
                "username": USERNAME, "password": PASSWORD}).encode(),
                headers={"Content-Type": "application/json"})
            assert status == 200, body
            cookie = login_headers["Set-Cookie"].split(";")[0]

            # 媒体目录递归搜索：中文、大小写不敏感、限制结果、隐藏/危险文件不可见。
            status, _, body = request("/api/media/search?q=SAMPLE")
            assert status == 200, body
            result = json.loads(body)["data"]
            assert [e["path"] for e in result["entries"]] == ["books/sample.pdf"], result
            status, _, body = request("/api/media/search?" + urllib.parse.urlencode({"path": "books", "q": "课文"}))
            result = json.loads(body)["data"]
            assert result["entries"][0]["path"] == "books/nested/课文 & 笔记.txt"
            assert json.loads(request("/api/media/search?q=asp")[2])["data"]["entries"] == []
            assert request("/api/media/search?q=%20")[0] == 400

            # OPDS：导航、递归搜索、中文文件名 XML 转义、文件与 Range。
            status, headers, body = request("/opds", auth=True)
            assert status == 200 and "opds-catalog" in headers["Content-Type"], body
            root_feed = ET.fromstring(body)
            title_node = root_feed.find("a:title", NS)
            assert title_node is not None and title_node.text.startswith("媒体库"), body.decode()
            assert root_feed.find("a:link[@rel='start']", NS).attrib["href"] == "/opds"
            status, _, body = request("/opds/search?q=" + urllib.parse.quote("sample"), auth=True)
            search_feed = ET.fromstring(body)
            links = search_feed.findall("a:entry/a:link", NS)
            assert len(links) == 1 and links[0].attrib["href"].endswith("/books/sample.pdf")
            status, _, body = request("/opds/search?q=" + urllib.parse.quote("课文"), auth=True)
            assert "课文 &amp; 笔记.txt" in body.decode()
            status, _, body = request("/opds/books", auth=True)
            assert status == 200
            ET.fromstring(body)
            status, headers, body = request("/opds/file/books/sample.pdf", auth=True)
            assert status == 200 and body.startswith(b"%PDF")
            status, headers, body = request("/opds/file/audio/tone.wav", headers={"Range": "bytes=0-99"}, auth=True)
            assert status == 206 and len(body) == 100 and headers["Content-Range"] == "bytes 0-99/1024"
            assert request("/opds/file/evil.asp", auth=True)[0] == 403
            assert request("/opds/file/../readme.txt", auth=True)[0] in (400, 404)
            status, _, body = request("/opds/file/books/nested/" + urllib.parse.quote("课文 & 笔记.txt"), auth=True)
            assert status == 200 and body.decode() == "笔记"

            # WebDAV：OPTIONS、Depth 0/1、根路径无斜杠、文件 GET/HEAD/Range、只读。
            status, headers, _ = request("/webdav", method="OPTIONS", auth=True)
            assert status == 200 and "PROPFIND" in headers["Allow"] and headers["DAV"] == "1"
            status, headers, body = request("/webdav", method="PROPFIND", headers={"Depth": "1"}, auth=True)
            assert status == 207 and headers["Content-Type"].startswith("application/xml")
            multistatus = ET.fromstring(body)
            hrefs = [e.find("d:href", NS).text for e in multistatus.findall("d:response", NS)]
            assert hrefs[0] == "/webdav/" and "/webdav/books/" in hrefs
            assert all("evil" not in href and "outside-link" not in href for href in hrefs)
            status, _, body = request("/webdav/books", method="PROPFIND", headers={"Depth": "0"}, auth=True)
            assert status == 207 and len(ET.fromstring(body).findall("d:response", NS)) == 1
            assert request("/webdav/", method="PROPFIND", headers={"Depth": "infinity"}, auth=True)[0] == 403
            status, _, body = request("/webdav/books/sample.pdf", auth=True)
            assert status == 200 and body.startswith(b"%PDF")
            status, headers, body = request("/webdav/books/sample.pdf", method="HEAD", auth=True)
            assert status == 200 and body == b"" and int(headers["Content-Length"]) > 0
            status, headers, body = request("/webdav/audio/tone.wav", headers={"Range": "bytes=10-19"}, auth=True)
            assert status == 206 and body == bytes(range(10, 20)) and headers["Content-Range"] == "bytes 10-19/1024"
            status, headers, body = request("/webdav/audio/tone.wav", method="HEAD", headers={"Range": "bytes=10-19"}, auth=True)
            assert status == 206 and body == b"" and headers["Content-Range"] == "bytes 10-19/1024"
            encoded_txt = urllib.parse.quote("books/nested/课文 & 笔记.txt")
            status, _, body = request("/webdav/" + encoded_txt, auth=True)
            assert status == 200 and body.decode() == "笔记"
            assert request("/webdav/books/sample.pdf", method="PUT", data=b"x", auth=True)[0] == 405
            assert request("/webdav/new.txt", method="MKCOL", auth=True)[0] == 405
            assert request("/webdav/books/sample.pdf", method="DELETE", auth=True)[0] == 405
            assert request("/webdav/evil.asp", auth=True)[0] == 403
            assert request("/webdav/outside-link", auth=True)[0] in (403, 404)
            assert request("/webdav/C%3A/Windows/win.ini", auth=True)[0] == 400
            assert request("/webdav/../readme.txt", auth=True)[0] in (400, 404)
            if use_https:
                proc.terminate()
                proc.wait(timeout=5)
                proc = subprocess.Popen([str(BIN_DIR / "edu-resource-rs.exe")],
                                        cwd=ROOT, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
                deadline = time.time() + 20
                while True:
                    try:
                        if request("/api/health")[0] == 200:
                            break
                    except OSError:
                        pass
                    if proc.poll() is not None or time.time() > deadline:
                        raise RuntimeError("HTTPS 重启失败")
                    time.sleep(0.1)
                assert cert_file.read_bytes() == cert_before
                assert key_file.read_bytes() == key_before
                print("PASS: HTTPS certificate trust/persistence, plaintext HTTP disabled")
            print("PASS: media recursive search, OPDS catalog/search/file/range, WebDAV options/propfind/get/head/range, auth and read-only protections")
        finally:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()


if __name__ == "__main__":
    main()
