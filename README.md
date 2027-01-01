# Oime Imc for Winc

为 Winc 提供 IMC 配置和 OIME 词典的语法高亮、片段、补全、诊断和格式化。插件 ID 为 `oime.imc`，需要 Winc 0.4.0 及以上版本，支持 macOS 和 Linux（ARM64、x64）。

[安装与使用](plugins/oime-imc/README.md) · [更新日志](CHANGELOG.md) · [下载完整安装包](https://github.com/zaoangod/winc-plugin-oime-imc/releases) · [插件清单](plugins/oime-imc/plugin.json) · [MIT 许可证](LICENSE)

## 开发与测试

准备 Git、Rust 1.100.1（含 Cargo、rustfmt 和 Clippy）、Make、Python 3、zip、unzip 和 Winc 0.4.0 及以上版本。Cargo 通过相对路径引用已有解析库。首次检出时按以下目录布局操作。

```sh
git clone https://github.com/zaoangod/winc-plugin-oime-imc.git winc-plugin/imc
git clone https://gitee.com/oime/oime-imc.git rust/oime-imc
git -C rust/oime-imc checkout --detach "$(cat winc-plugin/imc/scripts/oime-imc.rev)"
cd winc-plugin/imc
make pack
```

已有两个仓库时，在插件仓库根目录运行以下命令。CI 固定使用 [oime-imc.rev](scripts/oime-imc.rev) 中的解析库提交。升级时须确保该提交已经公开推送。

| 命令 | 结果 |
| --- | --- |
| `make build` | 编译并更新 `plugins/oime-imc/.winc-bin/winc-imc` |
| `make test` | 构建并运行 rustfmt、Clippy、单元测试、协议测试和示例回归 |
| `make check` | 额外运行 Winc 插件检查 |
| `make pack` | 用 Winc 检查、打包完整离线 ZIP，再解压运行协议测试 |
| `make native offline` | 按 CI 的方式生成市场程序包和完整离线包，分别解压测试，无需安装 Winc |

安装包保存在 `dist/`。若找不到 Winc 命令，请使用 `make pack WINC=/path/to/winc`。本地调试请先运行 `make build`，在「加载开发插件」中选择 `plugins/oime-imc/`。更改 Rust 源码、解析库或设置定义后，重新构建并重新启动插件进程。

可将下面的示例目录替换为自己的配置目录，检查格式化前后的解析结果、词典正文和格式化幂等性。测试只读文件。

```sh
WINC_IMC_FIXTURES=plugins/oime-imc/examples cargo test --locked --offline real_configs -- --ignored --nocapture
```

## 自动发布

[GitHub Actions](.github/workflows/release.yml) 在推送到 `main`、收到 PR 或手动运行时，只构建并测试四个平台。**只有推送版本标签才会发布**。

1. 保持 [Cargo.toml](Cargo.toml)、Cargo.lock 中的主程序版本和 [plugin.json](plugins/oime-imc/plugin.json) 版本一致。新版本须递增。将改动提交并推送至 `main`。
2. 确认当前提交是远端 `main` 的最新提交。首次发布 0.0.1 时执行 `git tag v0.0.1` 和 `git push origin v0.0.1`。
3. 四个平台通过测试后，工作流创建 GitHub Release，发布四个 `oime.imc-*.zip` 完整安装包和四个 `winc-imc-*.zip` 程序包。发布时，程序包文件名会加上 SHA-256 的前 12 位，避免与已收录的下载地址冲突。程序包根目录只有可执行文件 `winc-imc`。
4. 工作流按实际程序包生成 `main.binaries` 的下载地址、SHA-256 和字节数，单独提交清单到 `main`。首次发布前没有可用的下载记录。发布后运行 `git pull --ff-only` 同步本地分支。

发布任务使用仓库自带的 `GITHUB_TOKEN`，需要 `contents: write` 和向 `main` 推送的权限。若 Release 已发布但分支保护或并发更新阻止回写，请从该次运行的 `registry-manifest` 下载已生成的清单，将对应版本的 `main.binaries` 合入默认分支，保留已发布的 ZIP。

## Winc Registry 收录

工作流在运行摘要中输出 `plugins/oime.imc.toml` 注册信息和构建链接，不会提交 PR。注册时使用**包含四份校验信息的默认分支提交**。标签指向生成程序的源码，早于清单回写。已收录版本的文件不能覆盖。

[官方发布规范](https://github.com/DEEIX-AI/winc-registry/blob/main/docs/plugins/README.zh-CN.md) · [收录指南](https://github.com/DEEIX-AI/winc-registry/blob/main/.github/CONTRIBUTING.zh-CN.md)
