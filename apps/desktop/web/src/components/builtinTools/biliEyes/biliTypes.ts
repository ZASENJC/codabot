export type BiliLoginStatus = {
  phase: "guest" | "ready" | "expired" | "waitingScan" | "waitingConfirm";
  account?: { mid: number; name: string };
  loginId?: string;
  qrUrl?: string;
};

export type BiliEyesConfig = {
  cookie: string;
  userAgent: string;
  defaultCount: number;
  maxDanmaku: number;
};

export type BiliSearchOrder = "totalrank" | "click" | "pubdate" | "dm" | "stow";

export type BiliVideoCardItem = {
  bvid: string;
  aid: number;
  title: string;
  author: string;
  mid: number;
  duration: number | string;
  view: number;
  danmaku: number;
  like: number | null;
  pubdate: number;
  pic: string;
  desc?: string;
  rcmdReason?: string;
};

export type BiliPageItem = {
  page: number;
  cid: number;
  part: string;
  duration: number;
};

export type BiliCommentSummary = {
  rpid: number | string;
  user: string;
  mid: number;
  like: number;
  rcount: number;
  ctime: number;
  content: string;
  subReplies?: Array<{
    user: string;
    like: number;
    content: string;
  }>;
};

export type BiliVideoDetailResult = {
  bvid: string;
  aid: number;
  cid: number;
  pageNumber: number;
  title: string;
  desc: string;
  pubdate: number;
  duration: number;
  pic: string;
  tname: string;
  copyright: number;
  owner: {
    mid: number;
    name: string;
    face: string;
  };
  stat: {
    view: number;
    danmaku: number;
    reply: number;
    favorite: number;
    coin: number;
    share: number;
    like: number;
  };
  pages: BiliPageItem[];
  tags: string[];
  topComments: BiliCommentSummary[];
};

export type BiliDanmakuEntry = {
  time: number;
  timeFormatted: string;
  mode: number;
  size: number;
  color: number;
  timestamp: number;
  uidHash: string;
  dmid: string;
  text: string;
};

export type BiliDanmakuHotspot = {
  startTime: number;
  endTime: number;
  rangeFormatted: string;
  count: number;
  sampleTexts: string[];
};

export type BiliDanmakuAnalysis = {
  cid: number;
  totalCount: number;
  sampledCount: number;
  hotspots: BiliDanmakuHotspot[];
  topPhrases: Array<{
    text: string;
    count: number;
    firstTimeFormatted: string;
  }>;
  items: BiliDanmakuEntry[];
};

export type BiliSubtitleCue = {
  from: number;
  to: number;
  fromFormatted: string;
  toFormatted: string;
  content: string;
};

export type BiliSubtitleTrackInfo = {
  lan: string;
  lanDoc: string;
  aiStatus: number;
  aiType: number;
  subtitleUrl: string;
};

export type BiliSubtitleResult = {
  bvid: string;
  aid: number;
  cid: number;
  title: string;
  availableTracks: BiliSubtitleTrackInfo[];
  selectedTrack: BiliSubtitleTrackInfo | null;
  totalCues: number;
  cues: BiliSubtitleCue[];
  formattedTranscript: string;
  note?: string;
};

export type BiliWatchFramesResult = {
  bvid: string;
  aid: number;
  cid: number;
  title: string;
  duration: number;
  coverWorkspacePath: string | null;
  frameWorkspacePaths: string[];
  timestampsSec: number[];
  streamSource: string;
  note?: string;
};
