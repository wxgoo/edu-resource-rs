import json
import os
import urllib.error
import urllib.parse
import urllib.request

BASE = os.environ.get("BASE", "http://127.0.0.1:3200")
COOKIE = ""


def request(path, *, method="GET", headers=None, data=None):
    h = dict(headers or {})
    if COOKIE:
        h["Cookie"] = COOKIE
    req = urllib.request.Request(BASE + path, data=data, headers=h, method=method)
    try:
        resp = urllib.request.urlopen(req, timeout=15)
    except urllib.error.HTTPError as exc:
        resp = exc
    body = resp.read()
    return resp.status, resp.headers, body


def login():
    global COOKIE
    data = json.dumps({"username": "admin", "password": "TestPass123"}).encode()
    status, headers, body = request(
        "/api/auth/login",
        method="POST",
        headers={"Content-Type": "application/json"},
        data=data,
    )
    assert status == 200, (status, body)
    COOKIE = headers["Set-Cookie"].split(";")[0]


def media_path(path):
    return urllib.parse.urlencode({"path": path})


def main():
    status, _, _ = request("/api/media")
    assert status == 401, status

    login()

    status, _, body = request("/api/media")
    assert status == 200, (status, body)
    listing = json.loads(body)["data"]
    names = {entry["name"] for entry in listing["entries"]}
    assert "books" in names and "audio" in names and "readme.txt" in names
    assert "evil.asp" not in names

    status, _, body = request("/api/media?" + media_path("books"))
    assert status == 200, (status, body)
    assert any(e["name"] == "sample.pdf" for e in json.loads(body)["data"]["entries"])

    status, headers, body = request("/api/media/file?" + media_path("books/sample.pdf"))
    assert status == 200 and body.startswith(b"%PDF"), (status, body[:20])
    assert headers["Content-Type"].startswith("application/pdf")

    status, headers, body = request(
        "/api/media/file?" + media_path("audio/tone.wav"),
        headers={"Range": "bytes=0-99"},
    )
    assert status == 206, (status, body[:20])
    assert len(body) == 100
    assert headers["Content-Range"].startswith("bytes 0-99/")

    status, _, _ = request("/api/media/file?" + media_path("evil.asp"))
    assert status == 403, status

    status, _, _ = request("/api/media?" + media_path("../"))
    assert status == 400, status

    status, _, _ = request("/api/media/file?" + media_path("C:/Windows/win.ini"))
    assert status == 400, status

    status, _, _ = request("/api/media/file?" + media_path("readme.txt") + "&download=true")
    assert status == 200, status

    print("PASS: media list, PDF, WAV range, dangerous file, traversal, absolute path, download")


if __name__ == "__main__":
    main()
