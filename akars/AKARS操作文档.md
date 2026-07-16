# AKARS 用户态操作文档

本文只说明板端 `akars` 用户态程序的功能和使用方法。StarryOS 构建、ostool 启动、`boot.sd` 制作和自启动配置见 `TGOSKITS_AKARS部署文档.md`。

## 1. 基本信息

小车热点地址：

```text
板端 IP: 192.168.50.1
Web 控制台: http://192.168.50.1:8080/
```

板端程序固定位置：

```text
/root/akars/akars
```

硬件设备约定：

```text
电机:   /dev/ttyS1
机械臂: /dev/ttyS2
摄像头: /dev/cvi-usb-camera0
```

`/dev/ttyS*` 由 StarryOS 根据设备树和串口驱动注册决定，`akars` 只是打开指定设备。电机实际接在 `/dev/ttyS1`，所以不要使用旧的错误串口配置。

## 2. Web 遥控

在 StarryOS shell 中执行：

```sh
cd /root/akars
export LD_LIBRARY_PATH=/root/AKA-00/lib:/root/akars/lib:${LD_LIBRARY_PATH:-}
./akars serve --listen 0.0.0.0:8080 --motor /dev/ttyS1 --arm /dev/ttyS2 --camera /dev/cvi-usb-camera0
```

看到下面日志表示 Web 服务已启动：

```text
[web] listening on http://0.0.0.0:8080
```

手机连接小车热点后打开：

```text
http://192.168.50.1:8080/
```

页面可完成：

- 控制底盘前进、后退、左转、右转、停止。
- 控制机械臂预备、抓取、释放、展示。
- 查看摄像头画面。
- 查看 motor、arm 连接状态。

第一次测试建议速度设置为 20 到 40。

## 3. 摄像头抓拍

```sh
cd /root/akars
export LD_LIBRARY_PATH=/root/AKA-00/lib:/root/akars/lib:${LD_LIBRARY_PATH:-}
./akars capture capture.jpg --camera /dev/cvi-usb-camera0 --warmup 30
```

成功后会在当前目录生成：

```text
capture.jpg
```

## 5. TPU 图片检测

假设模型在 `/root/akars/model/yolov8n_tennis_v2.cvimodel`：

```sh
cd /root/akars
export LD_LIBRARY_PATH=/root/AKA-00/lib:/root/akars/lib:${LD_LIBRARY_PATH:-}
./akars detect model/yolov8n_tennis_v2.cvimodel input.jpg --out result.jpg --classes 1 --conf 0.5 --iou 0.5
```

成功后会输出检测结果，并生成：

```text
result.jpg
```

## 6. 自主追球

先限制帧数做安全测试：

```sh
cd /root/akars
export LD_LIBRARY_PATH=/root/AKA-00/lib:/root/akars/lib:${LD_LIBRARY_PATH:-}
./akars model/yolov8n_tennis_v2.cvimodel --camera /dev/cvi-usb-camera0 --motor /dev/ttyS1 --arm /dev/ttyS2 --frames 20 --classes 1 --conf 0.5 --iou 0.5
```

确认识别、转向和机械臂动作正确后再连续运行：

```sh
cd /root/akars
export LD_LIBRARY_PATH=/root/AKA-00/lib:/root/akars/lib:${LD_LIBRARY_PATH:-}
./akars model/yolov8n_tennis_v2.cvimodel --camera /dev/cvi-usb-camera0 --motor /dev/ttyS1 --arm /dev/ttyS2 --classes 1 --conf 0.5 --iou 0.5
```

## 7. 板端检查

检查程序和资源：

```sh
ls -l /root/akars/akars
ls -l /root/akars/model/yolov8n_tennis_v2.cvimodel
ls -ld /root/AKA-00/lib /root/akars/lib 2>/dev/null
```

检查设备：

```sh
ls /dev/ttyS1 /dev/ttyS2 /dev/cvi-usb-camera0
```

TPU 功能还需要：

```sh
ls /dev/cvi-tpu0 /dev/ion
```

## 8. 常见问题

### 手机打不开网页

确认三件事：

```sh
ps | grep akars
curl http://127.0.0.1:8080/api/status
cat /tmp/akars-web.log 2>/dev/null
```

手机应连接 `PicoClaw-Car`，访问 `http://192.168.50.1:8080/`，不要访问 board server 地址 `10.3.10.60`。

### 电机不动

确认命令使用的是 `/dev/ttyS1`：

```sh
ls /dev/ttyS1
```

如果 `akars serve` 使用了错误串口，命令会发到错误设备，Web 可能能打开但车轮不动。

### 机械臂不动

确认机械臂串口存在：

```sh
ls /dev/ttyS2
```

### 摄像头无画面

先单独抓拍：

```sh
cd /root/akars
export LD_LIBRARY_PATH=/root/AKA-00/lib:/root/akars/lib:${LD_LIBRARY_PATH:-}
./akars capture capture.jpg --camera /dev/cvi-usb-camera0 --warmup 5
```

### shared library 缺失

运行前设置：

```sh
export LD_LIBRARY_PATH=/root/AKA-00/lib:/root/akars/lib:${LD_LIBRARY_PATH:-}
```

如果仍失败，检查缺失库是否在 `/root/AKA-00/lib` 或 `/root/akars/lib` 中。
