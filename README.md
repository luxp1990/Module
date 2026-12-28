# Module — 轻量级桌面任务管理器 / Lightweight Desktop Task Manager

[中文说明](#中文说明) | [English](#english)

---

<a id="中文说明"></a>

> 如果你也在做项目或个人计划管理时，被 **Project** 和 **Today（To Do）** 糟糕的交互逼疯，不妨试试 **Module**。

### 💡 为什么要写这个软件？

在自己管项目、拆计划的时候，市面上的工具用起来总觉得哪里不对劲：

- **用 Project？** 太重、太笨、学习成本高，改个任务层级和排期像在填报大型工程报表，平时随手拆个需求、调个顺序根本懒得打开。
- **用 Today / 传统待办？** 扁平得像一张购物清单——任务一多就全糊在一起，既看不出谁是谁的子任务，也一眼扫不到全局的 DDL，想整理一下优先级和归属得来回切视图、点无数次详情。

于是干脆自己做了 **Module** —— 只保留真正顺手的交互：

- **主视窗直接看清一切**：每个任务的**子母层级结构**和 **DDL（截止日期）** 一目了然，想调整顺序或改变上下级归属，**直接拖拽**就行。
- **桌面悬浮组件常驻盯梢**：一键呼出置顶小组件挂在桌面上，随时盯着待办事项，顺手记任务、记便签，不打断当前工作流。
- **AI 辅助复盘与拆解（API 自备）**：支持填写自己的 **OpenAI / DeepSeek / Gemini / Claude / 本地 Ollama** 等接口，一键生成**周报总结**、从**便签提取待办任务**或**拆解子任务**，并支持**自定义编辑 Prompt**。

基于 **Tauri 2.0 + Rust / System WebView2** 构建，冷启动秒开、低内存占用，支持**简体中文 / English**（默认跟随系统），同时原生集成 **Model Context Protocol (MCP)** 服务（`module.exe --mcp` 零 Node.js 依赖）。

> 🤖 **懒得动手装？让你的 AI Agent 来。**
> 把 [安装 Prompt](#agent-install) 复制给你的 Agent（Claude / Cursor / Antigravity 等），它会先问你选安装版还是绿色版，然后自动下载、安装，并把 MCP 一起连好——你只需要点几下确认。

![Module 主界面](docs/media/hero.png)

### 🎬 眼见为实

**🖱️ 拖动排期** — 在层级视图里直接拖拽：调整顺序、改变上下级归属；开启「自动规划」后，母任务工期还会跟随子任务自动修正。

![拖拽调整任务顺序与层级](docs/media/drag.gif)

**📊 甘特图** — 50%~200% 多档缩放、日/周/月/季标尺、冻结任务名列，悬停看详情，还能导出 Excel / CSV / PNG / SVG。

![甘特图缩放与悬停](docs/media/gantt.gif)

**🎯 按一级项目聚焦排期** — 顶部选定一个一级项目后，层级视图只显示该项目的子任务，切到甘特图也只看这个项目的排期，多项目并行时一眼聚焦。

![按一级项目过滤层级视图与甘特图](docs/media/scope.gif)

**✨ AI 转换** — 一段会议记录便签，AI 自动识别行动项、优先级与日期，预览确认后一键批量变成任务。

![AI 从便签提取任务](docs/media/ai.gif)

**📌 桌面组件** — 置顶悬浮小窗常驻桌面，即将到期一目了然，底部快速记一笔，任务立刻进列表。

![桌面组件快速添加任务](docs/media/widget.gif)

---

### 📦 下载与使用

前往 [Releases 页面](https://github.com/luxp1990/Module/releases/latest) 下载最新版：

| 版本类型 | 文件名 | 说明 |
| :--- | :--- | :--- |
| **安装版 (NSIS)** | `Module.Setup.<版本号>.exe` | 标准 Windows 安装向导，支持桌面快捷方式与托盘常驻 |
| **绿色便携版 (ZIP)** | `Module-<版本号>-win.zip` | 解压即用，内含独立 `module.exe` |

---

<a id="agent-install"></a>

### 🤖 让 AI Agent 帮你安装

不想自己动手？把下面这段 Prompt 复制给你的 AI Agent，它会替你完成下载、安装和 MCP 配置（过程中会先问你选哪个版本）：

```text
请帮我安装 Module 任务管理器（GitHub: luxp1990/Module），并接入你的 MCP 配置。

第 1 步：先问我选哪个版本，不要替我决定：
  - 安装版：标准安装向导，有开始菜单/桌面快捷方式，适合长期使用；
  - 绿色版：zip 解压即用，不写注册表，适合先试用或放 U 盘。
等我选完再继续。

第 2 步：到 https://github.com/luxp1990/Module/releases/latest 下载最新版对应文件：
  - 安装版下载 Module.Setup.<版本号>.exe
  - 绿色版下载 Module-<版本号>-win.zip

第 3 步：安装：
  - 安装版：运行 exe 按向导完成；若 Windows SmartScreen 拦截（该程序暂无代码签名），点「更多信息 → 仍要运行」，但先把这件事告诉我、等我确认。
  - 绿色版：解压到我指定的文件夹，记住 module.exe 的完整路径。

第 4 步：链接 MCP。把下面配置加到你的 MCP 服务器配置里（路径换成上一步 module.exe 的实际路径；安装版默认装在 %LOCALAPPDATA% 下的 Module 目录，可搜索 module.exe 确认）：
{
  "mcpServers": {
    "module-taskmanager": {
      "command": "<module.exe 的完整路径>",
      "args": ["--mcp"]
    }
  }
}
加完告诉我需要重启客户端生效；重启后用 get_tasks 工具验证能读到任务列表，读不到就把报错发我。

注意：绿色版便携运行需要系统有 WebView2 运行时（Windows 11 自带；安装版会自动装）。整个过程不要删除我的任何文件，路径不确定时先问我。
```

<details>
<summary>📋 English version of the prompt</summary>

```text
Please install the Module task manager (GitHub: luxp1990/Module) for me and add it to your MCP configuration.

Step 1: Ask me which build I want first — do not decide for me:
  - Installer: standard Windows setup wizard with Start Menu / desktop shortcuts, best for long-term use;
  - Portable: a zip you just unzip and run, no registry changes, best for a quick try or a USB drive.
Wait for my answer before continuing.

Step 2: Go to https://github.com/luxp1990/Module/releases/latest and download the matching file from the latest release:
  - Installer: Module.Setup.<version>.exe
  - Portable: Module-<version>-win.zip

Step 3: Install:
  - Installer: run the exe and finish the wizard. If Windows SmartScreen blocks it (the app is not code-signed yet), click "More info → Run anyway" — but tell me first and wait for my confirmation.
  - Portable: unzip it to a folder I choose, and remember the full path of module.exe.

Step 4: Connect MCP. Add this to your MCP server configuration (replace the path with the actual module.exe path from Step 3; the installer puts it under %LOCALAPPDATA%\Module by default — search for module.exe to confirm):
{
  "mcpServers": {
    "module-taskmanager": {
      "command": "<full path to module.exe>",
      "args": ["--mcp"]
    }
  }
}
Tell me I need to restart the client for it to take effect. After restarting, verify with the get_tasks tool that you can read my task list; if it fails, show me the error.

Note: the portable build needs the WebView2 runtime (built into Windows 11; the installer installs it automatically). Do not delete any of my files during this process, and ask me whenever a path is uncertain.
```

</details>

---

### ✨ 核心特性

- **🤖 AI 助手（API 自备）**：
  - **多服务商接入与本地安全存储**：支持 OpenAI、DeepSeek、Gemini、Anthropic Claude、硅基流动、通义千问、Kimi、智谱 GLM、Ollama 本地模型及自定义 OpenAI 兼容接口；支持在线拉取模型列表；API Key 通过 Windows DPAPI 加密存储在本地，不随数据备份导出。
  - **AI 周报总结**：根据每周完成记录与备注一键生成周报总结，支持 Markdown 预览/编辑、纯文本复制，以及安全追加/替换到周报备注。
  - **AI 便签提取待办**：从备忘录中自动识别行动项、优先级与相对日期，预览确认归属项目后批量创建任务并关联来源便签。
  - **AI 任务拆解**：根据任务名称、描述与必填数量上限生成子任务建议（无拆解意义时不强行拆解）。
  - **自定义 Prompt**：设置页提供默认折叠的高级 Prompt 编辑区，支持微调三个场景的提示词与一键恢复默认（后端自动锁定 JSON 输出结构，防止误改破坏解析）。
- **🌐 中英文双语界面**：默认跟随系统语言（非中文环境自动切换英文），也可在设置中手动指定简体中文或 English，支持全窗口与系统托盘即时热切换。
- **🌳 5 级子母任务结构**：支持 `主任务 → 子任务 → 孙任务 → 曾孙 → 玄孙` 严密层级，主视窗直接展示层级与 DDL，支持拖拽调整顺序与上下级缩进。
- **📌 桌面悬浮组件 (`Widget`)**：无边框置顶小组件，常驻桌面盯梢近期与逾期任务，支持快速添加任务、记录便签以及深/浅色主题联动。
- **📊 交互式甘特图**：支持 50%~200% 多档缩放、冻结左侧任务名列、日/周/月/季时间标尺、悬停查看任务详情、Excel/CSV/PNG/SVG 导出。
- **⚡ 智能排期 (`autoPlan`)**：开启「跟随排期」后，子任务起止时间变更会自动向上同步修正母任务工期边界。
- **📰 自动工作周报**：按 ISO 周自动汇总完成事项与每日趋势，支持补充周报备注并导出汇报。
- **⌨️ 键盘大纲流**：支持 `↑`/`↓` 选中、`Enter` 编辑、`Space` 完成、`/` 搜索、`n` 底栏快速新建、`Ctrl+Z` 多步撤回。
- **🔌 原生 MCP 服务**：支持 `module.exe --mcp`（或 `npm run mcp`）接入 Claude Desktop / Cursor / Antigravity 等 AI 客户端。

---

### 🛠️ 从源码构建与测试

```bash
# 安装依赖
npm install

# 开发模式启动 Tauri
npm run tauri:dev

# 编译 Release .exe 与 NSIS 安装包
npm run tauri:build

# 打包安装版与绿色 zip 到 dist/
node scripts/package-dist.js

# 运行全量审计测试（JS 回归/兼容 + UI 启动 + Rust 单元测试）
npm run test:audit
```

---

### 🤖 MCP 接入配置示例

```json
{
  "mcpServers": {
    "module-taskmanager": {
      "command": "C:\\Path\\To\\module.exe",
      "args": ["--mcp"]
    }
  }
}
```

---

### 📄 许可证

本项目基于 [MIT License](LICENSE) 开源，可自由使用、修改与分发。

---

<a id="english"></a>

## Module — Lightweight Desktop Task Manager (English)

> Tired of **Microsoft Project** being too heavy and **To Do** being too flat? **Module** keeps only the interactions that actually feel good in daily project planning.

### 💡 Why Module?

- **Hierarchy & Deadlines at a Glance**: View multi-level parent/child tasks (up to 5 levels) and deadlines in one clean outline. Drag and drop to reorder or re-indent tasks effortlessly.
- **Always-on-Top Desktop Widget**: Summon a borderless desktop sticky widget to track upcoming/overdue tasks, jot down quick notes, and add tasks without breaking your flow.
- **AI-Powered Weekly Reports & Note-to-Task Extraction (BYO API)**: Connect your own **OpenAI, DeepSeek, Gemini, Claude, Ollama**, or any OpenAI-compatible API to generate **weekly report summaries**, **extract tasks from notes**, and **break down tasks**—with **customizable Prompts** in Settings.

Built with **Tauri 2.0 + Rust / System WebView2** for instant cold starts and low memory usage, featuring **English / 简体中文** localization (auto-detecting system locale by default) and a built-in **Model Context Protocol (MCP)** server (`module.exe --mcp`, zero Node.js dependency).

---

> 🤖 **Don't feel like installing it yourself? Let your AI agent do it.**
> Copy the [install prompt](#agent-install) to your agent (Claude / Cursor / Antigravity, …). It will ask you to pick the installer or the portable build first, then download, install, and wire up MCP for you.

![Module main window](docs/media/hero.png)

### 🎬 See it in action

**Drag to reschedule** — reorder tasks and change their nesting right in the outline; with autoPlan on, parent date ranges follow their children automatically.

![Drag to reorder and re-nest tasks](docs/media/drag.gif)

**Gantt chart** — 50%–200% zoom, day/week/month/quarter scales, a frozen task-name column, hover details, and Excel / CSV / PNG / SVG export.

![Gantt chart zoom and hover](docs/media/gantt.gif)

**🎯 Focus by top-level project** — pick a level-1 project in the header and the outline shows only its subtree; the Gantt chart follows, charting just that project's schedule.

![Filtering outline and Gantt by top-level project](docs/media/scope.gif)

**AI conversion** — turn a meeting-note memo into real tasks: the AI picks out action items, priorities, and dates; you review and batch-create them in one click.

![AI extracting tasks from a note](docs/media/ai.gif)

**Desktop widget** — an always-on-top mini window for what's due soon, with a quick-add box at the bottom.

![Desktop widget quick add](docs/media/widget.gif)

### ✨ Key Features

- **🤖 AI Assistant (Bring Your Own API)**:
  - **Multi-Provider & Secure Local Storage**: Supports OpenAI, DeepSeek, Google Gemini, Anthropic Claude, SiliconFlow, Qwen, Moonshot (Kimi), Zhipu GLM, local Ollama, and custom OpenAI-compatible endpoints, with live model fetching. API keys are encrypted locally via Windows DPAPI and excluded from data exports.
  - **AI Weekly Report Summary**: Summarize completed tasks and notes into a structured weekly report with Markdown preview/edit, plain-text copy, and safe append/replace options.
  - **AI Notes-to-Tasks**: Extract actionable tasks (including priority and relative dates) from notes, review/assign a target project, and batch-create them with source note tracking.
  - **AI Task Breakdown**: Decompose tasks into subtasks using task title, description, and a required max-task limit.
  - **Customizable Prompts**: Collapsible advanced prompt editor in Settings for all three AI workflows (with one-click Reset to Default and backend-locked JSON output schemas).
- **🌐 Bilingual UI (`en-US` / `zh-CN`)**: Follows your OS language by default (non-Chinese systems default to English) or can be manually overridden in Settings with live cross-window and tray sync.
- **🌳 5-Level Task Hierarchy & `autoPlan`**: Drag-and-drop reordering and indentation, plus optional `autoPlan` to automatically roll up child date bounds to parent tasks.
- **📊 Interactive Gantt Chart**: Frozen left task-name column, 50%–200% zoom, day/week/month/quarter scales, hover task details, and Excel/CSV/PNG/SVG export.
- **📰 Automatic Weekly Reports & Notes**: ISO-week progress tracking, daily completion charts, pinned color-coded notes, and multi-step Undo (`Ctrl+Z`).
- **🔌 Native MCP Server**: Run `module.exe --mcp` to connect Claude Desktop, Cursor, or Antigravity directly to your tasks and notes.

---

### 📦 Download

Get the latest build from the [Releases page](https://github.com/luxp1990/Module/releases/latest):

| Build | File | Notes |
| :--- | :--- | :--- |
| **Installer (NSIS)** | `Module.Setup.<version>.exe` | Standard Windows setup wizard with desktop shortcut and tray support |
| **Portable (ZIP)** | `Module-<version>-win.zip` | Unzip and run; includes a standalone `module.exe` |

The portable build needs the WebView2 runtime (built into Windows 11; the installer installs it automatically). Release binaries are not code-signed yet. If SmartScreen appears, confirm the file came from this repository's Releases page.

---

### 🛠️ Build from Source and Test

```bash
# Install dependencies
npm install

# Start Tauri in development mode
npm run tauri:dev

# Build the Release .exe and NSIS installer
npm run tauri:build

# Package the installer and portable zip into dist/
node scripts/package-dist.js

# Run the full audit suite (JS regression/compat + UI launch + Rust unit tests)
npm run test:audit
```

CI runs the headless checks in `.github/workflows/task-regression.yml` (`tests/audit-regression.cjs`, `tests/audit-compat.cjs`, and `cargo test --lib`). UI tests that open real windows run locally.

---

### 🤖 MCP Setup Example

```json
{
  "mcpServers": {
    "module-taskmanager": {
      "command": "C:\\Path\\To\\module.exe",
      "args": ["--mcp"]
    }
  }
}
```

The recommended setup uses the native server shipped with the app (`module.exe --mcp`, no Node.js required). A separate Node.js implementation lives in `mcp-server/` (`npm run mcp`) for development and debugging. See [mcp-server/README.md](mcp-server/README.md) for details.

---

### 📄 License

Released under the [MIT License](LICENSE). You may use, modify, and distribute this project freely.
