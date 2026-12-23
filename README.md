# 教学资源库与管理系统 · Rust 重写版

原系统（南京楚风科技有限公司《教学资源库&管理平台 2.0》，2005 年）的现代化重写版本。
原包已被确认植入后门（`WWWRoot/file/3uwfa83eop48af4ea/fghi4ajv4.asp`，伪装成 ASP 的 Access 数据库），
本版本从零实现，**不复用任何原始代码或二进制文件**，杜绝后门随代码迁移。

## 架构

| 层 | 技术 | 说明 |
|---|---|---|
| Web 框架 | Axum 0.7 | 异步、类型安全 |
| 数据库 | SQLite | 零配置单文件；如需对接现有 SQL Server，改 sqlx feature 即可 |
| ORM | sqlx 0.8 | 编译期 SQL 校验 |
| 密码 | Argon2 | 替代原系统的 `sa` 空密码明文认证 |
| 会话 | 签名 Cookie | 密钥通过 `SESSION_KEY` 注入 |
| 传输加密 | 内置 HTTPS / Rustls | 默认启用；支持正式 PEM 证书或本地自签名证书 |
| 前端 | 原生 HTML/JS | 极简示例，可替换为任意前端 |

## 快速开始

> 使用 Windows 发布包时无需安装 Rust：**双击 `edu-launcher.exe`** 即可打开图形启动管理器（原生窗口，无 cmd 黑框）。端口、会话密钥、媒体目录、电子阅览室目录都可手工输入或自动读取/生成，配置保存在 `data/launcher.json`；窗口内可一键完成“启动服务 / 安装为服务 / 卸载服务 / 创建管理员 / 打开网页”。

### 部署方式

**图形启动器（推荐，Windows）**

双击 `edu-launcher.exe`：首次进入自动生成 128 字符会话密钥并填入默认目录，按需修改后点“保存配置”，在下方填用户名/密码点“创建管理员”，再点“启动服务”或“安装为服务”。安装/卸载服务需右键“以管理员身份运行”启动器。四个旧脚本（`start.bat` / `start.ps1` / `install-service.ps1` / `uninstall-service.ps1`）已移除，能力全部内置到启动器。

**Windows 服务（无控制台窗口，适合常驻）**

右键 `edu-launcher.exe` →“以管理员身份运行”，点“安装为服务”即可。服务名 `EduResourceRs`，开机自动启动。启动器会生成并保存 `SESSION_KEY`，把数据库、媒体、电子阅览室、上传、证书、静态页面路径全部写成绝对路径写入服务环境，因此不依赖当前登录用户，也不会出现 cmd 窗口。卸载同样在管理员启动器中点“卸载服务”。访问地址仍为 `https://localhost:3100`。

**NAS / Docker**

```bash
cp .env.example .env
# 编辑 .env：SESSION_KEY 用 openssl rand -hex 64 生成；TLS_HOST 设为 NAS 的 IP 或域名
docker compose up -d --build
```

持久化目录：`data`（数据库与证书）、`media`、`elib`、`uploads`。如需 ARM 架构（多数 NAS）：

```bash
docker buildx build --platform linux/amd64,linux/arm64 -t edu-resource-rs:latest --push .
```

### 1. 安装 Rust（如未安装）

```bash
# Windows: 访问 https://rustup.rs 下载 rustup-init.exe 安装
# 安装后确认：
cargo --version
```

### 2. 编译运行

```bash
cd edu-resource-rs

# 设置会话密钥：必须是 64 字节，即 128 个 hex 字符（每个 hex 字符 4 bit，合计 512 bit）
# 可用 openssl rand -hex 64 生成；PowerShell 生成方式见发布包《使用说明.txt》
export SESSION_KEY=你的128个hex字符密钥   # Windows PowerShell: $env:SESSION_KEY="..."

# 运行（首次会自动建库并迁移）。可指定 PORT，默认 3100
export PORT=3100
cargo run --bin edu-resource-rs
```

服务默认使用 HTTPS，访问 <https://localhost:3100>。首次启动会在 `data/tls/` 自动生成并持久化自签名证书，浏览器会提示不受信任；测试时可手动信任，正式部署请配置受信任证书（见下文）。

> 端口说明：默认 3100。若机器上 3000 被其它本地代理工具（如 fastgithub）占用，
> 访问 `127.0.0.1:3000` 会被劫持导致请求超时，此时换一个端口即可。

### HTTPS 配置

默认启用 HTTPS，不再同时提供明文 HTTP。本地首次运行自动生成 `data/tls/cert.pem` 和 `data/tls/key.pem`，重启复用，有效期 10 年；请勿外泄或提交私钥。

正式部署使用证书颁发机构签发的证书（PEM 格式，证书链可包含中间证书）：

```powershell
$env:HTTPS_ENABLED = "true"
$env:TLS_CERT = "D:\certs\lib.example.com-fullchain.pem"
$env:TLS_KEY = "D:\certs\lib.example.com-key.pem"
$env:PUBLIC_BASE_URL = "https://lib.example.com"
.\edu-resource-rs.exe
```

自签名证书适用于本机或内网测试。浏览器提示不受信任时，可临时继续访问；更稳妥的做法是将 `data/tls/cert.pem` 导入系统“受信任的根证书颁发机构”。OPDS/WebDAV 客户端也需信任该证书，否则会拒绝连接。通过局域网 IP 访问时，设置 `TLS_HOST="192.168.1.8"`（须在证书生成前设置；已生成证书时请改用新的 `TLS_DIR` 重新生成，或配置正式证书）。

仅在明确需要明文 HTTP 的隔离测试环境设置 `$env:HTTPS_ENABLED="false"`。启用 HTTPS 后，原 `http://localhost:3100` 不再可用，请访问 `https://localhost:3100`；OPDS 和 WebDAV 地址也改为 `https://`。

### 上传相关配置

| 环境变量 | 默认值 | 说明 |
|---|---|---|
| `UPLOAD_DIR` | `uploads` | 隔离存储目录，**必须在 Web 静态目录 `static` 之外** |
| `UPLOAD_MAX_BYTES` | `20971520`（20MiB） | 单文件大小上限，同时限制请求体大小 |
| `MEDIA_DIR` | `media` | 只读媒体浏览器、OPDS、WebDAV 共用根目录 |
| `ELIB_ROOT` | `elib` | 电子阅览室老界面资源根目录（含 `elibrary/`、`images/`、`css/`、`download/tools/`、`templates/`） |
| `TEMPLATE_RELOAD_SECS` | `30` | 老界面模板热重载检查间隔（秒）；模板改动无需重编译或重启 |
| `PUBLIC_BASE_URL` | 未设置 | 对外访问的协议地址前缀，如 `https://lib.example.com`；反向代理后建议设置 |
| `HTTPS_ENABLED` | `true` | 默认只启用 HTTPS；显式设为 `false` 才恢复 HTTP |
| `TLS_DIR` | `data/tls` | 自签名证书与私钥保存目录 |
| `TLS_CERT` / `TLS_KEY` | `data/tls/cert.pem` / `data/tls/key.pem` | 正式证书和私钥的 PEM 路径，必须同时提供 |
| `TLS_HOST` | `localhost` | 自签名证书附加的主机名或 IP；始终包含 localhost、127.0.0.1、::1 |
| `CLAMAV_HOST` | 未设置 | 设置后启用 ClamAV 扫描（如 `127.0.0.1`） |
| `CLAMAV_PORT` | `3310` | clamd 的 INSTREAM 端口 |

未配置 ClamAV 时使用 no-op 扫描器；生产环境强烈建议配置 ClamAV，
扫描失败时上传会被拒绝（fail-closed），不会留下未扫描的文件。

#### ClamAV 联调验证

`tools/mock_clamd.py` 是一个符合 clamd INSTREAM 协议的模拟服务，用于协议自测：

```bash
python tools/mock_clamd.py --port 3310      # 启动模拟服务
CLAMAV_HOST=127.0.0.1 cargo run --bin edu-resource-rs
python testdata/test_clamav.py              # 端到端测试
```

已验证三种场景：**正常文件放行**、**含病毒标记文件被拒（FOUND）**、
**扫描器不可用时拒绝上传（fail-closed）**。生产环境改用真实 clamd 即可，无需改代码。

> 真实引擎安装：本机无 ClamAV，winget 源里有 `Cisco.ClamAV 1.5.5`，但官方 MSI 约 214MB，
> 当前网络下载过慢（5 分钟仅 3.4MB），未完成安装。已提供 `tools/setup_clamav.ps1`，
> 网络条件允许时以管理员 PowerShell 运行即可完成安装 + 病毒库更新 + clamd 启动。
> 在此之前，协议层已用 mock clamd 完整验证，代码无需改动即可切到真实引擎。

### 3. 创建初始管理员

数据库初始化后没有任何用户，用内置工具创建（密码自动做 Argon2 哈希，绝不明文存储）：

```bash
cargo run --bin seed_admin -- admin 你的密码
```

输出 `已创建管理员 admin` 和 `已为 admin 授予超级管理员组全部权限` 即可用该账号登录。

> 工具会自动创建「超级管理员」组并赋予全部权限码。若手动建用户而未加入有权限的组，
> 该用户虽能登录，但所有写操作都会返回 403。

## 已实现功能

- [x] 用户认证（登录/登出/修改密码，Argon2 哈希）
- [x] 基于用户组 + 权限码的鉴权
- [x] 资源列表（搜索/筛选/分页）
- [x] 资源创建/编辑/删除（软删除）/下载计数
- [x] **安全文件上传**：扩展名 + MIME + 文件头魔数三重校验、UUID 重命名、隔离存储、病毒扫描钩子
- [x] 受控文件下载（强制 attachment + nosniff + 路径穿越防护）
- [x] **只读媒体浏览器**：`MEDIA_DIR` 目录分类浏览、当前目录递归搜索、PDF 打开、音频/视频 Range 流式播放、电子书下载、白名单与路径穿越防护
- [x] **OPDS 1.2**：目录 feed、递归关键词搜索、电子书/音视频获取、HTTP Basic 认证
- [x] **WebDAV（只读）**：OPTIONS、PROPFIND（Depth 0/1）、GET/HEAD、Range；写操作返回 405
- [x] **内置 HTTPS**：默认启用 Rustls，自签名证书自动生成并持久化，支持加载正式 PEM 证书
- [x] **电子阅览室老界面（已完全并入）**：`/elib` 下的书架/检索/详情/公告/用户管理/阅读器下载，tera 模板内嵌、统一签名 Cookie、SQL 直查规范表
- [x] 用户列表/创建
- [x] 代码表（学科/年级/学段/资源类型）
- [x] 健康检查接口

## 待实现（按原系统功能）

- [ ] 文件上传（已实现基础安全上传，待补：断点续传/大文件分片）
- [ ] 题库与考试（`questions` / `exam_scores` 表已建）
- [ ] 统计分析（原 Tongji 模块）
- [ ] 资源审核流程
- [x] 存量数据迁移工具（`tools/migrate_mdf.py`，已实测导入 1687 条资源）

## 只读媒体浏览器

适用于“不上传，直接把分类书籍、音频、视频放进现有目录”的场景：

```powershell
$env:MEDIA_DIR = "D:\媒体库"
.\edu-resource-rs.exe
```

目录结构示例：

```text
D:\媒体库\
  语文\
    七年级\
      课文.pdf
  英语\
    听力\
      unit01.mp3
      unit01.wav
```

### 支持的格式（上传与媒体浏览一致）

| 类别 | 格式 |
|---|---|
| 电子书 | PDF、EPUB、MOBI、AZW、AZW3、PRC、DJVU/DJV、CHM、CBZ、CBR、RTF，以及国产私有格式 CAJ、NH、KDH、TEB、EBX、WDL、PDG |
| 文档 | DOC、DOCX、PPT、PPTX、XLS、XLSX、TXT、MD、CSV |
| 音频 | MP3、WAV、OGG、M4A、FLAC、AAC |
| 视频 | MP4、WEBM、OGV、MOV、MKV、AVI |
| 图片 | JPG、JPEG、PNG、GIF、BMP、WEBP |
| 压缩包 | ZIP、RAR、7Z |

说明：
- 上传与媒体浏览采用同一份格式白名单（HTML/HTM 除外——出于安全仅允许作为既有文件下载，不允许上传）。
- 图片、PDF、TXT/MD/CSV、常见音视频可在浏览器内嵌预览；EPUB 使用内置离线 epub.js 连续滚动阅读器，支持鼠标滚轮滚动、输入页码跳转、手机轻点右侧下一页 / 左侧上一页，以及键盘方向键翻页。DOC/DOCX/CAJ/PDG/WDL/CHM/MOBI 等专用格式显示提示并提供下载。
- 页头「📱 手机扫码」通过 `/api/lan-info` 与 `/api/lan-qr` 离线生成局域网访问二维码（无外部 CDN 依赖），多网卡可切换地址；手机需与电脑同局域网，首次访问自签名证书需手动信任。
- 上传会做扩展名 + 客户端 MIME + 文件魔数三重校验；可执行文件（PE/ELF）、脚本（ASP/PHP/JSP/JS 等）及 HTML/HTM 一律拒绝，伪装成电子书的可执行文件也会被魔数拦截。
- 所有接口需要登录；路径会规范化并校验，拒绝 `..`、绝对路径、符号链接越界和危险扩展名。

### 目录搜索

网页媒体浏览器中直接输入文件名关键词，搜索范围为**当前目录及全部子目录**；结果带相对路径，可直接打开或下载。接口为：

```text
GET /api/media/search?path=books&q=课文&limit=200
```

搜索不区分英文大小写，默认最多返回 200 条（上限 500 条），最多扫描 20000 个目录；达到上限时返回 `truncated=true`。隐藏文件、符号链接和非白名单文件不会出现在结果中。

### OPDS 1.2

阅读器目录地址填 `https://服务器地址:3100/opds`，用户名和密码使用系统账号。根 feed 列出媒体目录与文件，点击目录进入子 feed，点击文件获取电子书或音视频；也支持目录地址 `/opds/search?q=课文` 做全库文件名搜索。

目录和文件链接均为标准 OPDS Atom XML。反向代理部署时设置 `PUBLIC_BASE_URL=https://你的域名`，程序会据此生成 feed 中的绝对链接；未设置时使用当前主机下的绝对路径链接。

### WebDAV（只读）

挂载地址填 `https://服务器地址:3100/webdav/`，同样使用系统账号和密码。支持 `OPTIONS`、`PROPFIND`（`Depth: 0/1`）、`GET/HEAD` 和 Range；`PUT`、`DELETE`、`MKCOL`、`MOVE`、`COPY` 等写入操作返回 405。

OPDS/WebDAV 的 HTTP Basic 凭据就是数据库账号，不是新增的独立密码。程序默认启用 HTTPS，Basic 密码会加密传输；请确保证书受客户端信任，正式部署优先使用受信任的 CA 证书。`Depth: infinity` 被拒绝，大目录请逐层浏览；媒体根目录外的符号链接不会暴露。

## API 一览

| 方法 | 路径 | 说明 |
|---|---|---|
| GET | `/api/health` | 健康检查 |
| POST | `/api/auth/login` | 登录 |
| POST | `/api/auth/logout` | 登出 |
| GET | `/api/auth/me` | 当前用户 |
| POST | `/api/auth/change-password` | 修改密码 |
| GET | `/api/resources` | 资源列表（q/type/subject/grade/page） |
| POST | `/api/resources` | 创建资源 |
| POST | `/api/upload` | **上传文件**（multipart，字段 `file` + 可选元数据） |
| GET | `/api/resources/:id` | 资源详情 |
| PUT | `/api/resources/:id` | 更新资源 |
| DELETE | `/api/resources/:id` | 删除资源 |
| GET | `/api/resources/:id/download` | 下载资源 |
| GET | `/api/users` | 用户列表 |
| POST | `/api/users` | 创建用户 |
| GET | `/api/media?path=books/audio` | 只读媒体目录列表 |
| GET | `/api/media/search?path=books&q=课文&limit=200` | 递归搜索当前目录及子目录 |
| GET | `/opds` 或 `/opds/books` | OPDS 目录 feed（HTTP Basic 或登录 Cookie） |
| GET | `/opds/search?q=课文` | OPDS 全目录名称搜索 |
| GET | `/opds/file/books/a.pdf` | OPDS 文件获取，支持 Range |
| ANY | `/webdav`、`/webdav/books/` | WebDAV 只读目录；PROPFIND/GET/HEAD/OPTIONS |
| GET | `/api/media/file?path=books/a.pdf` | 打开/流式播放媒体文件 |
| GET | `/api/media/file?path=books/a.pdf&download=true` | 强制下载媒体文件 |
| GET | `/api/codes/:category` | 代码表项（filetype/subject/grade/shelf 等） |
| GET | `/api/categories` | 分类组列表 |
| POST | `/api/categories` | 新增分类组 |
| PUT | `/api/categories/:id` | 重命名分类组（shelf 组改名会同步迁移图书） |
| DELETE | `/api/categories/:id` | 删除分类组 |
| POST | `/api/categories/:id/items` | 新增分类项 |
| PUT | `/api/categories/items/:item_id` | 修改分类项（shelf 项改名会同步迁移图书） |
| DELETE | `/api/categories/items/:item_id` | 删除分类项（其下图书归入“未分类”） |

### 分类与图书上传

统一前端的上传表单中，资源类型 / 学科 / 年级 / **书架分类**均为下拉选择，选项来自代码表，
在页面「分类管理」中可增删改（需 `resource.edit` 权限）。常见学科、年级、资源类型由迁移
`004_common_categories.sql` 自动初始化。

上传时选择书架分类后：

1. 文件仍按 UUID 安全落盘到 `uploads/` 隔离目录；
2. 同时同步一份到 `elib/elibrary/<书架分类>/<原文件名>`，电子阅览室该分类下可直接浏览；
3. `resource_book_meta` 写入 `shelf` / `file_ext` / `elib_file`，供检索与详情展示。

「资源与图书管理」表格支持编辑（名称、作者、类型、学科、年级、书架分类、ISBN、出版社、
页数、价格、简介）与删除。切换书架分类会同步移动 `elibrary` 中的副本，删除资源会一并移除副本；
分类项改名/删除同样会同步维护图书归属，被删分类下的图书归入「未分类」。

## 安全改进（对比原系统）

1. **无后门**：不复用任何原始文件，从零实现。
2. **密码**：Argon2 哈希，原系统是 `sa` 空密码 + 明文。
3. **上传**：原系统的后门正是通过上传入口混入 Web 目录（随机名 `.asp` 文件伪装成数据库）。新版上传模块做了纵深防御：
   - 危险扩展名（asp/php/jsp/exe/js/svg 等）一律拒绝，**包括双重扩展名** `shell.asp.jpg`；
   - 白名单扩展名 + 客户端 MIME + **文件头魔数**三重校验，伪装成图片的脚本会被识破；
   - 文本类内容扫描 webshell 特征（`<%`、`eval(`、`WScript.Shell` 等）；
   - 落盘文件名只用 UUID，完全丢弃用户输入，杜绝路径穿越与伪装扩展名；
   - 文件存入 `uploads/` 隔离目录（Web 静态目录 `static/` 之外），无法通过 URL 直接访问；
   - 下载走受控接口，强制 `Content-Disposition: attachment` + `X-Content-Type-Options: nosniff`；
   - 下载前校验文件名必须是 UUID 格式，即使数据库被篡改也无法读取任意文件；
   - 预留 ClamAV 扫描钩子，扫描失败一律拒绝上传（fail-closed）。
4. **SQL 注入**：全程使用参数化查询（sqlx 编译期校验），原系统大量字符串拼接。
5. **权限**：显式权限码检查，原系统权限逻辑散落在各 ASP 页面。

## 数据迁移说明

原 SQL Server 7/2000 的 `cscedc_Data.MDF`（2.8MB）无法直接被 SQLite 读取，
且本机没有 SQL Server 实例（原包内 `AttachDB.exe` 只是调用本机已装的 SQL Server）。
已实现 `tools/migrate_mdf.py`，直接读取 MDF 字节做启发式数据恢复：

```bash
# 先看提取质量（不写库）
python tools/migrate_mdf.py --mdf "D:\新建文件夹\资源库\DataBase\cscedc_Data.MDF" --dry-run

# 实际导入（全量写入 resources 表，is_checked=0 待人工核对）
python tools/migrate_mdf.py --mdf "D:\新建文件夹\资源库\DataBase\cscedc_Data.MDF" --db data/edu.db
```

**已实测结果**：恢复 1687 条资源记录（网页 819、图片 766、视频 89、音频 5、动画 8），
去重后导入 SQLite，API 查询正常。

安全处理：
- 只读 MDF 文件，绝不执行其中任何字节；
- 只导出纯文本字段，**过滤所有脚本扩展名**（asp/php/jsp/exe/js 等）与路径穿越；
- 导入记录统一标记 `is_checked=0`，需人工核对后才能正式启用；
- 报告输出到 `tools/migration_report.json`。

> 注意：这是启发式恢复，不保证 100% 覆盖（尤其中文标题与用户表关联）。
> 如果需要精确迁移全部表，仍建议在有 SQL Server 的环境用 bcp 导出后映射。

## 原系统表名对照（供迁移参考）

| 新表 | 原表 |
|---|---|
| users | useraccount |
| groups | groupaccount |
| user_groups | user_grouprelation |
| permissions | function_permission |
| code_categories / code_items | code_detail / codetablecontrol |
| resources | res_parent / res_type / res_child |
| question_sets / questions | st_* / test_set |
| exam_scores | test_score / test_allscore |
| access_logs | Tongji 相关 |

## 电子阅览室（原 elib-rs）已完全并入

不再是两个进程。原 elib-rs 的 20 个路由、17 个 tera 模板与 4 个静态目录已作为
`src/elib.rs` 模块编译进主程序，整体挂在 `/elib` 命名空间；**只有一个 exe、一个 HTTPS
端口（3100）、一套 `edu_session` 签名 Cookie、一个 `edu.db`**。原 8080 明文端口与
`elibsess` 内存会话已移除。原 elib-rs 源码与旧发布包已归档到 `tools/backup/legacy/`
（含 `elib-rs-src/` 及 `.git`、旧 zip、`release/` 二进制与测试库），
原目录已清理；`elib-scan` 源码仍保留在
`C:\Users\dayinji\Documents\Trae-CN\temp_20261126_01\elib-scan`，作为离线登记工具继续维护。

### 数据契约

- `migrations/001_init.sql`：规范模型 12 张表；
- `migrations/002_elib_compat.sql`：`resource_book_meta`（ISBN/出版社/页数/定价/简介/扩展名/书架）、
  `placards`（公告）、`shelf` 书架代码表（17 个预置）、`图书` 资源类型与 3 个权限点；
- `migrations/003_drop_elib_compat.sql`：删除 002 中的 4 个兼容视图与 4 个 `INSTEAD OF` 触发器。
  `elib.rs` 的所有 SQL 直查 `resources` / `resource_book_meta` / `code_items` / `placards` / `users`，
  不存在第二套数据语义；
- `migrations/004_common_categories.sql`：初始化学科（15 项）、年级（12 项）、资源类型（补充 5 项），
  并给 `resource_book_meta` 增加 `elib_file` 字段用于书架副本同步；
- 账号统一到 `users` 表 + Argon2，管理员判定使用 `user.manage` 权限码。

### 启动顺序

```powershell
# 1. 创建管理员（自动完成 001+002+003+004 迁移）
.\seed_admin.exe admin "YourStrongPassword"

# 2. 启动唯一服务
$env:MEDIA_DIR  = "C:\elib\elibrary"   # 媒体浏览器 / OPDS / WebDAV 根目录
$env:ELIB_ROOT  = "C:\elib"            # 老界面资源根（含 elibrary/、images/、css/、download/tools/）
.\edu-resource-rs.exe                  # HTTPS 3100

# 3. 扫描物理书，直接写入 resources / resource_book_meta / code_items
.\elib-scan.exe "D:\老书库" "C:\path\to\edu.db" --elib-root "C:\elib\elibrary" --copy --schema edu
```

访问地址：`/` 统一前端，`/elib` 电子阅览室老界面，`/api/*`、`/opds`、`/webdav`。
一次登录的 Cookie 对全部命名空间有效。

`--schema edu` 下 `resources.file_path` 存相对 elibrary 根的路径，与 `MEDIA_DIR` 一致；
`sn` 为 `sha256(绝对路径 + 大小 + mtime)`，重复扫描靠 `INSERT OR IGNORE` 幂等跳过。
`elib-scan.exe` 是独立的离线批处理工具，不参与 Web 进程。

### 行为约束

- 媒体白名单覆盖 elib 全部 24 种老格式；`html`/`htm` 强制 `application/octet-stream` + `Content-Disposition: attachment` + `X-Content-Type-Options: nosniff` + `Content-Security-Policy: sandbox`，即使请求“打开”也只下载，绝不在站点同源上下文执行脚本；
- 老格式只提供下载，不进入浏览器预览分支；OPDS 与 WebDAV 可发现并获取；`/elib/elibrary/` 下 HTML 同样由全局中间件改写响应头；
- 老界面 17 个 tera 模板改为运行时从 `ELIB_ROOT/templates` 加载，`TEMPLATE_RELOAD_SECS`（默认 30 秒）控制热重载；修改 HTML 无需重编译或重启。目录缺失时自动回退编译期内嵌副本；
- 4 个静态目录由全局中间件统一鉴权（未登录 302 到 `/`），`/read/list` 做 canonicalize 越界防护，中文路径的 Location 头做百分号编码；
- 根路径用 `fallback_service` 兜底静态资源，`/elib/*` 等具体路由优先，避免命名空间冲突。

**关于单一故障域**：单进程意味着 Web 前端与老界面共享生命周期，进程崩溃会同时影响两者。本版本已消除主要痛点——界面模板与静态资源可热更新、无需重编译；进程级可用性建议由外部守护（Windows 服务自动重启或容器 restart policy）配合 `/api/health` 健康检查保障。

验证：`testdata/test_elib_compat.py`（003 迁移）、`testdata/test_integration.py`
（单进程、统一 Cookie、规范表直查、扫描、协议、越界与静态鉴权）、`testdata/test_protocols.py`
（HTTP/HTTPS 双模式）。
