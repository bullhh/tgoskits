# TGOSKITS / StarryOS AKARS 部署文档

本文说明 tgoskits 侧如何启动和部署 AKARS 小车系统，包括 ostool 调试启动、`boot.sd` 生成、自启动配置、SSH 和 SD 卡写入。`akars` 用户态命令本身见 `AKARS操作文档.md`。

## 1. 目标状态

小车从 SD 启动 StarryOS 后应自动完成：

- 开启 Wi-Fi 热点 `PicoClaw-Car`。
- 板端 IP 固定为 `192.168.50.1`。
- 启动 `dropbear` SSH。
- 启动 `/root/akars/akars serve` Web 控制台。
- 保留串口 shell，方便现场调试。

手机连接热点后访问：

```text
http://192.168.50.1:8080/
```

## 2. ostool 调试启动

当需要通过主机和 board server 调试 StarryOS 时，在 tgoskits 根目录执行：

```sh
cd /home/szy/work/robot/two-wheeled/tgoskits
cargo xtask starry board -c os/StarryOS/configs/board/licheerv-nano-sg2002-wifi.toml --board-config os/StarryOS/configs/board/licheerv-nano-sg2002-board.toml --board-type sg2002_new --server 10.3.10.60 --port 2999
```

这条命令用于开发调试：

- 构建并通过 ostool 启动 StarryOS。
- 使用 Wi-Fi 配置 `licheerv-nano-sg2002-wifi.toml`。
- 使用 board server `10.3.10.60:2999` 控制板卡上下电和串口。
- 启动后进入 `root@starry:` shell。

热点正常时日志会出现：

```text
[wifi] SoftAP started
wlan0: up, mac ..., ip 192.168.50.1/24
```

## 3. boot.sd 启动方式

实际使用时不需要一直连 ostool 串口。当前正常 Wi-Fi 版 `fip.bin` 会让 U-Boot 从 SD 第一分区加载 `boot.sd`：

```text
fatload mmc 0 ${uImage_addr} boot.sd
bootm ${uImage_addr}#config-cv1812cp_hd05085a_sd
```

因此更新 StarryOS 时，只需重新生成并替换 SD 第一分区的 `boot.sd`，不要更换正常 Wi-Fi 版 `fip.bin`。

## 4. 构建 StarryOS 并生成 boot.sd

在 tgoskits 根目录执行：

```sh
cd /home/szy/work/robot/two-wheeled/tgoskits
cargo xtask starry build -c os/StarryOS/configs/board/licheerv-nano-sg2002-wifi.toml
./akars/make-starryos-boot-sd.sh
```

生成结果：

```text
target/riscv64gc-unknown-linux-musl/release/starryos.bin
akars/boot.sd
```

`akars/make-starryos-boot-sd.sh` 会把下面两个文件打包为 FIT 镜像：

```text
target/riscv64gc-unknown-linux-musl/release/starryos.bin
os/StarryOS/configs/board/licheerv-nano-sg2002.dtb
```

FIT 配置名固定为：

```text
config-cv1812cp_hd05085a_sd
```

## 5. 写入 boot.sd 到 SD 第一分区

在 Windows 中操作最简单。插入 SD 卡后，Windows 会自动识别第一分区并显示一个可移动盘，里面能看到类似下面的文件：

```text
boot.sd
fip.bin
```

操作步骤：

1. 在 Windows 文件管理器中打开 SD 卡第一分区。
2. 将原来的 `boot.sd` 改名备份，例如 `boot.sd.bak`。
3. 将 tgoskits 生成的新文件 `akars/boot.sd` 复制进去。
4. 确认新文件名仍然是 `boot.sd`。
5. 右键弹出 SD 卡后再拔卡。

不要替换 `fip.bin`。当前小车需要保留正常 Wi-Fi 版 `fip.bin`。

## 6. 写入 AKARS 到 SD 第二分区

不要使用旧的 `scripts/upload.sh /dev/sdb2` 作为标准流程。该脚本目标路径是 `/root/akars`，只有当 rootfs 中已经存在 `/root/akars/` 目录时才会写成 `/root/akars/akars`；新 rootfs 上可能写成错误的单文件路径。

使用下面的显式步骤，保证最终程序位置固定为 `/root/akars/akars`。

先编译 `akars`：

```sh
cd /home/szy/work/robot/two-wheeled/akars
scripts/build.sh
```

确认 SD 第二分区。通常是 `/dev/sdb2`，但以 `lsblk` 输出为准：

```sh
lsblk -o NAME,SIZE,FSTYPE,LABEL,MOUNTPOINTS,MODEL
```

写入 rootfs：

```sh
cd /home/szy/work/robot/two-wheeled/akars
ROOTFS_DEV=/dev/sdb2
MNT=/tmp/akars-sd-rootfs

mkdir -p "$MNT"
sudo mount "$ROOTFS_DEV" "$MNT"
sudo mkdir -p "$MNT/root/akars"
sudo install -m 0755 target/riscv64gc-unknown-linux-musl/release/akars "$MNT/root/akars/akars"
sync
sudo umount "$MNT"
```

写入后板端固定路径是：

```text
/root/akars/akars
```

重新挂载确认：

```sh
cd /home/szy/work/robot/two-wheeled/akars
MNT=/tmp/akars-sd-rootfs
mkdir -p "$MNT"
sudo mount /dev/sdb2 "$MNT"
sudo ls -l "$MNT/root/akars/akars"
sha256sum target/riscv64gc-unknown-linux-musl/release/akars
sudo sha256sum "$MNT/root/akars/akars"
sudo umount "$MNT"
```

## 7. 准备 dropbear

自启动只使用 `dropbear`，不会启动 `sshd`。rootfs 中没有 `dropbear` 时，启动日志会报错但继续进入 shell：

```text
[init] error: dropbear not found, skip ssh
```

如果板端可联网，可在 Linux/StarryOS 中安装：

```sh
cat > /etc/apk/repositories <<'EOF'
http://mirrors.ustc.edu.cn/alpine/v3.24/main
http://mirrors.ustc.edu.cn/alpine/v3.24/community
EOF
apk update
apk add dropbear
```

root 密码由 rootfs 的 `/etc/shadow` 决定。需要 SSH 登录时，在串口 shell 设置：

```sh
passwd root
```

电脑连接小车热点后登录：

```sh
ssh root@192.168.50.1
```

## 8. 自启动逻辑

StarryOS 的自启动逻辑在：

```text
os/StarryOS/starryos/src/init.sh
```

启动时会后台执行：

```sh
dropbear -R -E -p 0.0.0.0:22
```

并后台执行：

```sh
cd /root/akars
export LD_LIBRARY_PATH=/root/AKA-00/lib:/root/akars/lib:/usr/local/lib:/usr/lib:/lib:${LD_LIBRARY_PATH:-}
/root/akars/akars serve --listen 0.0.0.0:8080 --motor /dev/ttyS1 --arm /dev/ttyS2 --camera /dev/cvi-usb-camera0
```

AKARS Web 日志写入：

```text
/tmp/akars-web.log
```

查看日志：

```sh
cat /tmp/akars-web.log
```

## 9. 禁用自启动

如果 rootfs 中存在下面文件，StarryOS 会跳过 dropbear 和 AKARS Web 自启动：

```text
/etc/starry-disable-autostart
```

tgoskits 已提供标记文件：

```text
akars/starry-disable-autostart
```

写入 SD 第二分区：

```sh
cd /home/szy/work/robot/two-wheeled/tgoskits
mkdir -p /tmp/akars-sd-rootfs
sudo mount /dev/sdb2 /tmp/akars-sd-rootfs
sudo cp akars/starry-disable-autostart /tmp/akars-sd-rootfs/etc/starry-disable-autostart
sync
sudo umount /tmp/akars-sd-rootfs
```

恢复自启动：

```sh
mkdir -p /tmp/akars-sd-rootfs
sudo mount /dev/sdb2 /tmp/akars-sd-rootfs
sudo rm -f /tmp/akars-sd-rootfs/etc/starry-disable-autostart
sync
sudo umount /tmp/akars-sd-rootfs
```

## 10. 启动验证

SD 启动时，U-Boot 应出现：

```text
Boot from SD ...
## Loading kernel from FIT Image ...
Using 'config-cv1812cp_hd05085a_sd' configuration
```

StarryOS 启动后应出现：

```text
[wifi] SoftAP started
[init] dropbear ssh started pid=...
[init] akars web started pid=... log=/tmp/akars-web.log
```

手机连接 `PicoClaw-Car` 后打开：

```text
http://192.168.50.1:8080/
```

串口 shell 中可检查：

```sh
ps | grep -E 'dropbear|akars'
cat /tmp/akars-web.log
```

## 11. 常见问题

### ostool 能启动，SD 启动不行

优先确认 SD 第一分区使用的是正常 Wi-Fi 版 `fip.bin`，并且 `boot.sd` 是最新生成的：

```sh
lsblk -o NAME,FSTYPE,LABEL,MOUNTPOINTS
```

不要把不支持 Wi-Fi 的 FIP 或调试用 FIP 混入现场 SD。

### Wi-Fi 热点找不到

确认使用的是 Wi-Fi 配置构建：

```sh
cargo xtask starry build -c os/StarryOS/configs/board/licheerv-nano-sg2002-wifi.toml
```

同时确认 `boot.sd` 中打包的 DTB 是：

```text
os/StarryOS/configs/board/licheerv-nano-sg2002.dtb
```

### Web 打不开

在串口 shell 中检查：

```sh
ps | grep akars
cat /tmp/akars-web.log
ls -l /root/akars/akars
```

### SSH 连不上

确认 rootfs 里有 `dropbear`，并且启动日志没有报缺失：

```sh
which dropbear
ps | grep dropbear
```

如果密码错误，在串口 shell 执行：

```sh
passwd root
```
