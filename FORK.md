# EchoBird fork — 本仓库说明

这是 [edison7009/EchoBird](https://github.com/edison7009/EchoBird) 的个人自用 fork
（上游仓库：<https://github.com/edison7009/EchoBird>）。除了上游功能，只加了下面这些
"自用 + 自发布"需要的改动，方便自己出安装包、自己收更新。

- 与上游的差异：本文档
- **每个版本改了什么**：[CHANGELOG.md](CHANGELOG.md)
- 本仓库的 release 均为**未签名预览版**，版本号形如 `x.y.z-lxxh-preview.N`
- 产品本身、公告与商业询价，请看上游 [echobird.ai](https://echobird.ai)

## 相对上游改了哪些

| 改动 | 位置 |
| --- | --- |
| 设置 → **网络**：全局出站代理（HTTP / HTTPS / SOCKS5，可带账号密码） | `src/components/SettingsDialog.tsx`、`src-tauri/src/services/network_proxy.rs` |
| 模型管理新增 **Command Code** 供应商，并让本地新增供应商在联网时也不被远端目录覆盖 | `src/data/modelDirectory.json`、`src/pages/ModelNexus/ModelNexus.tsx` |
| **OpenCode Go** 的 API Key 请求补齐 `x-opencode-session` 系列头（中转 + 直连聊天 + 模型测试） | `src-tauri/src/services/smart_router/zen_free.rs`、`llm_client.rs`、`model_manager.rs` |
| **Command Code** 用量查询（走 `/alpha/billing` 路由，5 小时 / 每周 / 月度） | `src-tauri/src/services/usage_providers/commandcode.rs` |
| 用量请求统一带 `User-Agent`（否则 Cloudflare 返回 `403 error code: 1010`） | `src-tauri/src/services/usage_providers/mod.rs` |
| 窗口配额文案补「剩余」标签，避免 `100% 4h59m` 被读成已用满 | `src/components/ModelQuotaSummary.tsx` |
| 中文 / 日文 / 韩文输入法选词时按回车不再误发送 | `src/pages/MotherAgent/MotherAgentMain.tsx` |
| 版本检查 / 更新日志 / 应用内更新全部指向**本仓库**的 release | `src/config/release.ts`、`src-tauri/src/services/self_update.rs` |
| macOS 也能在应用内更新（下载 dmg 并交给 Finder） | `src-tauri/src/services/self_update.rs` |
| 去掉 release 流程里上游私有的 Antigravity OAuth 硬门禁（缺 secret 也能构建） | `.github/workflows/release.yml` |
| 发布版本 manifest 为 release 资产 `index.json` | `.github/workflows/sync-version-manifest.yml` |
| 自动单向合并上游 `main`，有实质变更时自动构建、发布 preview 包并更新更新清单（见「上游同步与自动发版」） | `.github/workflows/sync-upstream.yml`、`.github/workflows/release.yml`、`scripts/fork-release.mjs` |

版本检查会按顺序尝试三个源，任一可用即可：

1. `releases/latest/download/index.json`（随发布一起上传，最新）
2. `cdn.jsdelivr.net/gh/LouXiaXiaoHei/EchoBird@main/docs/api/version/index.json`（国内通常可达）
3. `raw.githubusercontent.com/...`（权威分支副本）

## 版本号约定

可以用带后缀的版本号，比如 `6.0.7-lxxh-preview`（`src-tauri/tauri.conf.json` 的
`version` 与 git tag 保持一致即可，`v` 前缀只加在 tag 上）。注意三点：

1. **核心数字要往上走**。semver 里 `6.0.6-lxxh-preview` 比 `6.0.6` **旧**，
   所以装了上游 6.0.6 的人不会收到更新提示；想让他们看到提示，得写
   `6.0.7-lxxh-preview` 这类"数字更大 + 后缀"的形式。
   同一核心号的后缀按 semver 排序：`-preview` < `-preview.2` < `-preview.10`。
   `isNewerVersion`（`src/utils/version.ts`）已按 semver 实现并有单测覆盖。
2. **Windows 只打 NSIS，不出 MSI**。WiX 对 MSI 的 ProductVersion 要求严格数字，
   带后缀会打包失败；NSIS 会把 `VIProductVersion` 强制成数字，后缀不影响。
   应用内更新也只用 `-setup.exe`。
3. **macOS 尽量别用后缀**。dmg 里的 `CFBundleShortVersionString` /
   `CFBundleVersion` 按 Apple 规范应是数字，带后缀在个别系统上可能出现
   "应用已损坏/无法打开"。如果打了带后缀的包发现 mac 打不开，把 `version`
   换成纯数字重新出包即可（tag 仍可保留后缀）。

## 发版流程（手动）

给 fork 自己的改动（或需要自测后再发布时）用的手动流程。上游同步触发的自动发版
见下一节「上游同步与自动发版」，两者共用同一套 `release.yml`。

1. 改 `src-tauri/tauri.conf.json` 的 `version`（例：`6.0.6` → `6.1.0`），同时把版本号写进 `docs/api/version/index.json` 的 `version` 与 `releaseNotesI18n`（发版日志）。
2. 提交并推送 `main`。
3. 打 tag 并推送：`git tag v6.1.0 && git push origin v6.1.0`
   —— `release.yml` 会创建**草稿** release，并矩阵构建
   Windows x64、macOS arm64 / x64、Linux x64 / arm64，然后统一重命名资产为
   `EchoBird_<版本>_<平台>.<后缀>`。
4. 构建完成后在 Releases 页面确认资产齐全，再把草稿**发布**。
5. 手动运行 **Sync Version Manifest**（Actions → Run workflow，填 `v6.1.0`）：
   刷新 manifest、上传 `index.json` 到该 release、同步 release 说明。
   这一步才是真正让老版本 App 提示"有新版"的动作，建议先自己装一遍测试包。

## macOS 安装注意

构建出的 dmg **未签名/未公证**，首次打开会被 Gatekeeper 拦下。
用户侧执行一次即可：

```bash
xattr -dr com.apple.quarantine /Applications/EchoBird.app
```

## 应用内更新怎么走

- Windows：下载 `EchoBird_<版本>_Windows_x64-setup.exe`，启动安装向导后本进程退出。
- macOS：下载 `EchoBird_<版本>_macOS_arm64.dmg`（Intel 为 `_x64`）到临时目录并用 Finder 打开，App 不退出，由用户拖进「应用程序」。
- Linux：应用内不处理，直接打开 release 页面。

## 密钥 / secrets

不需要任何私有 secret。上游的 Antigravity OAuth 凭据若未配置，
`antigravity_accounts/quota.rs` 会退回公开默认值（编译期 `option_env!`）。

## 上游同步与自动发版

`Sync Upstream`（`.github/workflows/sync-upstream.yml`）每天 03:17 UTC 自动运行，也可在
Actions 页面手动触发；它把 `edison7009/EchoBird@main` **单向**以 merge 方式并入本仓库
（只进不出，不会向上游推送任何东西），并按以下规则自动走完整条流水线：

1. **合并**：上游有新提交时创建 merge commit 并推送到 `main`。`docs/pulse/*` 和
   `docs/api/version/index.json` 的冲突自动取上游版本（前者是两边机器人都在刷新的缓存，
   后者由下一步脚本重写说明并把版本号按住）；其它文件的真实冲突会**中止合并、不推
   任何东西**，并开 issue 列出冲突文件，手工解决后关闭即可（issue 复用同一条）。
2. **判断是否值得发版**：只改 `docs/pulse/`、`docs/screenshots/`、`README*.md` 的更新
   只合并、不发新包（pulse 缓存两边每 2 小时刷新一次，不值得为它重打安装包）。出现
   其它变更（代码、依赖、脚本、版本清单说明等）才进入发版。手动触发时可勾选
   `force_release` 强制发版。
3. **升版本**（`scripts/fork-release.mjs`）：
   - 上游版本还没追上当前核心号（如 fork `6.5.9-lxxh-preview.1`、上游 `6.5.8`）：
     只递增预览号 → `6.5.9-lxxh-preview.2`。
   - 上游发布版本追平或超过当前核心号（如上游发布 `6.5.9`）：核心号再往上抬一位并
     重置预览号 → `6.5.10-lxxh-preview.1`，保证装了上游正式版的人也能收到更新。
   - 同一提交里更新 `package.json` / `package-lock.json` / `src-tauri/tauri.conf.json`、
     生成 12 种语言的 release notes 写入 `docs/api/version/index.json`（**`version` 仍按
     住在下一个步骤发布成功前的上一个已发布版本**，只刷新说明）、在 `CHANGELOG.md` 顶部
     追加本次记录，提交 `chore(release): 发布 <版本>` 并打 tag `v<版本>` 推送。
4. **CI**（复用 `ci.yml`，必须通过）：用 workflow token 推送的提交不会触发 `push` 类
   工作流，所以这里显式调用而不是依赖 push 事件。CI 失败则不发版，由 issue 记录。
5. **构建并自动发布**（复用 `release.yml`，`publish=true`）：5 平台矩阵构建。结束后
   - 校验 Windows NSIS 与 macOS arm64 / x64 安装包确实已上传且非空（缺任何一个都拒绝
     发布、保留草稿并开 issue）；
   - 把本次的 `index.json` 作为资产传到 release、同步 release 说明、把 release 翻为正式发布；
   - 最后才提交 manifest 的 `version` / `releaseDate` 到 `main`。
   顺序保证应用内更新不会出现「提示有新版本但资产还没传完」的空窗。
6. 任何一步失败都会开 issue 留下运行链接与失败环节；草稿 release 不会被失败的操作
   开启，manifest 也不会被提前改写。

注意：

- 仓库 Actions 被 GitHub 停用时 workflow 不会运行（fork 常见：继承自上游的定时工作流
  和重型构建容易触发 "scale of GitHub Actions usage" 限制），需要在登录状态下到
  Actions 页面重新启用；若没有可用按钮，按 GitHub 提示联系 Support 解除。
- 当前 release 清单里 `docs/api/version/index.json` 的 `version` 仍停在较早版本（旧版
  发布时没跑 `Sync Version Manifest`）；需要让已装用户收到当时那次发布提示时，到 Actions
  手动运行 **Sync Version Manifest** 并填入对应 tag 即可。
