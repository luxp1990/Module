# Module 任务管理器 — MCP (Model Context Protocol) 服务

> 本目录是 **Node.js 版** MCP 服务，遵循 Anthropic 标准 **Model Context Protocol (MCP)**，通过 `stdio` 传输 JSON-RPC 2.0。随应用发布的推荐入口是原生服务 `module.exe --mcp`（Rust 实现，无需 Node.js）。

---

## 🌟 核心特色：混合双模设计 (Hybrid Online/Offline)

发布版 Module 是 **Tauri 2** 构建的 `module.exe`。`src-tauri/` 里没有命名管道服务端；管道只存在于 Electron 开发态主进程。因此：

1. **推荐：原生 MCP（Tauri 发布版）**  
   使用 `module.exe --mcp`。AI 客户端直接拉起应用自带的 stdio 服务，读写同一份本地任务数据。

2. **在线模式（仅 Electron 开发态）**  
   当你通过 `npm start` 运行 Electron 版时，本目录的 Node MCP 会通过本地命名管道  
   `\\.\pipe\module-taskmanager-ipc-<用户名>`  
   与主进程通信。任务变更会推送到主窗口与桌面组件。

3. **离线模式（Node MCP 的默认路径，也是对着 Tauri 发布版运行时的实际路径）**  
   管道不可达时，Node MCP 直接读写 `tasks-data.json`。写入前会做内容哈希校验；磁盘内容与加载时不一致则中止，避免覆盖其他进程的修改。  
   Tauri 版 Module 大约每 2 秒读取一次磁盘变更，因此通过本 Node 服务做的修改会在下一次同步时出现在界面上。

> 想要真正的实时联动，请使用随应用发布的 `module.exe --mcp`。

两套实现的工具清单并不完全相同。Node 侧以 [`tools.js`](tools.js) 为准，Rust 侧以 [`src-tauri/src/mcp.rs`](../src-tauri/src/mcp.rs) 为准。

---

## 🚀 客户端配置指南

把下面路径换成你本机的实际路径。

### 推荐：原生 `module.exe --mcp`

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

### 开发调试：Node.js `mcp-server/server.js`

#### 1. Claude Desktop 配置

打开 Claude Desktop 配置文件：
* Windows: `%APPDATA%\Claude\claude_desktop_config.json`
* macOS: `~/Library/Application Support/Claude/claude_desktop_config.json`

在 `mcpServers` 节点中加入：

```json
{
  "mcpServers": {
    "module-taskmanager": {
      "command": "node",
      "args": [
        "<仓库路径>/mcp-server/server.js"
      ]
    }
  }
}
```

#### 2. Cursor / VS Code 配置

在项目根目录或全局设置中添加 MCP Server 配置：

```json
{
  "mcpServers": {
    "module-taskmanager": {
      "command": "node",
      "args": ["<仓库路径>/mcp-server/server.js"]
    }
  }
}
```

#### 3. Antigravity 配置

在 Antigravity 的 MCP 设置中添加命令：
* **Server Name**: `module-taskmanager`
* **Command**: `node`
* **Arguments**: `["<仓库路径>/mcp-server/server.js"]`

---

## 🛠️ 提供的 MCP Tools 清单

下表描述的是本目录 Node 实现（`tools.js`）。原生 `module.exe --mcp` 提供同名工具，但部分参数不同，例如 Node 的 `get_tasks` / `get_task_tree` 支持 `scopeId`。

| 工具名称 | 功能描述 | 核心参数示例 |
|---|---|---|
| `get_tasks` | 查询任务列表，支持状态/优先级/关键词/作用域过滤 | `status: "active"`, `priority: "p0"`, `keyword: "汇报"` |
| `get_task_tree` | 获取树形嵌套任务结构，直观呈现父子、孙子任务层级 | `activeOnly: true`, `scopeId: "..."` |
| `create_task` | 创建单个主任务或子任务（自动触发 autoPlan 向上计算工期） | `content: "设计方案评审"`, `deadline: "2026-11-05"`, `priority: "p0"` |
| `batch_create_tasks` | 批量创建任务，适合将大目标一次性拆解为多个子步骤 | `tasks: [{ content: "步骤1" }, { content: "步骤2" }]` |
| `update_task` | 更新任务的内容、起止工期、优先级或备注 | `id: "..."`, `content: "新标题"`, `priority: "p1"` |
| `complete_task` | 标记任务完成或取消完成重新激活 | `id: "..."`, `completed: true` |
| `delete_task` | 删除指定任务（自动级联删除子孙节点） | `id: "..."` |
| `get_deadline_buckets` | 获取截止时间分桶看板（逾期 overdue、今日 today、明日 tomorrow） | 无 |
| `get_gantt_data` | 获取甘特图时间轴排期数据 | 无 |
| `get_weekly_report` | 获取或生成指定周（如 `2026-W45`）的工作周报与时间足迹 | `weekId: "2026-W45"` |
| `manage_notes` | 随手记便签管理（支持 list / create / update / delete） | `action: "create"`, `content: "会议临时要点"` |

---

## 💻 命令行快速调试

在终端中可直接执行：

```bash
npm run mcp        # 启动 Node stdio MCP 监听服务
node tests/_test_mcp_service.js  # 执行 MCP 端到端回归测试
```
