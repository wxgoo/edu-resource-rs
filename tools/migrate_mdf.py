#!/usr/bin/env python3
"""
存量 MDF 数据迁移工具（cscedc 教学资源库）。

背景：
  原包 DataBase/cscedc_Data.MDF 是 SQL Server 7/2000 专有格式，本机无 SQL Server
  实例（包内 AttachDB.exe 只是调用本机已装 SQL Server）。本工具直接读取 MDF 字节，
  用行记录特征启发式恢复纯数据，映射到新 SQLite schema。

安全原则（对应重写目标）：
  1. 只读 MDF 文件，绝不执行其中任何字节；
  2. 只导出纯文本数据字段，绝不导出任何 .asp/.dll/.exe/脚本内容；
  3. 恢复结果标记为「待核对」，不自动设为正式资源；
  4. 导入前先做安全过滤：路径不得含脚本扩展名、不得含目录穿越。

用法：
  python tools/migrate_mdf.py --mdf <原MDF> --db <目标SQLite> [--dry-run]

输出：
  - 资源记录写入 resources 表（is_checked=0，需人工审核）
  - 迁移报告 tools/migration_report.json
"""
import argparse
import hashlib
import json
import os
import re
import sqlite3
import sys
from collections import Counter

# 资源文件路径 + 文件名 + 扩展名
PATH_RE = re.compile(
    r'([A-Za-z0-9_:/\.\-]{8,160}/)'
    r'([A-Za-z0-9_\u4e00-\u9fa5（）()\s\-]{2,60}?)'
    r'\.(mp3|swf|htm|html|jpg|jpeg|gif|bmp|png|doc|docx|xls|xlsx|ppt|pptx|avi|rm|rmvb|wmv|mpg|mpeg|txt|flv)',
    re.I,
)
# 中文资源标题
TITLE_RE = re.compile(
    r'([\u4e00-\u9fa5][\u4e00-\u9fa5A-Za-z0-9（）()\s\-]{1,45}?)'
    r'[,\.](mp3|swf|htm|jpg|gif|doc|xls|ppt|avi|rm|wmv|mpg|png|txt)',
    re.I,
)
# 危险扩展名（恢复时直接丢弃）
DANGEROUS = re.compile(
    r'\.(asp|aspx|asa|cer|php|jsp|cgi|exe|dll|com|bat|cmd|js|vbs|sh|py|pl|hta|shtml)$', re.I
)


def is_safe_path(path: str) -> bool:
    """安全过滤：拒绝脚本扩展名与路径穿越。"""
    if DANGEROUS.search(path):
        return False
    if '..' in path or '\x00' in path or '\\' in path:
        return False
    return True


def recover_resources(mdf_path):
    """从 MDF 恢复资源记录。"""
    data = open(mdf_path, 'rb').read()
    text = data.decode('gbk', 'ignore')

    records = {}
    for m in PATH_RE.finditer(text):
        raw_path, filename, ext = m.group(1), m.group(2).strip(), m.group(3).lower()
        # 清理行边界粘连：路径可能被前面的数字行号污染（如 "172/cscallres/..."）。
        # 真实路径以 / 或已知卷名开头，取最后一个绝对/相对卷起点。
        raw_path = re.sub(r'^\d{1,6}(?=/)', '', raw_path)
        for marker in ('/cscallres/', '/Xkjx/', 'cscallres/', 'Xkjx/', 'upload'):
            idx = raw_path.lower().rfind(marker)
            if idx > 0:
                raw_path = raw_path[idx:]
                break
        full = raw_path + filename + '.' + ext
        if not is_safe_path(full):
            continue
        # 用路径+文件名去重
        key = full.lower()
        if key in records:
            continue
        # 推断资源类型
        type_map = {
            'mp3': '音频', 'wav': '音频', 'swf': '动画', 'flv': '视频',
            'avi': '视频', 'rm': '视频', 'rmvb': '视频', 'wmv': '视频',
            'mpg': '视频', 'mpeg': '视频', 'jpg': '图片', 'jpeg': '图片',
            'gif': '图片', 'bmp': '图片', 'png': '图片', 'doc': '文档',
            'docx': '文档', 'xls': '文档', 'xlsx': '文档', 'ppt': '文档',
            'pptx': '文档', 'txt': '文本', 'htm': '网页', 'html': '网页',
        }
        records[key] = {
            'name': filename if re.search(r'[\u4e00-\u9fa5]', filename) else os.path.basename(full),
            'sn': 'MDF-' + hashlib.md5(full.encode()).hexdigest()[:10].upper(),
            'res_type': type_map.get(ext, '其他'),
            'file_path': full,
            'ext': ext,
        }

    titles = Counter(m.group(1).strip() for m in TITLE_RE.finditer(text))
    return list(records.values()), titles


def import_to_sqlite(records, db_path, dry_run=False):
    """导入资源记录到 SQLite（is_checked=0，待审核）。"""
    if dry_run:
        return {'imported': 0, 'skipped': 0, 'dry_run': True}

    conn = sqlite3.connect(db_path)
    imported = 0
    skipped = 0
    for r in records:
        try:
            conn.execute(
                """INSERT OR IGNORE INTO resources
                   (sn, name, res_type, file_path, is_checked, description, owner_id)
                   VALUES (?, ?, ?, ?, 0, ?, NULL)""",
                (r['sn'], r['name'], r['res_type'], r['file_path'],
                 '从原 MDF 恢复，待人工核对'),
            )
            imported += conn.total_changes > 0
            if conn.total_changes == 0:
                skipped += 1
        except sqlite3.Error:
            skipped += 1
    conn.commit()
    conn.close()
    return {'imported': imported, 'skipped': skipped, 'dry_run': False}


def main():
    ap = argparse.ArgumentParser(description='MDF 存量数据迁移工具')
    ap.add_argument('--mdf', required=True, help='原 MDF 文件路径')
    ap.add_argument('--db', default='data/edu.db', help='目标 SQLite 路径')
    ap.add_argument('--dry-run', action='store_true', help='只分析不导入')
    ap.add_argument('--report', default='tools/migration_report.json', help='报告输出路径')
    args = ap.parse_args()

    if not os.path.isfile(args.mdf):
        print(f'MDF 不存在: {args.mdf}', file=sys.stderr)
        sys.exit(1)

    records, titles = recover_resources(args.mdf)
    print(f'恢复资源记录: {len(records)} 条')
    print(f'识别中文标题: {len(titles)} 个（Top 10: {titles.most_common(10)}）')

    ext_dist = Counter(r['ext'] for r in records)
    print(f'扩展名分布: {ext_dist.most_common(12)}')

    result = import_to_sqlite(records, args.db, args.dry_run)
    print(f'导入结果: {result}')

    report = {
        'source_mdf': os.path.basename(args.mdf),
        'mdf_size': os.path.getsize(args.mdf),
        'warning': '启发式恢复，仅供人工核对；已过滤脚本扩展名与路径穿越。',
        'resource_count': len(records),
        'extension_distribution': dict(ext_dist),
        'top_titles': titles.most_common(30),
        'import_result': result,
        'sample_records': records[:20],
    }
    os.makedirs(os.path.dirname(args.report) or '.', exist_ok=True)
    with open(args.report, 'w', encoding='utf-8') as f:
        json.dump(report, f, ensure_ascii=False, indent=2)
    print(f'报告: {args.report}')


if __name__ == '__main__':
    main()
