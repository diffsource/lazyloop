<p align="center"><img src="../assets/logo.png" width="104" alt="LazyLoop 图标"></p>

<h1 align="center">LazyLoop</h1>

<p align="center"><b>一款能看懂屏幕内容的 Windows 11 小型宏录制工具。</b><br>
录制鼠标和键盘，点击图片，读取数字，并让多个流程同时运行。</p>

<p align="center">
<a href="../README.md">English</a> ·
<a href="README.de.md">Deutsch</a> ·
<a href="README.fr.md">Français</a> ·
<a href="README.es.md">Español</a> ·
<a href="README.ru.md">Русский</a> ·
<b>简体中文</b>
</p>

![LazyLoop 主窗口：已录制的宏、步骤列表，右侧是图片步骤](images/zh/main.jpg)

你放松休息，LazyLoop 负责重复。它只有一个约 2.8 MB 的 exe 文件，用 Rust 编写。无需安装，无需账号，没有遥测。

## 功能

| | |
| --- | --- |
| **录制与编辑** | 点击、按键、输入的文字、滚动、拖动和视角转动都会变成步骤，可以修改、移动、复制和停用。 |
| **点击图片** | 在按钮周围画一个框，无论它出现在哪里，LazyLoop 都会点击它。也可以一次点击所有匹配，或识别不同大小的图片。 |
| **点击文字** | 输入按钮上的字，LazyLoop 就会点击它，无需截图。按钮大小或颜色变化时同样有效。 |
| **看到它所看到的** | 实时视图会在识别到的内容周围画出边框并显示把握程度，让你立刻明白为什么没有点击。 |
| **等待颜色，读取数字** | 当某个点变色，或计数器达到 `500`、`10K`、`2.5M` 时继续执行。 |
| **条件判断** | 一个步骤同时留意多张图片、多处文字、多种颜色和多个数字，并启动对应的流程。 |
| **循环与计数器** | 只重复其中几个步骤，图片出现时退出循环，或每到第十次多做一件事。 |
| **同时做两件事** | 主流程等待图片时，并行流程每隔几秒按一次键。点击之间互不干扰。 |
| **只在一个窗口内运行** | 把宏绑定到某个程序。窗口大小不同时，位置和图片会同步缩放，其他窗口不受影响。 |
| **自动脱困** | 如果反复点击同一处却没有任何变化，宏会从头开始，或启动你指定的流程。 |
| **自动运行** | 按次数、时长、截止时刻重复，或无限循环。可以定时启动，并接着运行下一个宏。 |
| **手机消息** | 宏结束、卡住或窗口消失时，通过 Discord 或 ntfy 通知你，还可以附上窗口截图。 |
| **给你让路** | 你一动鼠标或键盘，宏就会暂停。安静几秒后自动继续。 |
| **收藏配置** | 在“配置”页保存做好的宏及其图片，一键重新加载，也可以作为文件分享。 |
| **保持最新** | 从 GitHub 下载新版本，用 SHA-256 校验，下次启动时生效。可以关闭此功能。 |

## 界面

| 用数字和图片做条件判断 | 每个宏的统计 |
| :---: | :---: |
| ![包含数字条件和图片条件的步骤](images/zh/if-then.jpg) | ![统计：运行时长、命中次数和最近 14 天的图表](images/zh/stats.jpg) |
| **防卡住、窗口大小、定时运行** | **八种配色，浅色与深色** |
| ![宏的选项](images/zh/options.jpg) | ![设置：配色、强调色和不透明度](images/zh/themes.jpg) |
| **循环与计数器** | **实时视图：绿色表示已找到，橙色表示不够相似** |
| ![嵌套循环、文字步骤和计数器](images/zh/loops.jpg) | ![识别到的按钮和文字周围的边框及百分比](images/zh/live.jpg) |

宏运行时，一个小胶囊会显示当前进度，挡住操作时会自动让开：

<p align="center"><img src="images/zh/pill.jpg" width="460" alt="胶囊：停止按钮、当前步骤和剩余时间"></p>

## 开始使用

1. 下载 [LazyLoop.exe](https://github.com/diffsource/lazyloop/releases/latest) 并运行，或者[自行编译](#编译)。
2. 按 **F9**，做一遍需要重复的操作，再按 **F9**。
3. 按 **F10** 播放，再按 **F10** 停止。

| 按键 | 作用 |
| --- | --- |
| **F9** | 开始和结束录制 |
| **F10** | 播放和停止 |
| 鼠标移到屏幕左上角 | 立即停止一切 |
| 每个宏自己的快捷键 | 在任何地方启动和停止该宏 |

按键可以在设置中更改。界面语言也在那里切换：英语、德语、法语、西班牙语、俄语和简体中文。

**按钮一出现就点击：** 选择“添加步骤”，再选“查找图片”，然后在按钮周围画一个框。

**同时按某个键：** 在“主流程”旁边选择“+ 流程”，再选“并行，始终同时运行”，然后添加按键。

**只重复部分步骤：** 选中它们，点击右键，选择“放入循环”。

**查看为什么没有点击：** 宏运行时点击胶囊上的眼睛图标。

**接收消息：** 在设置中粘贴 Discord webhook 或 [ntfy.sh](https://ntfy.sh) 主题的地址。地址只保存在你的电脑上。

## 注意事项

- LazyLoop 为 **Windows 11** 开发，其他版本未经测试。
- exe 没有数字签名。如果 Windows 弹出警告，请选择“更多信息”，再选择“仍要运行”。智能应用控制会完全阻止未签名的程序。
- 数字和文字由 Windows 自带的文字识别读取。如果缺少该组件，LazyLoop 会提示你需要添加什么。非常花哨的字体用图片查找更可靠。
- 要控制以管理员身份运行的程序，LazyLoop 也必须以管理员身份运行。
- 如果游戏画面截取为黑屏，请把游戏从全屏改为无边框窗口。
- 有些程序和游戏不允许使用宏，请先查看它们的规则。

## 你的数据

宏、图片、设置、统计和日志保存在 `%APPDATA%\LazyLoop`。如果 exe 旁边有名为 `daten` 的文件夹，LazyLoop 就会使用它，这样即可便携使用。LazyLoop 只在两种情况下联网：向 GitHub 查询新版本（可在设置中关闭），以及发送你自己设置的消息。

“导出”可以把宏连同图片保存为 `.lazyloop` 文件，也可以一次导出所有宏。定时计划导入后默认关闭，不会突然启动。下面的命令可以直接启动一个宏：

```powershell
LazyLoop.exe --import "我的宏.lazyloop" --start "我的宏"
```

`--tray` 可以在不显示窗口的情况下启动 LazyLoop。

## 编译

需要先安装 [Rust](https://rustup.rs)，然后运行：

```powershell
cargo build --release
```

编译和测试使用 `stable-x86_64-pc-windows-gnu` 工具链，无需 Visual Studio。

exe 位于 `target\release`。Rust 会把你电脑上的路径写进文件，其中包含你的账户名。如果要把 exe 分享给别人，请这样编译：

```powershell
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$env:USERPROFILE\.cargo\registry\src=crates"
cargo build --release
```

`cargo test` 运行测试。测试不会发送真实的输入。

## 参与

发现错误或缺少功能？欢迎[提交 issue](https://github.com/diffsource/lazyloop/issues)。

**翻译**位于 [`lang`](../lang)。源代码中的德语文本是键，每个文件对应一种语言。有一项测试会列出缺失的文本。下面的命令会用一种语言绘制所有界面，并指出放不下的文本：

```powershell
$env:LAZYLOOP_LANG = "zh"; $env:LAZYLOOP_SHOTS = "$PWD\target\shots"
cargo test -- --ignored --nocapture app::tests::bilder
```

如果 LazyLoop 对你有帮助，点一颗星可以让更多人找到它。

## 许可证

[MIT](../LICENSE)。所用库的许可证见 [THIRD-PARTY.txt](../THIRD-PARTY.txt)。
