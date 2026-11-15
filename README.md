# ArchiveBox（归档盒）

**基于 Tauri 2、Rust、React 19 与 SQLite FTS5 的 Windows 本地文件归档与全文检索工具，支持可选的 DeepSeek 辅助分类。**

ArchiveBox 将桌面拖放、文档解析、中文检索和分类管理整合到一个悬浮窗口中：React + TypeScript 负责交互，Rust 通过 Tauri IPC 执行文件操作，SQLite 保存元数据并建立正文索引。用户可使用自己的 DeepSeek API Key 获取分类建议，确认后再应用到本地文件。

![Tauri](https://img.shields.io/badge/Tauri-2-24C8DB?logo=tauri&logoColor=white)
![Rust](https://img.shields.io/badge/Rust-MSVC-000000?logo=rust&logoColor=white)
![React](https://img.shields.io/badge/React-19-61DAFB?logo=react&logoColor=black)
![TypeScript](https://img.shields.io/badge/TypeScript-5.9-3178C6?logo=typescript&logoColor=white)
![SQLite](https://img.shields.io/badge/SQLite-FTS5%20trigram-003B57?logo=sqlite&logoColor=white)
![Windows](https://img.shields.io/badge/Windows-11-0078D6?logo=windows&logoColor=white)
![License](https://img.shields.io/badge/License-MIT-2ea44f)
![Version](https://img.shields.io/badge/version-1.0.0-blue)

## 技术栈

| 技术层 | 主要技术 | 项目中的具体职责 |
|---|---|---|
| 桌面运行时 | **Tauri 2 · WebView2 · tauri-plugin-window-state** | 承载透明悬浮窗、系统托盘、拖放事件与窗口状态恢复，通过 IPC 连接前端和 Rust。 |
| 前端交互 | **React 19 · TypeScript 5.9 · Vite 7** | 归档面板、搜索结果、设置与分类确认流程；类型检查和生产资源构建。 |
| 系统后端 | **Rust · Serde · windows-sys** | Tauri 命令、结构化数据交换、文件操作与 Win32 API 集成。 |
| 本地数据与检索 | **SQLite · rusqlite · FTS5 trigram** | 保存归档元数据与操作状态；中文子串索引、短词回退检索及相关性排序。 |
| 文档解析 | **PDFium / pdfium-render · zip · roxmltree · encoding_rs** | 提取 PDF 文字层、DOCX ZIP/XML 正文和 TXT 文本；解析任务在独立子进程运行。 |
| 文件安全 | **SHA-256 / sha2 · Windows 文件身份 · Job Objects** | 副本完整性校验、撤销前身份检查，以及解析进程的资源限制。 |
| AI 分类接入 | **DeepSeek Chat API · WinHTTP · Windows Credential Manager** | 用户自带密钥、HTTPS 请求、取消与超时控制；模型建议校验后由用户确认应用。 |
| 测试与持续集成 | **Vitest 4 · cargo test · GitHub Actions** | 前端状态逻辑测试、Rust 自动化测试，以及 Windows runner 上的类型检查和前端构建。 |
| 打包交付 | **Tauri CLI · NSIS** | 构建 Windows 安装包，集成 PDFium 运行库与第三方许可证。 |

技术实现对应两条主要流程：

- **本地归档与检索**：拖放事件 → Rust 复制与校验 → SQLite 记录 → 子进程提取正文 → FTS5 检索 → React 展示结果。
- **辅助分类**：选择文件 → 确认发送字段 → WinHTTP 调用 DeepSeek → 校验分类建议 → 人工调整与确认 → Rust 执行分类。

## 界面展示

收件箱多选后一键发起分类，建议逐条可改；确认前会列出将发送的字段：

![收件箱多选与快速分类入口](docs/images/inbox-quick-classify.png)

发送前确认页：目标服务、文件数、候选分类、字段与费用提示，正文摘录需显式勾选：

![发送前确认](docs/images/classify-confirm.png)

真实 DeepSeek 返回的分类建议（2 份合成样本，975 毫秒）：

![分类建议](docs/images/ai-suggestions.png)

> 截图使用合成演示文档，不含真实个人文件。

## 解决什么问题

在资源管理器里归档一个文件通常要：打开窗口 → 找到目标目录 → 拖拽/复制 → 改名。文件多了之后，**忘记文件名就找不回来**。ArchiveBox 把这件事压缩成一次拖放，并在本地为 PDF/DOCX/TXT 建立正文索引，使「记得内容、忘了文件名」也能检索。

三个设计约束贯穿始终：

- **本地优先**：归档、提取、索引、检索全在本机；除用户确认的 AI 请求外不联网。
- **不锁定文件**：归档结果是用户指定根目录下的普通文件，卸载不删除。
- **永不静默覆盖/删除**：同名自动加序号，撤销前校验副本身份与内容。

## 核心能力

- **悬浮盒归档**：64×64 无边框置顶窗，拖入即复制到「待分类收件箱」；拖到展开面板的分类则直接归入该分类。
- **分类管理**：新建/重命名/删除空分类，二次分类保留稳定文件 ID 与原归档时间；撤销校验 SHA-256 与后续操作依赖。
- **本地全文检索**：PDF 文字层、DOCX、TXT；中文长词与子串可检索，文件名命中优先，可切换归档时间排序，摘要高亮。
- **索引可观测**：区分「等待/提取中」「仅文件名」「提取失败」，支持重建索引。
- **可选 DeepSeek 分类**：Key 存 Windows 凭据管理器；发送前确认字段；建议逐项校验（伪造/重复/缺失）、可改可跳过、失败项可重试。
- **离线可用**：AI 关闭时归档、索引、检索均不发起网络请求。

## 架构

```mermaid
flowchart LR
    U["Windows 桌面"] --> W["悬浮盒 / 归档面板<br/>React 19 + TypeScript"]
    W -->|Tauri IPC| R["Rust 后端"]
    R --> DB[("SQLite<br/>FTS5 trigram")]
    R --> FS["归档根目录<br/>普通文件 + 操作日志"]
    R --> EX["文档提取子进程<br/>PDFium / ZIP + XML / TXT<br/>Job Object 限额"]
    R --> CM["Windows 凭据管理器"]
    R -->|HTTPS · WinHTTP| AI["DeepSeek API<br/>（可选，需确认）"]
```

关键边界：

- **前端不碰磁盘**：所有文件操作由 Rust 封装，前端只传稳定的 file id，不拼接路径。
- **文件身份不依赖路径**：用卷序列号 + 文件索引作为 identity，改名/移动后仍能校验副本。
- **AI 只拿得到文本**：模型收到临时编号、文件名、分类名和可选摘录；不含路径、文件本体或完整索引。

## 工程难点

1. **中文全文检索**：SQLite FTS5 默认分词对中文不友好。改用 `tokenize='trigram'` 支持任意子串，再对 1–2 字短词回退到 `instr()` 扫描，并按「文件名命中 > bm25 > 归档时间」排序。一万份文档实测 **232–242 ms**。
2. **安全归档**：复制到同目录临时文件 → 边写边算 SHA-256 → 复读校验 → `rename` 原子发布；任何一步失败都清理临时文件。进程被杀后启动对账，已落盘未提交的记录自动补提交。
3. **解析隔离**：PDFium 是原生库，畸形 PDF 可能崩溃。提取在独立子进程运行，父进程用 **Job Object** 限制 384 MB 内存、15 秒超时，超时即终止，UI 与索引队列不受影响。
4. **文件身份与对账**：以卷序列号 + 文件索引识别副本身份，配合 `operations` 状态机（preparing → copying → ready → published → committed）实现崩溃恢复；外部改名/替换会被识别为失效记录而不是静默返回旧数据。
5. **Windows 凭据与网络**：API Key 写入 Credential Manager，界面只回显掩码；HTTP 层用 WinHTTP + 看门狗线程，超时或用户取消时关闭请求句柄实现真正中断，而不是放弃等待。
6. **UI 与 DPI**：无边框透明窗 + 拖放命中测试需要把物理像素坐标换算成逻辑坐标；展开/收起时按工作区钳制窗口位置，避免移出屏幕。

## 实测数据

以下为项目验证记录中的结果，耗时与包体积对应当时的环境和样本，不代表所有设备表现。自动化测试已于 2026-11-15 在 Windows CI 复验。

| 项目 | 结果 |
|---|---|
| Rust 自动化测试 | `cargo test` 30 通过 / 0 失败 / 4 项按条件跳过 |
| 前端状态测试 | Vitest 9 项通过，覆盖搜索提示、分类选择和失败重试 |
| Windows CI | 前端测试、类型检查、前端构建与 Rust 测试均通过：[运行记录](https://github.com/Kami929/archivebox-desktop/actions/runs/43702659311) |
| 一万份文档检索 | 中文查询 232–242 ms，稀有词 4 ms，首批最多 200 条 |
| 真实 DeepSeek 联调 | 连接测试 936 ms；2 份样本分类 975 ms，采纳 2/2 |
| 安装包 | NSIS 6.45 MiB，静默安装/卸载通过；卸载保留归档文件与本地数据库 |
| 类型检查 | `tsc --noEmit` 通过 |

## 项目结构

```text
.
├─ archivebox/
│  ├─ src/                        # React 面板：归档、搜索、设置、快速分类
│  │  ├─ main.tsx                 # 视图切换、拖放、托盘事件
│  │  ├─ FolderManager.tsx        # 分类与文件列表
│  │  ├─ SearchPanel.tsx          # 检索、排序、索引状态
│  │  ├─ QuickClassify.tsx        # 发送确认 → 建议 → 应用
│  │  └─ AiSettings.tsx           # 开关、模型、密钥、连接测试
│  ├─ src-tauri/src/
│  │  ├─ archive.rs               # 复制/校验/原子发布、恢复状态机
│  │  ├─ archive/manage.rs        # 分类 CRUD、移动、撤销
│  │  ├─ archive/search.rs        # FTS5 索引、检索、后台索引线程
│  │  ├─ ai/                      # 配置、凭据、校验、WinHTTP 客户端
│  │  ├─ extract.rs               # 子进程文本提取
│  │  └─ safe_file.rs             # 路径安全、句柄、原子写入
│  ├─ native/                     # PDFium 运行库与许可证
│  └─ tests/fixtures/             # 中文样本、扫描件、损坏文件
├─ docs/                          # 各阶段验证记录与截图
└─ ARCHIVEBOX_SPEC.md             # 需求基线
```

## 本地运行

需要 Windows 11 x64、Node.js 24、Rust MSVC、Visual Studio C++ Build Tools、Windows SDK、WebView2。

```powershell
cd archivebox
npm ci
npm run test:frontend   # 搜索提示、分类选择和失败重试的状态逻辑测试
npm run build           # TypeScript 检查 + 前端生产构建
npm test                # cargo test
npm run tauri dev       # 开发运行
npm run tauri build     # 发布构建 + NSIS 安装包
```

发布页提供安装包与 `SHA256SUMS.txt`：[Releases](../../releases)。

自动化检查配置见 [Windows CI](.github/workflows/ci.yml)，覆盖前端状态测试、类型检查、前端构建和 Rust 默认测试。桌面交互及被忽略的验收测试需要单独执行；本地配置验证记录见 [优化记录](docs/优化记录.md)。

## 隐私与安全

- 归档、提取、索引、检索全部本机完成；AI 关闭时不联网。
- 启用 AI 后只发送文件名、候选分类名和用户勾选的摘录（每份 ≤1000 字），不发送文件本体、绝对路径或完整索引。
- API Key 保存在 Windows 凭据管理器，不进入 SQLite、日志或导出包；界面只显示 `sk-••••xxxx`。
- 模型输出按不可信数据处理：分类标识逐项校验，伪造或已删除的分类会被拒绝，无法判断时回退为「待人工判断」。
- 归档目录防路径穿越、拒绝重解析点；同名不覆盖。

## 边界与路线图

已记录但未完成的验证：多显示器、125% 以外的 DPI、真实断电、断网实测、长时间资源占用、多人用户测试。

后续方向：

1. 归档根目录迁移向导（当前固定，避免旧文件「消失」）；
2. 元数据备份/恢复（数据库丢失后归档时间无法恢复）；
3. 索引队列的并发度与进度可视化；
4. 可选的批量分类与规则记忆。

## 许可证

[MIT](LICENSE)。第三方组件保留各自许可证，见 `archivebox/native/licenses/`。
