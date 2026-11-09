// 形象头像的发色与眼睛位置。头像 SVG 只画头发和脸，眼睛由 botAvatar 按表情另画在同一 320×320 坐标里，
// 位置按每张脸露出的皮肤区域测得（两眼中心，统一向右倾 8°）；发色用来给卡面铺一层淡色。
export type AvatarFace = { color: string; eyes: [[number, number], [number, number]] };

export const avatarFaces: Record<string, AvatarFace> = {
  codaAvatar: { color: "#D3D2D7", eyes: [[85.0, 229.5], [149.0, 238.5]] },
  creamYellowShortHair: { color: "#ECDDB8", eyes: [[89.4, 233.1], [159.6, 242.9]] },
  fishMaid: { color: "#6774B0", eyes: [[84.3, 243.1], [153.7, 252.9]] },
  iceBlueSideBraid: { color: "#BBDEE1", eyes: [[87.3, 231.3], [154.7, 240.7]] },
  lavenderPonytail: { color: "#D4C6EE", eyes: [[86.7, 227.3], [153.3, 236.7]] },
  lilacSingleBun: { color: "#E0C0D8", eyes: [[86.4, 223.4], [152.6, 232.6]] },
  mintDoubleBuns: { color: "#C6E4DA", eyes: [[88.2, 237.2], [156.8, 246.8]] },
  peachHimeCut: { color: "#F3CDC0", eyes: [[83.5, 225.6], [145.5, 234.4]] },
  periwinkleLowTwintails: { color: "#C3CBED", eyes: [[86.7, 229.3], [153.3, 238.7]] },
  pinkShortHair: { color: "#ECC2D1", eyes: [[85.0, 235.5], [149.0, 244.5]] },
  silverBlueCurlyHair: { color: "#CAD6E9", eyes: [[87.6, 233.2], [155.4, 242.8]] },
  skyBlueWavyHair: { color: "#C0D7F0", eyes: [[89.1, 225.1], [158.9, 234.9]] },
};
