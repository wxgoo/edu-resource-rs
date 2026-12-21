#!/usr/bin/env python3
"""
Mock clamd 服务器（用于验证 ClamAvScanner 的 INSTREAM 协议实现）。

按 clamd 的 zINSTREAM 协议接收数据，根据内容返回：
  - 含 'EICAR' 字符串 → FOUND（模拟检出）
  - 其他 → OK

用法：
  python tools/mock_clamd.py [--port 3310]

真实联调时不用这个，改用真 clamd；此脚本仅用于协议自测。
"""
import argparse
import socket
import struct
import threading

# 用自定义标记避免真实 EICAR 特征被本机杀软拦截
EICAR_SIGNATURE = b"MOCKVIRUS"


def handle(conn):
    try:
        req = conn.recv(4096)
        if not req.startswith(b"zINSTREAM\0"):
            conn.sendall(b"UNKNOWN COMMAND\n")
            return
        # zINSTREAM\0 之后是 [u32be 长度][数据]... [u32be 0]
        body = req[len(b"zINSTREAM\0"):]
        collected = bytearray()
        # 持续接收直到收到 4 字节 0 结束块
        while True:
            if len(body) >= 4:
                size = struct.unpack(">I", body[:4])[0]
                if size == 0:
                    break
                if len(body) >= 4 + size:
                    collected.extend(body[4:4 + size])
                    body = body[4 + size:]
                    continue
                # 数据未收全，先收齐这一块
                need = 4 + size - len(body)
                chunk = conn.recv(need)
                if not chunk:
                    break
                body += chunk
                continue
            chunk = conn.recv(65536)
            if not chunk:
                break
            body += chunk
        if EICAR_SIGNATURE in collected:
            conn.sendall(b"stream: Eicar-Test-Signature FOUND\n")
        else:
            conn.sendall(b"stream: OK\n")
    finally:
        conn.close()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--port", type=int, default=3310)
    ap.add_argument("--host", default="127.0.0.1")
    args = ap.parse_args()

    srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    srv.bind((args.host, args.port))
    srv.listen(8)
    print(f"mock clamd listening on {args.host}:{args.port}", flush=True)
    while True:
        conn, addr = srv.accept()
        threading.Thread(target=handle, args=(conn,), daemon=True).start()


if __name__ == "__main__":
    main()
