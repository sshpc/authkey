# AuthKey — Windows 2FA 验证码管理器

一个用 Rust + egui 编写的现代桌面 2FA 应用，单 exe、零运行时依赖。

[![build](https://github.com/sshpc/authkey/actions/workflows/build.yml/badge.svg)](https://github.com/sshpc/authkey/actions/workflows/build.yml)
[![release](https://img.shields.io/github/v/release/sshpc/authkey)](https://github.com/sshpc/authkey/releases/latest)
[![license](https://img.shields.io/github/license/sshpc/authkey)](LICENSE)

## 下载

到 [Releases](https://github.com/sshpc/authkey/releases/latest) 下载 `authkey-windows-x64.zip`，解压即用，无需安装任何运行库。

## 功能

- 读取 exe 同目录（或当前工作目录）的 `authenticator.txt`，每行一个 `otpauth://` 链接
- 列表展示：发行方、账号、6/8 位验证码、剩余时间进度条（最后 5 秒变红）
- 一键复制验证码到剪贴板；复制与二维码按钮同一行
- 验证码靠左展示，二维码按钮用 egui 自绘展示该账号的二维码（可被其他设备扫描）
- 顶部工具栏：按发行方分组、按账号排序、搜索账号/发行方、发行方下拉过滤
- **主题自动跟随 Windows 系统**：浅色/深色实时切换，无需重启
- 导入方式：手动粘贴链接、屏幕截图识别二维码（点击「扫屏幕」后窗口自动隐藏，冻结画面后拖动框选，支持多显示器，Esc 取消）、图片文件识别
- **扫码 / 图片识别成功后直接写入 `authenticator.txt`，无需二次确认**；重复账号自动跳过
- 所有导入操作最终都写回本地 `authenticator.txt`
- 文件修改时间监控：外部修改文件后界面自动刷新（1 秒内）
- 支持 TOTP（SHA1/SHA256/SHA512，可配置 digits/period）与 HOTP
- 深色现代主题，纯 Rust 绘制，不依赖 WebView

## 编译

环境要求：Rust (MSVC target) + Visual Studio 2022 Build Tools（含 C++ 桌面开发工作负载与 Windows SDK）。

```bat
build.bat build --release
```

生成的单文件程序：`target\release\authkey.exe`

`Cargo.toml` 的 `[profile.release]` 开启 LTO、strip、panic=abort；`.cargo/config.toml` 配置 `+crt-static` 静态链接 CRT，因此 exe 无需安装 VC++ 运行库。

## 使用

1. 把 `authkey.exe` 放到任意目录
2. 同目录创建 `authenticator.txt`，每行一个 otpauth 链接，例如：

```
otpauth://totp/GitHub:user@example.com?secret=JBSWY3DPEHPK3PXP&issuer=GitHub
otpauth://totp/Google:alice@gmail.com?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&issuer=Google&digits=8&period=30
```

3. 双击运行，验证码每 30 秒自动滚动刷新
4. 点击「复制」直接粘贴到登录框；点击「二维码」用手机验证器扫码添加
5. 添加新账号：点「📷 扫屏幕」框选屏幕上的二维码，或点「🖼 图片」选一张二维码图片——识别成功即刻写入文件并出现在列表里

## 数据格式说明

- `#` 开头的行为注释，空行忽略
- 标准 `otpauth://totp/发行方:账号?secret=BASE32&issuer=发行方&algorithm=SHA1&digits=6&period=30`
- `algorithm` 支持 SHA1 / SHA256 / SHA512（默认 SHA1）
- `digits` 支持 6–10 位（默认 6）
- `period` 默认 30 秒
- 也支持 `otpauth://hotp/...?counter=N`

## 隐私与安全

- 所有数据只保存在本地明文文本文件，程序不联网、不上传
- secret 在内存中解码后仅用于 HMAC 计算，恒定时间比较
- 剪贴板操作使用系统原生 API（arboard）
- 仓库的 `.gitignore` 已排除 `authenticator.txt`，请勿把自己的真实数据文件提交到公开仓库

## 自动构建

GitHub Actions（`.github/workflows/build.yml`）在每次 push 到 `main` 时执行 fmt / clippy / test / build，并校验产物确实静态链接 CRT（检测不到 `MSVCP140.dll` 等导入才通过）。

推送 `v*` 形式的 tag 会自动打包 zip 并创建 Release：

```bat
git tag -a v1.0.1 -m "AuthKey 1.0.1"
git push origin v1.0.1
```
