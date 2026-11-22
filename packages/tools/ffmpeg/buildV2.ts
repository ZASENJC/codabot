import { createToolConfig } from "@coda/tools-scaffold";

await createToolConfig({
  name: "ffmpeg",
  displayName: "FFmpeg 媒体处理",
  description: "使用本机 FFmpeg 处理工作区音视频、图片，并通过 FFprobe 查询媒体信息。",
  author: "Coda Bot",
  repository: "https://github.com/ZASENJC/codabot",
  entry: "src/v2.ts",
  outDir: "../../../build/toolsV2",
  capabilities: {
    fs: [{ root: "workspace", access: ["read", "write"] }],
    ffmpeg: true,
    asr: true,
  },
  prompt: `Before processing, use ffprobe as needed to get real media info, then call fluent methods in order via ffmpeg steps; use operation to run or query capabilities.
FFmpeg options and filters use native syntax and must pass the host allowlist and workspace checks. Unregistered options, code or network filters, script formats, playlists and concat list files are rejected; join with the concat method or filter. For drawtext use font= with a system font name, not fontfile; filtergraphs do not support quotes or escapes. The tool does not rewrite output locations and sets no processing timeout. Choose the output location per the user's request and use a new file name unless the user asks to overwrite.
Before composing fixed-length audio/video, confirm real stream info with ffprobe and derive a finite positive duration T (seconds) for each segment and the final output from the user's request and the timeline after trimming and speed changes; never guess durations. Set duration(T) or outputOptions -t T on every fixed-length output; this is media duration, not a processing timeout. Looped images, looped audio and silence sources also need an explicit end condition.
To pad with silence to a fixed length, use apad=whole_dur=T,atrim=duration=T,asetpts=PTS-STARTPTS with T replaced by that segment's target seconds; whole_dur only pads short audio, atrim cuts long audio. Before concat, every audio and video segment must have a finite, aligned duration and reset timestamps; never let an unbounded apad block later segments, and never rely on -shortest alone to terminate.
Explicit paths and files referenced in filters, arguments and media lists must be inside the current workspace. Wait for successful execution before delivering; a declared output path is not a generated file. If FFmpeg is not ready, tell the user to configure it in plugin management.`,
  configRules: [],
}, import.meta.url);
