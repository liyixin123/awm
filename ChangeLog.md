# AWM 变更日志

## [Unreleased]

## [0.4.0] - 2026-12-25

- feat(workspace): 新增工作区初始化、任务留痕命令与GUI新建工作区入口 (5dd2225)
- docs(release): 约定发版时同步推送 tag 到远端 (19b983f)
- chore(ci): 暂时移除 macos-latest 校验仅保留 windows-latest (f93e1cc)
- fix(workflows): 放行 macOS 系统根软链避免自定义目标路径误拦 (bc6cc08)

## [0.3.2] - 2026-12-23

### 清理与性能

- 重构桌面端 Cleanup Plan 为可拖拽双栏 Master-Detail 清理工作台，左右栏全量 `uniform_list` 虚拟化渲染并按目录层级聚合，彻底解决数千候选文件下的内存暴涨与界面卡顿 (#26)
- 支持左栏按体积/日期/文件数排序、关键词筛选与顶部安全等级汇总卡片点击过滤，支持目录与分组三态勾选、按组汇总确认弹窗、实时执行进度条及 `Open Task` / `Open Directory` 快捷跳转 (#26)
- 核心层新增实时安全复验的整目录归并、批量回收站执行（失败自动降级逐项）与零候选分配的轻量任务可回收字节汇总，关闭 Cleanup Plan 即刻释放重数据并保留会话偏好 (#26)

### Git 提交

- fix(cleanup): 重构清理计划双栏目录树虚拟化与批量归并清理 (7370cec)

## [0.3.1] - 2026-12-21

### 工作流与桌面端

- 优化桌面端 Workflows 面板：移除低频模板实例化表单（CLI `awm workflows init` 保持不变），改为 `workflow.md` 正文渲染预览、目录快捷打开与关联标签任务跳转

### 工程化与质量

- 修复 Unix 清理计划测试路径排序断言，新增 CLI `--help` 契约防漂移测试，并将打包脚本单测纳入 `just verify` 与可选 `pre-commit` 钩子
- 新增锁定版本 GPUI 踩坑速查（`docs/agents/gpui-notes.md`）并精简 `AGENTS.md` 为按需指针

### Git 提交

- chore(dev): 修复 Unix 清理测试断言并补齐 GPUI 速查与验证防漂移 (529fc13)
- feat(gui): Workflows 面板改为文档预览与关联任务跳转 (fcb3847)

## [0.3.0] - 2026-12-21

### 任务与检索

- 支持跨任务全文搜索 Trace README 正文，CLI `list --query` 与桌面端搜索共用匹配逻辑 (#21)
- 桌面端任务详情页支持无损编辑 README 正文，逐字节保留 frontmatter、BOM 与行尾 (#20)

### 清理与安全

- CLI 执行清理改为确认后移入系统回收站，含白名单与 symlink/junction 防护 (#17)
- 桌面端新增清理计划总览，展示全局与任务级候选、大小与安全等级（只读）(#18)
- 桌面端支持勾选清理项并确认执行，完成后刷新总览、列表与统计 (#19)

### 工作流与工作区

- 支持工作流模板发现、占位符扫描与防覆盖实例化，新增 CLI `workflows list/init` 与桌面端模板视图 (#22)
- 支持多工作区管理与快速切换，新增 CLI `workspace list/add/use/remove` 与桌面端切换器 (#24)
- Workspace 对话框支持 Enter 直接保存 (#25)

### Agent 集成

- 新增 Agent 工具说明与 CLI 文档同步约定，配套 agent-workspace 侧 `awm-cli` Skill (#23)

### Git 提交

- docs(agents): 新增 CLI 工具说明同步约定并完善帮助文档 (b2ae0ad)
- feat(workspace): 支持多工作区管理与 CLI/GUI 快速切换 (ca96cc5)
- feat(workflows): 支持工作流模板发现与实例化管理 (49c48e9)
- feat(gui): 支持在任务详情页无损编辑 README 正文 (ceca23f)
- feat(gui): 支持在清理计划总览勾选并确认移入回收站 (dc743bf)
- feat(gui): 新增桌面端只读清理计划总览视图 (2a94945)
- feat(cleanup): 支持 CLI 显式确认执行安全清理并移入回收站 (216182a)
- feat(core): 支持跨任务搜索 Trace README 正文 (52e9042)
- feat(gui): 支持在 Workspace 对话框按 Enter 保存并重载 (87062c0)
- docs(release): 沉淀正式发版与爱数分发流程 (fc14e48)

## [0.2.4] - 2026-12-18

- feat(gui): 通知条展示状态流转 (d30db68)
- fix(gui): 状态更新通知条支持自动消失与手动关闭 (aa401df)

## [0.2.3] - 2026-12-11

- docs: 更新演进路线，状态更新移入已完成 (20d1e9e)
- fix: 拒绝无法安全写回的状态元数据 (a6b5cb1)
- feat: 支持在桌面端和 CLI 更新任务状态 (3a45337)
- docs: 说明桌面端和 CLI 的任务状态更新 (#15) (aaf31ad)
- fix(release): 校验 Windows 打包程序的 PE 子系统 (5f42029)

## [0.2.2] - 2026-12-03

- fix(gui): 隐藏 Windows 桌面端启动时的控制台 (6bbbc15)

## [0.2.1] - 2026-12-01

### 任务管理

- 统一从 `tasks/YYYY-MM-DD/<任务名>/README.md` 的 Frontmatter 读取任务及状态。旧版独立工作流记录停止扫描。
- 继续识别任务目录中的历史 `input/`、`output/` 和 `runs/*/scratch/` 文件。

### CLI 和桌面端兼容性

- CLI 移除 `--source` 参数以及 JSON 输出中的 `by_source` 字段。使用这些接口的脚本需同步调整。
- 桌面端移除任务来源筛选和 Trace 徽章。
