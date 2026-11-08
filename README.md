# ArchiveBox（归档盒）

Windows 11 桌面悬浮归档盒：把文件拖到桌面上的小盒子里就完成归档，之后可以按文件名和正文检索；分类可以随时调整，归档时间独立于文件系统时间。所有归档内容都是普通本地文件，卸载不会删除。

内置可选的 DeepSeek 快速分类：用你自己的 API Key 为收件箱文件生成分类建议，发送前必须确认，建议可逐条修改或跳过。

![快速分类建议](docs/images/ai-suggestions.png)

## 功能

- **悬浮盒归档**：把普通文件拖到悬浮盒即复制进「待分类收件箱」，源文件保留；拖到展开面板的某个分类则直接归入该分类。
- **分类管理**：新建、重命名、删除空分类；二次分类保留稳定文件 ID 和原归档时间；撤销会校验副本身份与内容。
- **本地全文检索**：PDF 文字层、DOCX、TXT；SQLite FTS5 trigram 索引，支持中文长词与子串；文件名命中优先，可切换归档时间排序，命中处高亮。
- **索引状态**：区分「等待/提取中」「仅文件名」「提取失败」，可手动重建索引。
- **可选 DeepSeek 分类**：默认关闭；Key 存 Windows 凭据管理器、界面只显示掩码；发送前列出目标服务、文件数、候选分类与字段，正文摘录每份最多 1000 字且需显式勾选；建议逐项校验，可改、可跳过，失败项可重试。
- **本地优先**：除你明确确认的 AI 请求外，归档、索引和检索都不联网。

## 下载

发布页提供安装包与校验清单：[Releases](../../releases)。

- `ArchiveBox_1.0.0_x64-setup.exe`：当前用户 NSIS 安装包
- `ArchiveBox-1.0.0-source.zip`：源码包
- `SHA256SUMS.txt`：校验值

卸载只删除安装目录，归档根目录中的文件与 `%LOCALAPPDATA%` 下的数据库都会保留。

## 开发

需要 Windows 11 x64、Node.js 24、Rust MSVC、Visual Studio C++ Build Tools、Windows SDK 和 WebView2。

```powershell
cd archivebox
npm ci
npm test                      # cargo test
npm run tauri dev             # 开发运行
npm run tauri build           # 发布构建 + NSIS 安装包
```

`archivebox/native` 内的 PDFium 运行库与许可证随安装包分发。

## 文档

- [ARCHIVEBOX_SPEC.md](ARCHIVEBOX_SPEC.md)：需求基线
- [docs/](docs)：各阶段验证记录（0、1、2、3、4、4A、5）

## 隐私

归档、文本提取与检索全部在本机完成。启用 AI 分类后，只有你确认发送的文件名、候选分类名和可选摘录会发往 `api.deepseek.com`；不发送文件本体、绝对路径或完整索引。API Key 由 Windows 凭据管理器保存，不写入数据库、日志或导出包。

## 许可证

[MIT](LICENSE)。第三方组件保留各自许可证，见 `archivebox/native/licenses/`。
