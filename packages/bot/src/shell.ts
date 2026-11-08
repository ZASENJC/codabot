// bash 命令的自动审查：参照 Claude Code 与 Codex 的审批规则，只读且只涉及 Coda 工作区的命令直接执行，其他命令请主人授权。
// 这里宁可多问：误判为“需要授权”只多一张授权卡，误判为“只读”就会绕过授权。
// ACT: 只做保守的词法切分，不完整解析 shell；变量、命令替换、注释、反斜杠、子 shell、花括号和写文件的重定向一律请主人授权。
// git 会按仓库配置运行外部程序（fsmonitor、textconv 等），不自动放行。需要更细时再接入真正的 shell 解析器。

export type ShellReview = { allow: true } | { allow: false; reason: string };

type Word = { text: string; glob: boolean };
// 返回 true 表示这组参数仍是只读。
type ArgsCheck = (args: Word[]) => boolean;
const anyArgs: ArgsCheck = () => true;
const withoutFlag = (pattern: RegExp): ArgsCheck => args => !args.some(arg => pattern.test(arg.text));

// Map 而不是对象字面量：避免 constructor、__proto__ 之类的名字命中原型链。
const readOnlyCommands = new Map<string, ArgsCheck>([
  ...["ls", "pwd", "cat", "head", "tail", "wc", "grep", "egrep", "fgrep", "echo", "whoami", "which", "stat", "du", "df",
    "cut", "tr", "diff", "cmp", "basename", "dirname", "realpath", "uname", "nl", "true", "false"].map(name => [name, anyArgs] as const),
  ["rg", withoutFlag(/^--pre/)],
  // -R 会在每层目录写入 00Tree.html。
  ["tree", withoutFlag(/^-\w*[oR]/)],
  ["sort", withoutFlag(/^(-\w*o|--output|--compress)/)],
  ["find", withoutFlag(/^-(exec|execdir|ok|okdir|delete|fprint0?|fprintf|fls)$/)],
  // uniq 的第二个位置参数是输出文件：只在管道里当过滤器用（只带选项）时放行。
  ["uniq", args => args.every(arg => arg.text.startsWith("-") && arg.text !== "--")],
  // 不带参数、cd -、cd -- 都会离开当前目录。
  ["cd", args => args.length === 1 && !args[0]!.text.startsWith("-")],
]);

// 只放行丢弃输出与合并错误输出，且必须是完整的词。
const allowedRedirect = /(^|\s)(?:2>&1|[12]?>\s*\/dev\/null)(?=[\s;|&]|$)/g;

// 按 ; | & 换行切成多段命令，每段是去掉引号后的词；看不懂的写法返回 undefined。
function splitCommand(command: string): Word[][] | undefined {
  if (command.includes("\\")) return undefined;
  const source = command.replace(allowedRedirect, "$1");
  const segments: Word[][] = [[]];
  let word: Word | undefined;
  let quote: "'" | "\"" | undefined;
  const push = () => { if (word) segments.at(-1)!.push(word); word = undefined; };
  for (const char of source) {
    if (quote === "'" && char !== "'") { word!.text += char; continue; }
    if (char === "$" || char === "`") return undefined;
    if (quote === "\"" && char !== "\"") { word!.text += char; continue; }
    if (quote) { quote = undefined; continue; }
    if (char === "'" || char === "\"") { quote = char; word ??= { text: "", glob: false }; continue; }
    if ("<>(){}#".includes(char)) return undefined;
    if (char === "\n" || char === ";" || char === "|" || char === "&") { push(); segments.push([]); continue; }
    if (/\s/.test(char)) { push(); continue; }
    word ??= { text: "", glob: false };
    if ("*?[".includes(char)) word.glob = true;
    word.text += char;
  }
  if (quote) return undefined;
  push();
  return segments.filter(segment => segment.length);
}

// 绝对路径（含 --file=/x、-f/x）、任何位置的 ~ 与 .. 都可能走出工作区；以 . 开头的通配（如 .*）会匹配到 ..。
const outsidePath = /(?:^|=|^-\w+)\/|~|\.\.|^\.[^/]*[*?[]/;
// 通配展开出的文件名可能以 - 开头被当成选项（工作区里的文件 bot 自己就能建），只放行以普通字符开头的通配，例如 ./*.md、src/*.ts。
const unsafeGlob = /^[-*?[]/;
// 位于专属目录 cd-<uuid> 时，允许只读命令访问同级 ../shared、../assets 与其他 Coda 的 ../cd-<uuid> 目录。
const sharedSiblingPath = /^\.\.\/(?:shared|assets|cd-[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})(?:\/(?!\.\.(?:\/|$))[^~*?[]*)?$/i;

function outside(arg: Word) {
  if (sharedSiblingPath.test(arg.text)) return false;
  return (arg.text !== "/dev/null" && outsidePath.test(arg.text)) || (arg.glob && unsafeGlob.test(arg.text)) || arg.text.startsWith("--files0-from");
}

// 硬性禁止：参照 Hermes 的 hardline 清单，任何权限模式（含完全访问）都不执行，也不弹授权卡。
const hardline: [RegExp, string][] = [
  [/\brm\s+(-\S+\s+)*(\/|\/\*|~\/?|\$HOME\/?)(\s|$)/, "会删除根目录或主目录"],
  [/:\(\)\s*\{\s*:\s*\|\s*:\s*&\s*\}\s*;\s*:/, "是 fork 炸弹"],
  [/\bmkfs(\.\w+)?\b|\bdiskutil\s+(erase|partition|zero|secureErase)/i, "会格式化磁盘"],
  [/\bdd\b[^\n]*\bof=\/dev\/|>\s*\/dev\/(disk|sd|nvme|hd)/, "会直接写入磁盘设备"],
  [/\bchmod\s+(-\S+\s+)*[0-7]*777\s+\/(\s|$)|\bchown\s+-R\s+\S+\s+\/(\s|$)/, "会改动根目录权限"],
];

// 自动模式下仍要授权的危险命令：参照 Hermes 的危险命令清单与 Grok Bot 的建议，只拦删除覆盖、提权、改系统、对外发送与安装软件。
// ACT: 正则判断的是意图，不是沙箱；去掉引号和反斜杠后再匹配，挡住 r''m、\rm 这类简单变形。需要更准时再加模型审查（Hermes 的 smart 模式）。
const dangerous: [RegExp, string][] = [
  [/\b(rm|rmdir|unlink|shred|srm|trash)\b|\bfind\b[^|;&]*\s-delete\b|\bgit\s+clean\b/, "会删除文件"],
  [/\bgit\s+(reset\s+--hard|checkout\s+--|restore|stash\s+(drop|clear)|branch\s+-D|push|rebase|filter-branch)\b/, "会丢弃或推送 Git 改动"],
  [/\b(sudo|su|doas|pkexec)\b/, "会提权运行"],
  [/\b(chmod|chown|chgrp|chflags|xattr)\b/, "会修改文件权限"],
  [/\b(kill|killall|pkill|shutdown|reboot|halt|launchctl|systemctl|crontab|defaults\s+write|osascript|networksetup|scutil)\b/, "会改动系统或其他进程"],
  [/\b(curl|wget)\b[^|;&]*\|\s*(sudo\s+)?(ba|z|da)?sh\b|\|\s*(python3?|node|bun|perl|ruby)\b|\beval\b|\bbase64\s+(-d|--decode)/, "会运行下载或解码出来的代码"],
  // ssh-work 等带连字符的普通目录不是 ssh 命令。保留远程工具和 OpenSSH 辅助程序的审查。
  [/\b(?:ssh(?:-add|-agent|-copy-id|-keygen|-keyscan|-keysign|-pkcs11-helper|-sk-helper)?|scp|sftp|rsync(?:-ssl)?)(?![\w-])/i, "会连接远程服务器"],
  [/\b(nc|ncat|netcat|telnet|ftp)\b|\bcurl\b[^|;&]*\s(-d|-F|-T|--data\S*|--form|--upload-file|-X\s*(POST|PUT|DELETE|PATCH))\b/, "会向外发送数据"],
  [/\b(brew|apt|apt-get|yum|dnf|port|winget|choco|scoop)\s+(install|uninstall|remove|upgrade)|\b(npm|pnpm|yarn|bun)\s+[^|;&]*(-g|--global)\b|\bpip3?\s+install\b(?![^|;&]*--target)/, "会在系统里安装或卸载软件"],
  [/(^|[\s/~])\.(ssh|aws|gnupg|kube|docker|netrc|npmrc|pypirc|git-credentials)\b|\bKeychains?\b|\bid_(rsa|ed25519|ecdsa)\b|(^|[\s/])\.env(\.\w+)?(\s|$)|Login Data|Cookies/i, "会接触凭据或密钥"],
  [/(>{1,2}|\btee\s+(-a\s+)?)\s*(\/(?!dev\/null)|~|\.\.(?!\/shared(?:\/|\s|$)))|\b(mv|cp|ln|touch|mkdir|install)\b[^|;&]*\s(\/(?!dev\/null)|~|\.\.(?!\/shared(?:\/|\s|$)))\S*/, "会写入当前 Coda 目录或共享目录以外的位置"],
  [/(^|[\s;|&])(dd|mount|umount|fdisk|diskutil)\b/, "会操作磁盘"],
  [/\bdocker(-compose|\s+compose)?\s+(rm|rmi|kill|stop|restart|down|prune|system\s+prune|volume\s+rm|network\s+rm)\b/, "会停止或删除容器"],
  [/\b(drop\s+(table|database|schema)|truncate\s+table|delete\s+from|alter\s+table)\b/i, "会删改数据库"],
];

// ssh 带参数的选项；-o 的值里出现 *Command（ProxyCommand、LocalCommand 等）会在本机执行命令，不算单纯连接。
const sshArgOptions = new Set("BbcDEeFIiJLlmOopQRSWw");

// 命令里要连接的远程主机（ssh 的主机名、scp/rsync 的 host:path），去掉 user@；看不准时返回 undefined。
export function remoteHosts(command: string): string[] | undefined {
  const text = normalized(command);
  if (/command\s*=/i.test(text)) return undefined;
  const words = text.split(/[\s;|&()]+/).filter(Boolean);
  const hosts: string[] = [];
  for (let index = 0; index < words.length; index++) {
    const word = words[index]!;
    if (word === "ssh" || word === "sftp") {
      for (let next = index + 1; next < words.length; next++) {
        const token = words[next]!;
        if (!token.startsWith("-")) { hosts.push(token.replace(/^[^@]*@/, "")); index = next; break; }
        if (token.length === 2 && sshArgOptions.has(token[1]!)) next++;
      }
    } else if (word === "scp" || word === "rsync") {
      for (const token of words.slice(index + 1)) {
        const host = token.match(/^(?:[^@\s:/]+@)?([A-Za-z0-9][\w.-]*):/)?.[1];
        if (host) hosts.push(host);
      }
    }
  }
  return hosts.length ? [...new Set(hosts)] : undefined;
}

const normalized = (command: string) => command.replace(/["'\\]/g, "");

// 所有模式都先过这一关：命中硬性禁止时返回 blocked，宿主直接拒绝，不提供授权。
export function blockedShellCommand(command: string): string | undefined {
  const text = normalized(command);
  return hardline.find(([pattern]) => pattern.test(text))?.[1];
}

// 自动模式：没有命中危险清单就直接执行，包括在工作区里运行脚本和程序。
export function reviewShellDanger(command: string): ShellReview {
  const text = normalized(command);
  const reasons = [...new Set(dangerous.filter(([pattern]) => pattern.test(text)).map(([, reason]) => reason))];
  return reasons.length ? { allow: false, reason: reasons.slice(0, 2).join("，") } : { allow: true };
}

// 每次询问模式：只有确认只读且只涉及 Coda 工作区的命令直接执行。
export function reviewShellCommand(command: string): ShellReview {
  const segments = splitCommand(command);
  if (!segments) return { allow: false, reason: "命令里有变量、命令替换、注释、反斜杠、重定向或子 shell，无法确认只读" };
  const unsafe = [...new Set(segments.filter(([name, ...args]) => name!.glob || !readOnlyCommands.get(name!.text)?.(args)).map(([name]) => name!.text))];
  if (unsafe.length) return { allow: false, reason: `会运行 ${unsafe.slice(0, 3).join("、")}${unsafe.length > 3 ? " 等命令" : ""}，可能改动文件或系统` };
  if (segments.some(([, ...args]) => args.some(outside))) {
    return { allow: false, reason: "可能读取 Coda 工作区以外的文件，或通配展开成命令选项" };
  }
  return { allow: true };
}
