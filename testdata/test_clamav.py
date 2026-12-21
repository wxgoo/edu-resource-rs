"""ClamAV 扫描链路端到端测试。"""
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
        r = urllib.request.urlopen(req, timeout=15)
    except urllib.error.HTTPError as e:
        r = e
    sc = r.headers.get("Set-Cookie")
    if sc and "edu_session=" in sc:
        COOKIE = sc.split(";")[0]
    return r.status, r.read(), r.headers


def multipart(filename, content, mime):
    b = "----WB" + uuid.uuid4().hex
    body = (
        f"--{b}\r\n"
        f'Content-Disposition: form-data; name="file"; filename="{filename}"\r\n'
        f"Content-Type: {mime}\r\n\r\n".encode()
        + content + f"\r\n--{b}--\r\n".encode()
    )
    return body, f"multipart/form-data; boundary={b}"


def upload(label, filename, content, mime, expect_ok):
    body, ct = multipart(filename, content, mime)
    status, resp, _ = request("/api/upload", body, {"Content-Type": ct}, "POST")
    j = json.loads(resp)
    passed = j.get("ok") == expect_ok
    print(f"[{'PASS' if passed else 'FAIL'}] {label:20} HTTP {status} ok={j.get('ok')} "
          f"scanner={(j.get('data') or {}).get('scanner','-')} err={j.get('error') or '-'}")
    return passed


def main():
    status, _, _ = request("/api/auth/login",
        json.dumps({"username": "admin", "password": "TestPass123"}).encode(),
        {"Content-Type": "application/json"})
    assert status == 200 and COOKIE, "登录失败"

    png = open("testdata/photo.png", "rb").read()
    virus = open("testdata/virus.txt", "rb").read()

    results = []
    results.append(upload("正常PNG(应通过)", "photo.png", png, "image/png", True))
    results.append(upload("模拟病毒(应拒绝)", "virus.txt", virus, "text/plain", False))

    # fail-closed 验证：停掉 mock clamd 后上传应失败
    print("\n注意：fail-closed 验证需停止 mock clamd 后重跑上传。")

    print(f"\n总计: {sum(results)}/{len(results)} 通过")
    assert all(results)


if __name__ == "__main__":
    main()
