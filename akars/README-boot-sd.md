# StarryOS boot.sd 生成说明

当前小车使用正常 WiFi 版 `fip.bin`。这版 FIP 不读取 `uEnv`，但 U-Boot 默认会从 SD 第一分区加载 `boot.sd`：

```text
fatload mmc 0 ${uImage_addr} boot.sd
bootm ${uImage_addr}#config-cv1812cp_hd05085a_sd
```

因此更新 StarryOS 时不需要更换 FIP，只需要重新生成并替换 SD 第一分区的 `boot.sd`。

## 1. 构建 StarryOS

在 `tgoskits` 仓库根目录执行：

```sh
cargo xtask starry build \
  -c os/StarryOS/configs/board/licheerv-nano-sg2002-wifi.toml
```

构建产物：

```text
target/riscv64gc-unknown-linux-musl/release/starryos.bin
```

## 2. 生成 boot.sd

仍在 `tgoskits` 仓库根目录执行：

```sh
./akars/make-starryos-boot-sd.sh
```

输出文件：

```text
akars/boot.sd
```

脚本会把下面两个文件打包进 FIT 镜像：

```text
target/riscv64gc-unknown-linux-musl/release/starryos.bin
os/StarryOS/configs/board/licheerv-nano-sg2002.dtb
```

脚本内部会把 `starryos-boot-sd.its` 渲染为临时 ITS，并使用绝对路径调用 `mkimage`，因此从 `tgoskits` 根目录执行即可。

并生成 U-Boot 固定需要的配置名：

```text
config-cv1812cp_hd05085a_sd
```

## 3. 写入 SD 卡

推荐在 Windows 中写入。插入 SD 卡后，Windows 会自动识别第一分区并显示为可移动盘，里面能看到：

```text
boot.sd
fip.bin
```

将旧 `boot.sd` 改名备份，再把新生成的 `akars/boot.sd` 复制进去并保持文件名为 `boot.sd`。不要替换 `fip.bin`。

然后拔卡插回开发板启动。

## 4. 验证启动

串口日志应出现：

```text
Boot from SD ...
## Loading kernel from FIT Image ...
Using 'config-cv1812cp_hd05085a_sd' configuration
```

进入 StarryOS 后，WiFi 正常时应出现：

```text
[wifi] SoftAP started
wlan0: up, mac ..., ip 192.168.50.1/24
```

## 注意事项

- 保持 SD 第一分区的 `fip.bin` 为正常 WiFi 版，不要换成 `uenv/fip.bin`。
- 修改 StarryOS 内核或驱动后，只需要重新构建并替换 `boot.sd`。
- 修改 rootfs 内用户态程序时，需要更新 SD 第二分区 rootfs，和 `boot.sd` 是两件事。
- `starryos-boot-sd.its` 是 FIT 模板；一般不需要修改，除非 U-Boot 固定配置名或加载地址变化。
