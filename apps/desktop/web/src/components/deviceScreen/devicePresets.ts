import type { DeviceKind } from "./deviceScreenApi";

type Preset = { label: string; width: number; height: number };

/**
 * 常见设备的屏幕尺寸，同类中尺寸不重复。
 * 手机、平板为竖拿时的逻辑尺寸，安卓按常见比例折算；电脑为系统默认的显示分辨率，MacBook 已扣除刘海。
 */
export const devicePresets: Record<DeviceKind, { label: string; items: Preset[] }[]> = {
  phone: [
    {
      label: "iPhone",
      items: [
        { label: "iPhone 18 Pro Max / 17 Pro Max / 16 Pro Max", width: 440, height: 956 },
        { label: "iPhone 18 Pro / 17 Pro / 17 / 16 Pro", width: 402, height: 874 },
        { label: "iPhone Air", width: 420, height: 912 },
        { label: "iPhone 16 Plus / 15 Pro Max / 15 Plus / 14 Pro Max", width: 430, height: 932 },
        { label: "iPhone 16 / 15 Pro / 15 / 14 Pro", width: 393, height: 852 },
        { label: "iPhone 17e / 16e / 14 / 13 / 12", width: 390, height: 844 },
        { label: "iPhone 14 Plus / 13 Pro Max / 12 Pro Max", width: 428, height: 926 },
        { label: "iPhone 13 mini / 12 mini / 11 Pro / X", width: 375, height: 812 },
        { label: "iPhone 11 / XR / 11 Pro Max", width: 414, height: 896 },
        { label: "iPhone SE / 8", width: 375, height: 667 },
      ],
    },
    {
      label: "安卓手机",
      items: [
        { label: "20:9（小米、OPPO、vivo、荣耀等）", width: 400, height: 889 },
        { label: "19.5:9（三星 Galaxy S 等）", width: 400, height: 867 },
        { label: "21:9（索尼、折叠屏外屏等）", width: 400, height: 933 },
        { label: "折叠屏内屏", width: 750, height: 832 },
      ],
    },
  ],
  tablet: [
    {
      label: "iPad",
      items: [
        { label: "iPad Pro 13 英寸（M4 / M5）", width: 1032, height: 1376 },
        { label: "iPad Pro 12.9 英寸 / Air 13 英寸", width: 1024, height: 1366 },
        { label: "iPad Pro 11 英寸（M4 / M5）", width: 834, height: 1210 },
        { label: "iPad Pro 11 英寸（M1 / M2）", width: 834, height: 1194 },
        { label: "iPad Air 11 英寸 / iPad（第 10 代、A16）", width: 820, height: 1180 },
        { label: "iPad（第 7 至 9 代）", width: 810, height: 1080 },
        { label: "iPad mini（第 6 代、A17 Pro）", width: 744, height: 1133 },
      ],
    },
    {
      label: "安卓平板",
      items: [
        { label: "16:10（三星、联想等）", width: 800, height: 1280 },
        { label: "3:2（华为、小米等）", width: 800, height: 1200 },
      ],
    },
  ],
  computer: [
    {
      label: "Mac",
      items: [
        { label: "MacBook Air 13 英寸（M2 及以后）", width: 1470, height: 923 },
        { label: "MacBook Air 15 英寸", width: 1710, height: 1074 },
        { label: "MacBook Pro 14 英寸", width: 1512, height: 949 },
        { label: "MacBook Pro 16 英寸", width: 1728, height: 1084 },
        { label: "MacBook Air 13 英寸（M1）", width: 1440, height: 900 },
      ],
    },
    {
      label: "通用",
      items: [
        { label: "1080P 显示器", width: 1920, height: 1080 },
        { label: "1080P 笔记本（缩放 125%）", width: 1536, height: 864 },
        { label: "16:10 显示器", width: 1920, height: 1200 },
        { label: "2.5K 笔记本（缩放 150%）", width: 1707, height: 1067 },
        { label: "2K 显示器", width: 2560, height: 1440 },
      ],
    },
  ],
};
