import ffmpeg from "@renmu/fluent-ffmpeg";
import { lstatSync, realpathSync, statSync } from "@coda/file";
import { dirname, isAbsolute, join, parse, relative, resolve, sep } from "node:path";
import type { Readable } from "node:stream";
import { validateArguments } from "./arguments";
import { executionEnvironment, probe } from "./probe";

type FfmpegInternals = ffmpeg.FfmpegCommand & {
  options: ffmpeg.FfmpegCommandOptions;
  _inputs: { source: string | Readable }[];
  _outputs: { target?: string | NodeJS.WritableStream }[];
  _currentOutput?: FfmpegInternals["_outputs"][number];
  _getFfprobePath(callback: (error: Error | null, path: string) => void): void;
  _spawnFfmpeg(args: string[], options: unknown, ...callbacks: unknown[]): void;
};

const native = ffmpeg.prototype as FfmpegInternals;

/** 原生 fluent 工厂；路径与最终参数均受工作区边界约束，不修改库的全局原型。 */
export function createFfmpeg(directory: string, signal?: AbortSignal): typeof ffmpeg {
  const root = realpathSync(directory);
  if (!statSync(root).isDirectory()) throw new Error("FFmpeg 工作区必须是目录");

  function assertWithin(path: string) {
    const offset = relative(root, path);
    if (offset === ".." || offset.startsWith(`..${sep}`) || isAbsolute(offset)) {
      throw Object.assign(new Error("FFmpeg 只能操作当前工作区内的文件"), { status: 403 });
    }
  }

  function resolvePath(path: string, folder = false): string {
    if (!path || /[\x00-\x1f]/.test(path) || (/^[a-z][a-z\d+.-]*:/i.test(path) && !/^[a-z]:[\\/]/i.test(path))) {
      throw new Error("FFmpeg 文件路径无效，不能使用协议或设备路径");
    }
    // 先按真实路径解析，再判断边界；工作区自身可能通过符号链接别名访问（如 macOS /tmp）。
    const target = resolve(root, path);
    if (process.platform === "win32" && target.slice(parse(target).root.length).split(/[\\/]/).some(part =>
      /[:<>"|?*]|[. ]$/.test(part) || /^(con|prn|aux|nul|com[1-9]|lpt[1-9])(?:\.|$)/i.test(part))) {
      throw new Error("FFmpeg 文件路径无效");
    }
    let parent = target;
    while (true) {
      try {
        const actual = resolve(realpathSync(parent), relative(parent, target));
        assertWithin(actual);
        if (!folder && actual === root) throw new Error("FFmpeg 文件路径不能是工作区根目录");
        return actual;
      } catch (error) {
        if ((error as NodeJS.ErrnoException).code !== "ENOENT") throw error;
        // 悬空链接不能当作普通的待创建文件，缺失父目录则继续检查最近的已有祖先。
        if (lstatSync(parent, { throwIfNoEntry: false })?.isSymbolicLink()) throw new Error("FFmpeg 不能操作悬空符号链接");
        const ancestor = dirname(parent);
        if (ancestor === parent) throw error;
        parent = ancestor;
      }
    }
  }

  function fileArgument<T>(value: T): T {
    if (typeof value === "string") return resolvePath(value) as T;
    if (value && typeof value === "object" && "path" in value) {
      const path = value.path;
      if (typeof path === "string" || Buffer.isBuffer(path)) resolvePath(String(path));
    }
    return value;
  }

  function checkFiles(command: FfmpegInternals) {
    command.options.cwd = resolvePath(command.options.cwd ?? root, true);
    for (const input of command._inputs) fileArgument(input.source);
    for (const output of command._outputs) fileArgument(output.target);
  }

  // ACT: 最终 argv 与 FFprobe 独立入口均按白名单检查；不支持未登记的隐式 I/O，仍不是操作系统进程沙箱。
  const proto = Object.create(native) as FfmpegInternals;
  proto.input = proto.addInput = proto.mergeAdd = function(source) {
    return native.input.call(this, fileArgument(source));
  };
  proto.output = proto.addOutput = function(target, options) {
    return native.output.call(this, fileArgument(target), options);
  };
  proto.clone = function() {
    // ACT: fluent 2.3.3 已设置输出时 clone.output() 会抛错；用空输出保留原生“不复制输出”的语义。
    const source = Object.create(this) as FfmpegInternals;
    if (this._outputs[0] && "target" in this._outputs[0]) {
      const empty = factory() as FfmpegInternals;
      source._outputs = empty._outputs;
      source._currentOutput = empty._currentOutput;
    }
    return Object.setPrototypeOf(native.clone.call(source), proto);
  };
  proto._getArguments = function() {
    checkFiles(this);
    return validateArguments(native._getArguments.call(this), {
      inputs: this._inputs.map(input => typeof input.source === "string" ? input.source : "pipe:0"),
      outputs: this._outputs.flatMap(output => output.target ? [typeof output.target === "string" ? output.target : "pipe:1"] : []),
      cwd: this.options.cwd!, root, resolvePath,
    });
  };
  proto.run = function() {
    // recipes 会在异步探测回调里调用 run；校验失败也必须经 error 事件结束，不能从回调直接抛出。
    try { this._getArguments(); }
    catch (error) {
      queueMicrotask(() => this.emit("error", error));
      return this;
    }
    return native.run.call(this);
  };
  proto._spawnFfmpeg = function(args, options, ...callbacks) {
    if (typeof options === "function") {
      Reflect.apply(native._spawnFfmpeg, this, [args, { env: executionEnvironment() }, options, ...callbacks]);
    } else {
      Reflect.apply(native._spawnFfmpeg, this, [args, { ...(options as object), env: executionEnvironment() }, ...callbacks]);
    }
  };
  proto.ffprobe = function(...args: unknown[]) {
    try { checkFiles(this); }
    catch (error) {
      const callback = args.at(-1);
      if (typeof callback !== "function") throw error;
      callback(error);
      return;
    }
    probe(this, args, resolvePath, this.options.cwd!, root, signal);
  };
  proto.screenshots = proto.screenshot = proto.takeScreenshots = proto.thumbnail = proto.thumbnails = function(config, folder) {
    const settings = typeof config === "number" ? { count: config } : { ...(config || { count: 1 }) };
    settings.folder = resolvePath(settings.folder ?? folder ?? root, true);
    resolvePath(join(settings.folder, settings.filename || "tn.png"));
    return native.screenshots.call(this, settings);
  };
  proto.concat = proto.concatenate = proto.mergeToFile = function(target, options?: string | { end?: boolean }) {
    return Reflect.apply(native.concat, this, [fileArgument(target), options]);
  };
  proto.preset = proto.usingPreset = function(preset) {
    if (typeof preset !== "function") throw new Error("FFmpeg 不允许从文件加载可执行预设，请使用宿主预设函数");
    return native.preset.call(this, preset);
  };

  const factory = function(input?: string | Readable | ffmpeg.FfmpegCommandOptions, options?: ffmpeg.FfmpegCommandOptions) {
    const settings = typeof input === "object" && input && !("readable" in input)
      ? { ...input } : { ...options, source: input as string | Readable | undefined };
    settings.cwd = resolvePath(settings.cwd ?? root, true);
    return Reflect.construct(ffmpeg, [settings], factory);
  } as typeof ffmpeg;
  Object.setPrototypeOf(factory, ffmpeg);
  factory.prototype = proto;
  factory.ffprobe = function(file: string, ...args: unknown[]) {
    const command = factory(file);
    Reflect.apply(command.ffprobe, command, args);
  };
  // 静态能力查询在原生实现里会新建原始命令，绕过本工厂的子进程环境；改为经本工厂实例执行。
  const factoryStatics = factory as unknown as Record<string, (...args: unknown[]) => unknown>;
  for (const method of ["availableFilters", "getAvailableFilters", "availableCodecs", "getAvailableCodecs",
    "availableEncoders", "getAvailableEncoders", "availableFormats", "getAvailableFormats"] as const) {
    factoryStatics[method] = (...args: unknown[]) => {
      const command = factory() as unknown as Record<string, (...args: unknown[]) => unknown>;
      return Reflect.apply(command[method]!, command, args);
    };
  }
  return factory;
}
