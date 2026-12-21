#!/usr/bin/env python3
"""
SQL Server 7/2000 MDF 数据恢复工具（针对 cscedc 库）。

背景：原包 cscedc_Data.MDF 是 SQL Server 7/2000 专有页格式，本机无可用的
SQL Server 实例（包内 AttachDB.exe 只是调用本机已装 SQL Server，本机没有）。
本工具直接解析 MDF 的页与行记录，尽力恢复纯数据（不读取/执行任何脚本）。

安全原则：
  - 只读 MDF 文件，不执行其中任何字节；
  - 只输出纯文本数据（字符串/数字），不导出任何 .asp/.dll/.exe 内容；
  - 恢复结果需人工核对后再导入新系统。

用法：
  python tools/mdf_recover.py <MDF路径> [--out <输出JSON>]
"""
import argparse
import json
import os
import re
import struct
import sys
from collections import Counter, defaultdict

PAGE_SIZE = 8192


def u16(d, o):
    return struct.unpack_from('<H', d, o)[0]


def u32(d, o):
    return struct.unpack_from('<I', d, o)[0]


def gbk_text(raw):
    """把字节按 GBK 解码，只保留可读部分。"""
    try:
        s = raw.decode('gbk')
    except UnicodeDecodeError:
        s = raw.decode('gbk', 'ignore')
    # 去掉控制字符，保留中英文、数字、常见标点与路径符号
    return ''.join(c for c in s if c.isprintable())


class MdfReader:
    def __init__(self, path):
        self.data = open(path, 'rb').read()
        self.pages = len(self.data) // PAGE_SIZE
        self.obj_pages = defaultdict(list)  # obj_id -> [page_no]

    def page(self, n):
        return self.data[n * PAGE_SIZE:(n + 1) * PAGE_SIZE]

    def classify_pages(self):
        """按页头索引ID（0x28）归类数据页。"""
        for i in range(self.pages):
            pg = self.page(i)
            if pg[1] != 0x01:  # 只处理数据页
                continue
            obj = u32(pg, 0x28)
            self.obj_pages[obj].append(i)
        return self.obj_pages

    def strings_in_page(self, n, min_len=4):
        """提取页内所有可打印 GBK 中文/ASCII 串及其偏移。"""
        pg = self.page(n)
        results = []
        # 连续可打印字节段（GBK 双字节高位 > 0x7f 也算可打印部分）
        start = None
        for i, b in enumerate(pg):
            printable = (32 <= b < 127) or b >= 0x80
            if printable and start is None:
                start = i
            elif not printable and start is not None:
                if i - start >= min_len:
                    raw = pg[start:i]
                    text = gbk_text(raw)
                    if len(text) >= min_len:
                        results.append((start, text))
                start = None
        if start is not None and len(pg) - start >= min_len:
            text = gbk_text(pg[start:])
            if len(text) >= min_len:
                results.append((start, text))
        return results


def guess_tables(reader):
    """按页内字符串特征推测表用途。"""
    table_pages = defaultdict(list)
    for obj, pages in reader.obj_pages.items():
        sample = []
        for p in pages[:3]:
            sample.extend(t for _, t in reader.strings_in_page(p))
        blob = ' '.join(sample)
        kind = 'unknown'
        if re.search(r'\.htm|\.mp3|\.asp|uploads?/|audio/', blob, re.I) or re.search(r'[\u4e00-\u9fa5]{2,}', blob):
            if '听力' in blob or '苏州园林' in blob or '.htm' in blob or '.mp3' in blob:
                kind = 'resources'
        if re.search(r'\badmin\b|系统管理员|useraccount', blob, re.I):
            kind = 'users'
        if re.search(r'课件|视频|音频|学科|年级|学段', blob):
            if kind == 'unknown':
                kind = 'codes'
        table_pages[kind].extend(pages)
    return table_pages


def extract_strings(reader, pages):
    """从指定页集合提取所有字符串。"""
    out = []
    for p in pages:
        for off, text in reader.strings_in_page(p):
            out.append({'page': p, 'offset': off, 'text': text})
    return out


def main():
    ap = argparse.ArgumentParser(description='MDF 数据恢复工具')
    ap.add_argument('mdf', help='MDF 文件路径')
    ap.add_argument('--out', default='mdf_recovered.json', help='输出 JSON 路径')
    args = ap.parse_args()

    if not os.path.isfile(args.mdf):
        print(f'文件不存在: {args.mdf}', file=sys.stderr)
        sys.exit(1)

    reader = MdfReader(args.mdf)
    reader.classify_pages()
    print(f'文件 {os.path.getsize(args.mdf)} 字节，{reader.pages} 页，'
          f'数据页按对象ID分为 {len(reader.obj_pages)} 组')

    tables = guess_tables(reader)
    print('推测的表：')
    for kind, pages in tables.items():
        print(f'  {kind:10} {len(pages):4} 页')

    result = {
        'source': os.path.basename(args.mdf),
        'warning': '启发式恢复结果，仅供人工核对；不含任何脚本/可执行文件。',
        'tables': {},
    }
    for kind, pages in tables.items():
        rows = extract_strings(reader, pages)
        result['tables'][kind] = rows
        print(f'  {kind}: 提取 {len(rows)} 条字符串记录')

    with open(args.out, 'w', encoding='utf-8') as f:
        json.dump(result, f, ensure_ascii=False, indent=2)
    print(f'已输出: {args.out}')


if __name__ == '__main__':
    main()
