"""生成 Windows x64 发布 ZIP 与 SHA256 校验文件。"""
import hashlib
import shutil
from pathlib import Path
import zipfile

ROOT = Path(__file__).resolve().parents[1]
DIST = ROOT / "dist" / "edu-resource-rs-win-x64"

for sub in ("elib/elibrary", "elib/images", "elib/css", "elib/download/tools",
            "elib/templates", "data/tls", "uploads", "media", "static", "migrations"):
    (DIST / sub).mkdir(parents=True, exist_ok=True)

for src, name in (
    (ROOT / "target/release/edu-resource-rs.exe", "edu-resource-rs.exe"),
    (ROOT / "target/release/edu-launcher.exe", "edu-launcher.exe"),
    (ROOT / "target/release/seed_admin.exe", "seed_admin.exe"),
    (ROOT / "static/index.html", "static/index.html"),
    (ROOT / "start.ps1", "start.ps1"),
    (ROOT / "start.bat", "start.bat"),
    (ROOT / "install-service.ps1", "install-service.ps1"),
    (ROOT / "uninstall-service.ps1", "uninstall-service.ps1"),
    (ROOT / "Dockerfile", "Dockerfile"),
    (ROOT / "docker-compose.yml", "docker-compose.yml"),
    (ROOT / ".env.example", ".env.example"),
    (ROOT / "使用说明.txt", "使用说明.txt"),
):
    shutil.copy2(src, DIST / name)
for f in (ROOT / "migrations").glob("*.sql"):
    shutil.copy2(f, DIST / "migrations" / f.name)
# 模板改为运行时加载：必须随包发布，改 HTML 后无需重编译。
for f in (ROOT / "src/elib/templates").glob("*.html"):
    shutil.copy2(f, DIST / "elib/templates" / f.name)

out = DIST.parent / "edu-resource-rs-win-x64.zip"
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
    for p in sorted(DIST.rglob("*")):
        z.write(p, str(p.relative_to(DIST.parent)) + ("/" if p.is_dir() else ""))
with zipfile.ZipFile(out) as z:
    assert z.testzip() is None
    names = z.namelist()
for required in (
    "edu-resource-rs-win-x64/migrations/003_drop_elib_compat.sql",
    "edu-resource-rs-win-x64/edu-resource-rs.exe",
    "edu-resource-rs-win-x64/edu-launcher.exe",
    "edu-resource-rs-win-x64/seed_admin.exe",
    "edu-resource-rs-win-x64/static/index.html",
    "edu-resource-rs-win-x64/elib/templates/main.html",
    "edu-resource-rs-win-x64/start.ps1",
    "edu-resource-rs-win-x64/start.bat",
    "edu-resource-rs-win-x64/install-service.ps1",
    "edu-resource-rs-win-x64/uninstall-service.ps1",
    "edu-resource-rs-win-x64/Dockerfile",
    "edu-resource-rs-win-x64/docker-compose.yml",
    "edu-resource-rs-win-x64/.env.example",
    "edu-resource-rs-win-x64/使用说明.txt",
):
    assert required in names, required
assert not any(n.endswith((".pem", ".pdb", ".db")) or "testdata" in n for n in names)
data = out.read_bytes()
digest = hashlib.sha256(data).hexdigest()
(out.parent / "edu-resource-rs-win-x64.zip.sha256").write_text(
    digest + "  edu-resource-rs-win-x64.zip\n", encoding="ascii")
print("entries:", len(names))
print("size:", len(data))
print("SHA256:", digest)
print("--- entries ---")
print("\n".join(names))
