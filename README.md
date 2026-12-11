# PecoDesk

> 一个 400 KB 的 Windows 桌面层：桌面只留一条侧栏、一张待办、一张随笔。
> 图标全部收进抽屉，工作从"挑图标"变成"看一眼今天要做什么"。

![PecoDesk](docs/screenshot.png)

桌面不是文件夹，是工作状态。PecoDesk 把 Windows 桌面重画成四块内容，全部常驻、全部可交互，却几乎不占用你的注意力。

## 它是什么

- **左侧窄栏**：你每天真正常用的 6 个程序，单击切到已打开的窗口，没开就启动。
- **时钟**：时间和日期，只有这一行。
- **今日待办**：4 行以内，勾选即完成，状态落盘。
- **随笔**：随手记两行，自动保存。
- **全部应用 / 文件收纳**：底部两条入口。前者打开全屏抽屉（扫描开始菜单和公共桌面），后者把桌面上的文件按类型收进 `D:\Desk`。
- **托盘菜单**：隐藏/显示桌面图标、开机自启开关、退出。

## 为什么这么小

| | |
|---|---|
| 可执行文件 | ~400 KB（`opt-level="z"` + LTO + strip） |
| 内存 | 常驻 ~64 MB 工作集（Direct2D + DirectWrite + WIC 运行时本身占大头） |
| 进程数 | 1（单实例互斥体保护，重复启动直接退出） |
| 绘制 | Direct2D 矢量 + WIC Fant 三次卷积预缩放，图标按物理像素 1:1 绘制，无锯齿 |

四个面板各是一个分层窗口（`WS_EX_LAYERED` + `UpdateLayeredWindow`），只有内容变化才重绘，空闲时 CPU 为 0。

## 快速开始

```powershell
git clone https://github.com/MasterZhouP/pecodesk.git
cd pecodesk
.\build.ps1
```

产物在 `target\x86_64-pc-windows-gnu\release\pecodesk.exe`，双击即可运行。

想让它开机就在，跑一次 `.\install.ps1`：把 exe 复制到 `%LOCALAPPDATA%\PecoDesk`，在启动文件夹建一个快捷方式，然后拉起程序。`.\uninstall.ps1` 可撤销（配置与随笔默认保留，`-Purge` 才删）。

也可以直接从 [Releases](https://github.com/MasterZhouP/pecodesk/releases) 下载 exe，绿色版，双击就跑。

### 从源码手搓（无 Visual Studio）

本项目使用 **GNU 工具链**，不需要 MSVC：

```powershell
rustup toolchain install stable-x86_64-pc-windows-gnu
# 需要 llvm-mingw 提供链接器，路径见 .cargo\config.toml
$env:PATH = "D:\path\to\llvm-mingw\bin;$env:PATH"
$env:RUSTC_STAGE = "1"     # 跳过 proc-macro2 的 build.rs 清理步骤
cargo build --release
```

`build.ps1` 已经把上述环境变量和非默认的 `[build] target` 都封装好了。

## 配置

首次运行会在 exe 同级创建 `data\`（不可写时退回 `%LOCALAPPDATA%\PecoDesk`）：

```
data\apps.txt    名称|exe路径，一行一个，最多显示 7 个（首次运行自动探测豆包/WorkBuddy/DeepSeek/Cherry/微信/Edge，找不到就用资源管理器+记事本+设置兜底）
data\todo.txt    [ ] 未完成 / [x] 已完成
data\notes.txt   随笔正文
data\config.txt  storage=D:\Desk      收纳目标目录，不写就收到 %USERPROFILE%\Desk
                 hideicons=1          启动时隐藏 Windows 桌面图标（默认 1；托盘里切换会写回这里）
```

改完重启程序生效。

## 交互

| 操作 | 结果 |
|---|---|
| 单击侧栏图标 | 已运行 → 切到窗口；未运行 → 启动 |
| 单击侧栏底部 Hub | 从按钮生长出应用弹层（左下角） |
| 弹层内滚轮 | 翻页 |
| 单击待办条目 | 勾选，立即写盘 |
| 单击随笔卡片 | 用默认编辑器打开 `notes.txt` |
| 单击「全部应用」 | 打开弹层 |
| 单击「文件收纳」 | 确认后把桌面文件按类型收进 `D:\Desk` |
| 托盘左键 / 右键 | 开合弹层 / 菜单 |

## 弹层动效

Hub 按钮（侧栏左下角）点开的应用弹层，不是"淡入一个居中大框"，而是从按钮本身长出来的：

- **锚定生长**：左下角固定，宽高各自独立插值（`RAIL_ICON → 900×520`），圆角同步 `13 → 22`，不做整体缩放，不出现线性拉伸的"卡片推拉"感。
- **弹簧**：宽 `ω=26, ζ=0.92`、高 `ω=19, ζ=0.95`，8 ms 固定子步积分，与刷新率无关，全程约 200 ms，无可见回弹。
- **错落进入**：图标按索引 `0.026 s` 递延，透明度 + 10 px 上浮，统一由面板高度进度驱动，回程自动倒放。
- **可打断**：关闭时不清空状态，直接从当前进度反向积分，速度连续；动画中点 Hub 或点空白立刻原路收回。
- **GPU 友好**：只改几何与透明度，无模糊、无阴影重绘（四层圆角叠加代替模糊阴影）。
- **稳定性**：弹层只占左下角 940×560 的一块窗口，点击外部靠 `SetCapture` 接住，不再用全屏 22 MB 位图每帧上传；`WM_DISPLAYCHANGE` / `WM_DPICHANGED` 直接归零收起，避免错位残留。
- **reduced-motion**：读取系统 `SPI_GETCLIENTAREAANIMATION`，关闭系统动画时直接跳到终态，零过渡。

## 收纳规则

按扩展名归入 `图片 / 文档 / 表格 / 演示 / 压缩包 / 安装包 / 快捷方式 / 音视频 / 设计稿 / 其他`，文件夹单独进 `文件夹`，隐藏与系统文件（`desktop.ini`）跳过，重名自动加 `(n)`。移动失败会退化为复制后删除，并在结果里列出没搬走的文件。

## 命令行开关

| 参数 | 用途 |
|---|---|
| `--log` | 写 `run.log`（默认静默） |
| `--dump` | 把四个面板离屏合成到 `dump_all.bmp`，用于无头环境视觉检查 |
| `--dump-t` | 同上，但背景透明（便于叠壁纸出图） |
| `--orgtest <desk> <out>` | 在沙箱目录试跑收纳 |
| `--acttest <exe>` | 测试"切到已打开窗口" |
| `--selftest` | 自检桌面图标显隐与自启写入 |

## 已知限制

- 仅在 **Windows 10/11 64 位**、单显示器 200% DPI 环境下实测；多显示器与 100% DPI 未做回归。
- 面板位置按物理分辨率写死，换分辨率需要重启程序重新计算。
- 内存目标 64 MB 已接近 Direct2D/DirectWrite 运行时的下限，想再降需要换成 GDI+ 或自绘位图，代价是抗锯齿质量。
- 收纳只处理 `%USERPROFILE%\Desktop`，公共桌面 `C:\Users\Public\Desktop` 不动。

## 路线图

- [ ] 多显示器与 DPI 变化自适应
- [ ] 侧栏图标拖拽排序、右键移除
- [ ] 抽屉内搜索
- [ ] 待办支持多清单与截止日期

## 许可

MIT，见 [LICENSE](LICENSE)。

