"""端到端上传安全测试。"""
import urllib.request
import urllib.error
import json
import uuid

BASE = "http://127.0.0.1:3100"
COOKIE = None


def request(path, data=None, headers=None, method=None):
    global COOKIE
    h = dict(headers or {})
    if COOKIE:
        h["Cookie"] = COOKIE
    req = urllib.request.Request(BASE + path, data=data, headers=h, method=method)
    try:
        r = urllib.request.urlopen(req, timeout=10)
    except urllib.error.HTTPError as e:
        r = e
    setcookie = r.headers.get("Set-Cookie")
    if setcookie and "edu_session=" in setcookie:
        COOKIE = setcookie.split(";")[0]
    body = r.read()
    return r.status, body, r.headers


def login():
    data = json.dumps({"username": "admin", "password": "TestPass123"}).encode()
    status, body, _ = request(
        "/api/auth/login", data, {"Content-Type": "application/json"}
    )
    print(f"[login] {status}")
    assert status == 200, body.decode(errors="replace")
    assert COOKIE, "没有拿到会话 Cookie"


def multipart(filename, content, mime, extra_fields=None):
    boundary = "----WB" + uuid.uuid4().hex
    parts = []
    for k, v in (extra_fields or {}).items():
        parts.append(
            f"--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n".encode()
        )
    parts.append(
        f"--{boundary}\r\n"
        f'Content-Disposition: form-data; name="file"; filename="{filename}"\r\n'
        f"Content-Type: {mime}\r\n\r\n".encode()
    )
    parts.append(content)
    parts.append(f"\r\n--{boundary}--\r\n".encode())
    return b"".join(parts), f"multipart/form-data; boundary={boundary}"


def upload(label, filename, content, mime, expect_ok, expect_status=None):
    body, ctype = multipart(filename, content, mime, {"name": label})
    status, resp, _ = request(
        "/api/upload", body, {"Content-Type": ctype}, method="POST"
    )
    try:
        j = json.loads(resp)
    except Exception:
        j = {"error": resp.decode(errors="replace")}
    ok = j.get("ok")
    passed = (ok == expect_ok) and (expect_status is None or status == expect_status)
    mark = "PASS" if passed else "FAIL"
    err = j.get("error") or "—"
    print(f"[{mark}] {label:28} HTTP {status} ok={ok} err={err}")
    return passed, j


def download(resource_id):
    status, body, headers = request(f"/api/resources/{resource_id}/download")
    cd = headers.get("Content-Disposition", "")
    ctype = headers.get("Content-Type", "")
    print(f"[download] HTTP {status} type={ctype} disposition={cd[:60]} bytes={len(body)}")
    assert status == 200
    assert "attachment" in cd, "未强制附件下载"
    assert "nosniff" in headers.get("X-Content-Type-Options", "")
    assert body.startswith(b"\x89PNG"), "下载内容不匹配"
    return body


if __name__ == "__main__":
    login()
    results = []

    # 合法 PNG → 应成功
    png = open("testdata/photo.png", "rb").read()
    ok, j = upload("合法PNG", "photo.png", png, "image/png", True)
    results.append(ok)
    if ok:
        rid = j["data"]["id"]
        stored = j["data"]["stored_name"]
        print(f"       存储名={stored} 大小={j['data']['size']}")
        download(rid)

    # 危险扩展名 → 拒绝
    asp = open("testdata/shell.asp", "rb").read()
    results.append(upload("ASP后门", "shell.asp", asp, "text/html", False, 400)[0])

    # 双重扩展名 → 拒绝
    dbl = open("testdata/shell.asp.jpg", "rb").read()
    results.append(upload("双重扩展名", "shell.asp.jpg", dbl, "image/jpeg", False, 400)[0])

    # 伪装扩展名（魔数不符）→ 拒绝
    fake = open("testdata/fake.png", "rb").read()
    results.append(upload("伪装PNG", "fake.png", fake, "image/png", False, 400)[0])

    # 文本含 webshell 特征 → 拒绝
    note = open("testdata/note.txt", "rb").read()
    results.append(upload("文本webshell", "note.txt", note, "text/plain", False, 400)[0])

    # 危险 MIME → 拒绝
    results.append(upload("危险MIME", "ok.png", png, "text/html", False, 400)[0])

    # 路径穿越文件名 → 拒绝
    results.append(upload("路径穿越", "../../evil.png", png, "image/png", False, 400)[0])

    print(f"\n总计: {sum(results)}/{len(results)} 通过")
    assert all(results), "存在失败的测试"
