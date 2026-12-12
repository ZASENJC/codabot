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

// 绝对路径（含 --file=/x、-f/x）、盘符路径（C:/x、--file=C:/x）、任何位置的 ~ 与 .. 都可能走出工作区；以 . 开头的通配（如 .*）会匹配到 ..。
const outsidePath = /(?:^|=|^-\w+)\/|(?:^|=)[A-Za-z]:|^-\w*[A-Za-z]:\/|~|\.\.|^\.[^/]*[*?[]/;
// 通配展开出的文件名可能以 - 开头被当成选项（工作区里的文件 bot 自己就能建），只放行以普通字符开头的通配，例如 ./*.md、src/*.ts。
const unsafeGlob = /^[-*?[]/;
// 位于专属目录 cd-<uuid> 时，允许只读命令访问同级 ../shared、../assets 与其他 Coda 的 ../cd-<uuid> 目录。
const sharedSiblingPath = /^\.\.\/(?:shared|assets|cd-[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})(?:\/(?!\.\.(?:\/|$))[^~*?[]*)?$/i;

function normalizeWorkspacePrefix(workspace?: string): string | undefined {
  const cleaned = workspace?.trim().replaceAll("\\", "/").replace(/\/+$/, "");
  return cleaned || undefined;
}

function normalizeWslUnc(prefix: string): string {
  return prefix.replace(/^\/\/wsl\$\//i, "//wsl.localhost/");
}

function wslLinuxWorkspacePrefix(workspace?: string): string | undefined {
  const cleaned = normalizeWorkspacePrefix(workspace);
  if (!cleaned) return undefined;
  const match = /^\/\/(?:wsl\.localhost|wsl\$)\/[^/]+(\/.*)?$/i.exec(cleaned);
  if (!match) return undefined;
  return match[1] || "/";
}

function isInsideBoundWorkspace(rawPath: string, workspace?: string): boolean {
  const rawPrefix = normalizeWorkspacePrefix(workspace);
  if (!rawPrefix) return false;
  const prefix = normalizeWslUnc(rawPrefix);
  let value = rawPath.replace(/^(?:--\w[\w-]*=|-\w)/, "").replaceAll("\\", "/");
  if (value.length > 1) value = value.replace(/\/+$/, "");
  if (!value || value.includes("~") || /(?:^|\/)\.\.(?:\/|$)/.test(value)) return false;

  const isWindowsOrUnc = /^[a-z]:\//i.test(prefix) || prefix.startsWith("//");
  if (isWindowsOrUnc) {
    const normalizedValue = normalizeWslUnc(value).toLowerCase();
    const normalizedPrefix = prefix.toLowerCase();
    if (normalizedValue === normalizedPrefix || normalizedValue.startsWith(`${normalizedPrefix}/`)) {
      return true;
    }
  } else if (value === prefix || value.startsWith(`${prefix}/`)) {
    return true;
  }

  const wslLinux = wslLinuxWorkspacePrefix(workspace);
  if (wslLinux && wslLinux !== "/" && (value === wslLinux || value.startsWith(`${wslLinux}/`))) {
    return true;
  }
  return false;
}

function applyMaskPattern(
  input: string,
  patternBody: string,
  caseInsensitive: boolean,
  acceptSlashOrBackslash: boolean,
): string {
  const flags = caseInsensitive ? "gi" : "g";
  const sepPattern = acceptSlashOrBackslash
    ? String.raw`(?:[/\\][^\s|;&<>()'"` + "`" + String.raw`]*)?`
    : String.raw`(?:\/[^\s|;&<>()'"` + "`" + String.raw`]*)?`;
  const pattern = new RegExp(
    String.raw`(^|[\s=])(${patternBody}${sepPattern})(?=[\s|;&<>)]|$)`,
    flags,
  );
  return input.replace(pattern, (full, lead: string, candidate: string) =>
    /(?:^|[\\/])\.\.(?:[\\/]|$)|[~`$%]/.test(candidate) ? full : `${lead}workspaceTarget`,
  );
}

function maskBoundWorkspacePaths(text: string, workspace?: string): string {
  const prefix = normalizeWorkspacePrefix(workspace);
  if (!prefix) return text;
  const isWindowsOrUnc = /^[a-z]:\//i.test(prefix) || prefix.startsWith("//");
  const wslMatch = /^\/\/(?:wsl\.localhost|wsl\$)\/(.+)$/i.exec(prefix);
  const patternBody = wslMatch
    ? String.raw`[/\\][/\\](?:wsl\.localhost|wsl\$)[/\\]${wslMatch[1].replace(/[.*+?^${}()|[\]\\]/g, "\\$&").replaceAll("/", "[/\\\\]")}`
    : isWindowsOrUnc
      ? prefix.replace(/[.*+?^${}()|[\]\\]/g, "\\$&").replaceAll("/", "[/\\\\]")
      : prefix.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

  let out = applyMaskPattern(text, patternBody, isWindowsOrUnc, isWindowsOrUnc);
  const wslLinux = wslLinuxWorkspacePrefix(workspace);
  if (wslLinux && wslLinux !== "/") {
    out = applyMaskPattern(
      out,
      wslLinux.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"),
      false,
      false,
    );
  }
  return out;
}

function outside(arg: Word, workspace?: string) {
  if (sharedSiblingPath.test(arg.text) || isInsideBoundWorkspace(arg.text, workspace)) return false;
  return (arg.text !== "/dev/null" && outsidePath.test(arg.text)) || (arg.glob && unsafeGlob.test(arg.text)) || arg.text.startsWith("--files0-from");
}

// 硬性禁止：参照 Hermes 的 hardline 清单，任何权限模式（含完全访问）都不执行，也不弹授权卡。
const hardline: [RegExp, string][] = [
  [/\brm\s+(-\S+\s+)*(\/|\/\*|~\/?|\$HOME\/?)(\s|$)/, "会删除根目录或主目录"],
  // 盘符根目录（C:/、Git Bash 的 /c/、WSL 的 /mnt/c/）与主目录变量。
  [/\brm\s+(-\S+\s+)*([a-z]:\/?\*?|\/(mnt\/|cygdrive\/)?[a-z]\/?\*?|\$\{?(HOME|USERPROFILE)\}?\/?)(\s|$)/i, "会删除根目录或主目录"],
  // rd、del 只在命令位置算，避开提交说明等文字里的 del a: 这类片段；硬性禁止不能授权，误判代价高。
  [/((^\s*|[;&|(]\s*|\/[ck]\s+|-c(ommand)?\s+)(rd|rmdir|del|erase)|\bremove-item)\s+((-\S+|\/[a-z])\s+)*([a-z]:\/?(\*(\.\*)?)?|~\/?|\$HOME\/?|\$env:USERPROFILE\/?|%USERPROFILE%\/?)(\s|$)/im, "会删除根目录或主目录"],
  [/:\(\)\s*\{\s*:\s*\|\s*:\s*&\s*\}\s*;\s*:/, "是 fork 炸弹"],
  [/\bmkfs(\.\w+)?\b|\bdiskutil\s+(erase|partition|zero|secureErase)|(^\s*|[;&|(]\s*|\/[ck]\s+|-c(ommand)?\s+)format(\.com)?\s+(\/\S+\s+)*[a-z]:(\s|$)|\b(format-volume|clear-disk|initialize-disk)\b/im, "会格式化磁盘"],
  [/\bdd\b[^\n]*\bof=\/dev\/|>\s*\/dev\/(disk|sd|nvme|hd)|(\bof=|>\s*)\S*physicaldrive\d/i, "会直接写入磁盘设备"],
  [/\bchmod\s+(-\S+\s+)*[0-7]*777\s+\/(\s|$)|\bchown\s+-R\s+\S+\s+\/(\s|$)/, "会改动根目录权限"],
  [/\b(takeown|icacls|cacls)\b[^\n|;&]*\s[a-z]:\/?(\s|$)/i, "会改动根目录权限"],
  [/\b(?:curl|wget|xh|http|fetch|urllib|axios|invoke-restmethod|invoke-webrequest|irm|iwr|python[\d.]*|py|node|nodejs|bun|deno|perl|ruby|php|powershell|pwsh)\b[\s\S]*\/api\/(?:tools|nodes|ext|skills|agents)\/(?:install|uninstall|save|create|move|order|setEnabled|connect)\b/i, "会通过本机接口改动或卸载插件"],
];

// 工作区以外的位置：绝对路径、盘符路径、~、..（共享目录除外），以及指向主目录或系统目录的环境变量。
const outsideTarget = String.raw`(?:\/(?!dev\/null)|[a-z]:\/|~|\.\.(?!\/shared(?:\/|\s|$))|\$\{?(?:HOME|USERPROFILE|APPDATA|LOCALAPPDATA|TEMP|TMP|TMPDIR|PROGRAMFILES|PROGRAMDATA|SYSTEMROOT|WINDIR)\b|\$env:|%\w+%)`;

const outsideWriteRule: [RegExp, string, string] = [
  new RegExp(String.raw`(>{1,2}|\btee\s+(-a\s+)?)\s*${outsideTarget}|\b(mv|cp|ln|touch|mkdir|install|copy|move|xcopy|robocopy|mklink)\b[^|;&]*\s${outsideTarget}`, "i"),
  "会写入当前工作区或共享目录以外的位置",
  "shell.outsideWrite",
];

// 自动模式下仍要授权的危险命令：参照 Hermes 的危险命令清单与 Grok Bot 的建议，只拦删除覆盖、提权、改系统、对外发送与安装软件。
// ACT: 正则判断的是意图，不是沙箱；去掉引号和反斜杠后再匹配，挡住 r''m、\rm 这类简单变形。需要更准时再加模型审查（Hermes 的 smart 模式）。
// 内联代码要问，但先写成脚本文件再运行仍按“在工作区里运行脚本”直接执行；要严格把关用「每次询问」。
// 第三项是稳定的风险编码，权限连接器的任务卡授权按它匹配（docs/imConnectorDesign.md §5.3）：改原因文字不影响已批准的授权，编码只增不改。
const dangerous: [RegExp, string, string][] = [
  [/\b(rm|rmdir|unlink|shred|srm|trash)\b|\bfind\b[^|;&]*\s-delete\b|\bgit\s+clean\b/, "会删除文件", "shell.delete"],
  // rd、del 只在命令位置算删除，避开 ls -rd 这类选项。
  [/(^\s*|[;&|(]\s*|\/[ck]\s+)(rd|del|erase)\b|\b(remove-item|clear-content|clear-recyclebin)\b/im, "会删除文件", "shell.delete"],
  [/\bgit\s+(reset\s+--hard|checkout\s+--|restore|stash\s+(drop|clear)|branch\s+-D|push|rebase|filter-branch)\b/, "会丢弃或推送 Git 改动", "shell.git"],
  [/\b(sudo|su|doas|pkexec)\b/, "会提权运行", "shell.elevate"],
  [/\b(runas|gsudo)\b|-verb\s+runas\b/i, "会提权运行", "shell.elevate"],
  [/\b(chmod|chown|chgrp|chflags|xattr)\b/, "会修改文件权限", "shell.permission"],
  [/\b(icacls|cacls|takeown|attrib|set-acl)\b/i, "会修改文件权限", "shell.permission"],
  [/\b(kill|killall|pkill|shutdown|reboot|halt|launchctl|systemctl|crontab|defaults\s+write|osascript|networksetup|scutil)\b/, "会改动系统或其他进程", "shell.system"],
  [/\b(taskkill|tskill|schtasks|bcdedit|wmic|netsh|setx|regedit|stop-process|stop-service|restart-computer|stop-computer|set-executionpolicy)\b|\breg(\.exe)?\s+(add|delete|import|restore|load|unload|copy)\b|\bsc(\.exe)?\s+(stop|start|delete|config|create)\b|\bnet1?\s+(stop|start|user|localgroup|share|use)\b/i, "会改动系统或其他进程", "shell.system"],
  [/\b(curl|wget)\b[^|;&]*\|\s*(sudo\s+)?(ba|z|da)?sh\b|\|\s*(python3?|node|bun|perl|ruby)\b|\beval\b|\bbase64\s+(-d|--decode)/, "会运行下载或解码出来的代码", "shell.remoteCode"],
  // 内联代码不是 shell 写法，上面的清单看不懂：python -c、node -e、perl -e、heredoc 喂给解释器，以及不带 -File 的 PowerShell。
  [/\bpython[\d.]*(\.exe)?\s+(-[WX]\s+\S+\s+|-\S+\s+)*-\w*c\b|(^|[\s;|&(])py(\.exe)?\s+(-\S+\s+)*-\w*c\b|\b(node|nodejs|bun|deno)(\.exe)?\s+(-r\s+\S+\s+|-\S+\s+)*(-[ep]{1,2}\b|--eval\b|--print\b|eval\s)/i, "会运行命令里内联的代码", "shell.inlineCode"],
  [/\b(perl|ruby)\s+(-\S+\s+)*-\w*e\b|\bphp\s+(-\S+\s+)*-r\b|\b(lua[\d.]*|rscript)\s+(-\S+\s+)*-e\b|\b(python[\d.]*|node|nodejs|bun|deno|perl|ruby|php)\b[^|;&\n]*<</i, "会运行命令里内联的代码", "shell.inlineCode"],
  [/\b(powershell|pwsh)(\.exe)?(?![\w-])(?![^|;&\n]*\s-file\b)/i, "会运行命令里内联的代码", "shell.inlineCode"],
  // ssh-work 等带连字符的普通目录不是 ssh 命令。保留远程工具和 OpenSSH 辅助程序的审查。
  [/\b(?:ssh(?:-add|-agent|-copy-id|-keygen|-keyscan|-keysign|-pkcs11-helper|-sk-helper)?|scp|sftp|rsync(?:-ssl)?)(?![\w-])/i, "会连接远程服务器", "shell.remote"],
  [/\b(nc|ncat|netcat|telnet|ftp)\b|\bcurl\b[^|;&]*\s(-d|-F|-T|--data\S*|--form|--upload-file|-X\s*(POST|PUT|DELETE|PATCH))\b/, "会向外发送数据", "shell.send"],
  [/\b(brew|apt|apt-get|yum|dnf|port|winget|choco|scoop)\s+(install|uninstall|remove|upgrade)|\b(npm|pnpm|yarn|bun)\s+[^|;&]*(-g|--global)\b|\bpip3?\s+install\b(?![^|;&]*--target)|\bmsiexec\b/, "会在系统里安装或卸载软件", "shell.install"],
  [/(^|[\s/~])\.(ssh|aws|gnupg|kube|docker|netrc|npmrc|pypirc|git-credentials)\b|\bKeychains?\b|\bid_(rsa|ed25519|ecdsa)\b|(^|[\s/])\.env(\.\w+)?(\s|$)|Login Data|Cookies/i, "会接触凭据或密钥", "shell.secret"],
  outsideWriteRule,
  [/(^|[\s;|&])(dd|mount|umount|fdisk|diskutil|diskpart)\b/, "会操作磁盘", "shell.disk"],
  [/\bdocker(-compose|\s+compose)?\s+(rm|rmi|kill|stop|restart|down|prune|system\s+prune|volume\s+rm|network\s+rm)\b/, "会停止或删除容器", "shell.container"],
  [/\b(drop\s+(table|database|schema)|truncate\s+table|delete\s+from|alter\s+table)\b/i, "会删改数据库", "shell.database"],
];

// 远程联调「智能允许」的底线（harnessRemoteLinkDesign §16.3）：命中这几类时判断模型也不能放行，一律请主人确认。
// 与上面清单里的原因文字逐字对应，改原因时同步这里。
export const linkFloorReasons: ReadonlySet<string> = new Set(["会提权运行", "会接触凭据或密钥", "会运行下载或解码出来的代码", "会操作磁盘"]);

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
// 反斜杠既是转义也是 Windows 路径分隔符：两种读法都匹配，C:\Users\me 才不会被读成 C:Usersme。
// 第二种读法只把后面紧跟路径字符的反斜杠换成 /，\; 与空格前的转义照旧去掉。
const readings = (command: string) => [
  normalized(command),
  command
    .replace(/["']/g, "")
    .replace(/(^|[\s=;|&\(<>\n])\\{2,}(?=[a-z0-9])/gi, "$1//")
    .replace(/\\+(?=[\w.*~$%{-])/g, "/")
    .replace(/(?<=[a-z]:)\\+/gi, "/")
    .replace(/\\/g, ""),
];

const deletionCommands = new Set(["rm", "rmdir", "unlink", "shred", "srm", "trash", "rd", "del", "erase", "remove-item", "ri"]);
const deletionSyntax = /\b(rm|rmdir|unlink|shred|srm|trash|rd|del|erase|remove-item|ri)(\.exe)?\b|\bfind\b[^;|\n]*\s-delete\b/i;
const personalDirectories = /^(desktop|documents|downloads|pictures|music|videos|library|appdata)$/i;

function cleanDeletionPath(path: string): string {
  // Git Bash、WSL 与 Cygwin 的盘符挂载写法统一为 C:/，并保留 UNC 双斜杠前缀以便和宿主主目录/WSL 路径比较。
  path = path.replaceAll("\\", "/").replace(/^\/(?:mnt\/|cygdrive\/)?([a-z])(?=\/|$)/i, "$1:");
  const parts: string[] = [];
  for (const part of path.split("/")) {
    if (!part || part === ".") continue;
    if (part === ".." && parts.length && parts.at(-1) !== "..") parts.pop();
    else parts.push(part);
  }
  const prefix = path.startsWith("//") ? "//" : path.startsWith("/") ? "/" : "";
  return `${prefix}${parts.join("/")}`.replace(/^\/\/wsl\$(?=\/|$)/i, "//wsl.localhost");
}

function protectedDeletionTarget(raw: string, home?: string): boolean {
  // 只去掉末尾的通配段，不把 ~/project/*.tmp 当成删除整个主目录。
  const path = cleanDeletionPath(raw).replace(/\/(?:\*|\*\.\*|\.[*?])$/, "").replace(/\/$/, "").toLowerCase();
  const effectivePath = path.replace(/^\/\/(?:wsl\.localhost|wsl\$)\/[^/]+/, "");
  if (!path || !effectivePath || /^~[^/]*$/.test(path) || /^[a-z]:$/.test(path) || /^\/(?:mnt\/|cygdrive\/)?[a-z]$/.test(path)) return true;
  if (/^\/(users|home)(?:\/[^/]+)?$/.test(effectivePath) || /^[a-z]:\/users(?:\/[^/]+)?$/.test(path)) return true;
  const match = effectivePath.match(/^(?:~[^/]*|\/(?:users|home)\/[^/]+|[a-z]:\/users\/[^/]+)\/([^/]+)$/);
  if (match && personalDirectories.test(match[1]!)) return true;
  const actualHome = home && cleanDeletionPath(home).replace(/\/$/, "").toLowerCase();
  return Boolean(actualHome && (path === actualHome || (path.startsWith(`${actualHome}/`) && personalDirectories.test(path.slice(actualHome.length + 1)))));
}

function deletionRisk(command: string, home?: string, workspace?: string): { blocked?: string; uncertain: boolean } {
  // ACT: 词法检查是尽力拦截，不是 shell 沙箱；不求值任意变量或内联程序。目标看不准时所有模式都须逐次确认。
  const text = readings(command)[1]!.replace(/\$(?:\{(?:HOME|USERPROFILE)\}|(?:HOME|USERPROFILE)\b|env:USERPROFILE\b)|%USERPROFILE%/gi, "~");
  if (!deletionSyntax.test(text)) return { uncertain: false };
  const segments = splitCommand(text);
  if (!segments) return { uncertain: true };
  let cwd = workspace ?? ".";
  let uncertain = false;
  for (const words of segments) {
    const cd = words.findIndex(word => word.text === "cd" || word.text === "chdir");
    if (cd >= 0) {
      const destination = words[cd + 1]?.text ?? "~";
      if (/^(?:\/|~|[a-z]:)/i.test(destination)) cwd = cleanDeletionPath(destination);
      else if (!destination.startsWith("-") && /^(?:\/|~|[a-z]:)/i.test(cwd)) cwd = cleanDeletionPath(`${cwd}/${destination}`);
      else { uncertain = true; cwd = "."; }
    }
    const index = words.findIndex(word => deletionCommands.has(word.text.replace(/^.*\//, "").replace(/\.exe$/i, "").toLowerCase()) || (word.text === "find" && words.some(item => item.text === "-delete")));
    if (index < 0) continue;
    const name = words[index]!.text.toLowerCase();
    const targets = words.slice(index + 1).filter(word => !word.text.startsWith("-") && !/^\/[sqf]$/i.test(word.text));
    if (!targets.length) uncertain = true;
    for (const target of targets) {
      const raw = target.text;
      const absolute = /^(?:\/|~|[a-z]:)/i.test(raw);
      const resolved = absolute ? raw : `${cwd}/${raw}`;
      if (protectedDeletionTarget(resolved, home)) return { blocked: "会删除根目录、用户主目录或个人资料目录", uncertain: false };
      if (/[\$`%{}]/.test(raw) || raw.startsWith("..") || raw === "." || target.glob) uncertain = true;
    }
    // find 表达式、命令包装与环境赋值不能作为已确定的删除目标自动通过。
    if (name === "find" || index > 0 || words.some(word => word.text.includes("="))) uncertain = true;
  }
  return { uncertain };
}

const readOnlyGitSubcommands = new Set(["status", "diff", "log", "show", "rev-parse", "ls-files", "blame", "cat-file", "grep"]);
// -c、--config-env 能注入 core.fsmonitor 等会运行外部程序的配置，--exec-path 能换掉 git 子命令程序：带上就不算只读。
const gitExecConfigFlag = /^(?:-c|--config-env|--exec-path)/;
const gitFlagWithArg = new Set(["-C", "--git-dir", "--work-tree", "--namespace", "--super-prefix"]);
const inspectionSimpleReadOnly = new Set([
  "ls", "pwd", "cat", "head", "tail", "less", "more", "wc", "grep", "egrep", "fgrep", "echo",
  "whoami", "which", "stat", "du", "df", "file", "cut", "tr", "diff", "cmp", "basename",
  "dirname", "realpath", "uname", "nl", "true", "false", "jq", "cd",
]);

// 宽松只读管线分词：允许路径反斜杠、转义空格（如 Application\ Support）与正则转义，但拒绝输出重定向、命令替换与内联脚本。
function tokenizeInspectionSegments(command: string): string[][] | undefined {
  const source = command.replace(allowedRedirect, "$1");
  const segments: string[][] = [[]];
  let current = "";
  let hasToken = false;
  let quote: "'" | "\"" | undefined;

  const push = () => {
    if (hasToken) segments.at(-1)!.push(current);
    current = "";
    hasToken = false;
  };

  for (let i = 0; i < source.length; i++) {
    const ch = source[i]!;
    if (quote === "'") {
      if (ch === "'") quote = undefined;
      else current += ch;
      continue;
    }
    if (quote === "\"") {
      if (ch === "`") return undefined;
      if (ch === "$" && source[i + 1] === "(") return undefined;
      if (ch === "\\" && i + 1 < source.length) {
        const next = source[i + 1]!;
        current += next === "\"" || next === "\\" || next === "$" || next === "`" ? next : `\\${next}`;
        i++;
        continue;
      }
      if (ch === "\"") quote = undefined;
      else current += ch;
      continue;
    }
    if (ch === "'" || ch === "\"") {
      quote = ch;
      hasToken = true;
      continue;
    }
    if (ch === "`" || ch === ">" || ch === "<" || ch === "(" || ch === ")") return undefined;
    if (ch === "\\" && i + 1 < source.length) {
      const next = source[i + 1]!;
      if (next === "\n") {
        i++;
        continue;
      }
      hasToken = true;
      current += next === " " ? " " : `\\${next}`;
      i++;
      continue;
    }
    // 与 bash 一致：# 只在词首才开始注释，词中的 # 是普通字符（如 a#;rm 里 ; 之后仍是新命令）。
    if (ch === "#" && !hasToken) {
      while (i < source.length && source[i] !== "\n") i++;
      push();
      segments.push([]);
      continue;
    }
    if (ch === "\n" || ch === ";" || ch === "|" || ch === "&") {
      push();
      segments.push([]);
      continue;
    }
    // bash 只把空格与制表符当词边界（换行已在上面分段）；\r、\v、不换行空格等在 bash 里是普通字符，无法确认只读。
    if (ch === " " || ch === "\t") {
      push();
      continue;
    }
    if (/\s/.test(ch)) return undefined;
    hasToken = true;
    current += ch;
  }
  if (quote) return undefined;
  push();
  return segments.filter(seg => seg.length > 0);
}

function isConfirmedReadOnlyInspection(command: string): boolean {
  const segments = tokenizeInspectionSegments(command);
  if (!segments?.length) return false;
  return segments.every(words => {
    const head = words[0]!.replace(/^.*[\\/]/, "").replace(/\.exe$/i, "").toLowerCase();
    const rest = words.slice(1);
    if (inspectionSimpleReadOnly.has(head)) return true;
    if (head === "rg") return !rest.some(arg => /^--pre\b/.test(arg));
    if (head === "tree") return !rest.some(arg => /^-\w*[oR]/.test(arg));
    if (head === "sort") return !rest.some(arg => /^(-\w*o|--output|--compress)/.test(arg));
    if (head === "find") return !rest.some(arg => /^-(exec|execdir|ok|okdir|delete|fprint0?|fprintf|fls)$/.test(arg));
    if (head === "sed") {
      const hasQuiet = rest.some(arg => /^-[a-zA-Z]*n|--quiet$|--silent$/.test(arg));
      const hasInPlace = rest.some(arg => /^-[a-zA-Z]*i|--in-place\b/.test(arg));
      const hasWriteCmd = rest.some(arg => !arg.startsWith("-") && /(?:^|[;\s])w\s+\S/.test(arg));
      return hasQuiet && !hasInPlace && !hasWriteCmd;
    }
    if (head === "git") {
      let idx = 0;
      while (idx < rest.length) {
        const token = rest[idx]!;
        if (gitExecConfigFlag.test(token.replace(/\\/g, ""))) return false;
        if (gitFlagWithArg.has(token)) {
          idx += 2;
          continue;
        }
        if (token.startsWith("-")) {
          idx++;
          continue;
        }
        break;
      }
      const sub = rest[idx];
      if (!sub || !readOnlyGitSubcommands.has(sub)) return false;
      return !rest.some(arg => arg === "--output" || arg.startsWith("--output="));
    }
    return false;
  });
}

function expandHomeVariables(text: string, home?: string): string {
  const cleanHome = home ? cleanDeletionPath(home).replace(/\/$/, "") : "";
  if (!cleanHome) return text;
  return text
    .replace(/\$(?:\{(?:HOME|USERPROFILE)\}|(?:HOME|USERPROFILE)\b|env:USERPROFILE\b)|%USERPROFILE%/gi, cleanHome)
    .replace(/(^|[\s='"`;|&<>(])~(?=\/|\s|['"`;|&<>)]|$)/g, `$1${cleanHome}`);
}

function hasBoundedPathSubstring(haystack: string, target: string): boolean {
  let from = 0;
  while (from <= haystack.length - target.length) {
    const idx = haystack.indexOf(target, from);
    if (idx < 0) return false;
    const before = idx > 0 ? haystack[idx - 1]! : "";
    const after = haystack[idx + target.length] ?? "";
    const leftOk = idx === 0 || /[\s='"`;|&<>(]/.test(before);
    const rightOk = !after || /[\s/'"`;|&<>)]/.test(after);
    if (leftOk && rightOk) return true;
    from = idx + 1;
  }
  return false;
}

function isBotInternalProtectedTarget(target: string): boolean {
  return /\/(?:\.agent|\.memory|bots\.json|\.coda\.json)$/.test(target) || target.includes("/.memory/") || isSettingsTarget(target);
}

// Coda 设置、IM 连接与权限连接器的数据（docs/imConnectorDesign.md §8）：只能由主人在设置面板里改。
export function isSettingsTarget(target: string): boolean {
  return /\/(?:settings\.json|tooldata\/permissionconnector|tooldata\/qqofficial\/nativeqqmeta\.json|(?:qqofficial|qqonebot|permissionconnector)\.disabled)$/.test(target);
}

function protectedTargetReason(target: string): string {
  if (isSettingsTarget(target)) return "会改动 Coda 的设置或 IM 连接数据，这些只能由主人在设置里改";
  return isBotInternalProtectedTarget(target) ? "会改动或删除 Coda 内部受保护文件或目录" : "会改动或删除系统内置插件文件";
}

function blockedBuiltinPluginShellTarget(
  command: string,
  home?: string,
  workspace?: string,
  protectedPaths?: readonly string[],
): string | undefined {
  if (!protectedPaths?.length || isConfirmedReadOnlyInspection(command)) return undefined;
  const normalizedProtected = protectedPaths
    .map(item => cleanDeletionPath(item).replace(/\/$/, "").toLowerCase())
    .filter(Boolean);
  if (!normalizedProtected.length) return undefined;

  const containerParents = new Set<string>();
  for (const item of normalizedProtected) {
    const slash = item.lastIndexOf("/");
    if (slash > 0) containerParents.add(item.slice(0, slash));
  }

  const baseCwds = new Set<string>();
  if (workspace) {
    const cleanWs = cleanDeletionPath(expandHomeVariables(workspace, home)).replace(/\/$/, "");
    if (cleanWs) baseCwds.add(cleanWs);
  }
  const expandedCommand = expandHomeVariables(command, home);
  // 目录从去掉引号的文本里取，免得 cd ~/.co""da 这类写法只截到半个路径。
  const unquotedCommand = expandHomeVariables(command.replace(/["']/g, ""), home);
  for (const match of unquotedCommand.matchAll(/(?:\bcd|\bchdir|\bpushd|-C|--work-tree(?:=|\s+))\s*([^\s;|&<>)]+)/gi)) {
    const rawDir = match[1]?.trim();
    if (!rawDir || rawDir.startsWith("-")) continue;
    const resolvedDir = /^(?:\/|[a-z]:)/i.test(rawDir)
      ? cleanDeletionPath(rawDir).replace(/\/$/, "")
      : workspace ? cleanDeletionPath(`${expandHomeVariables(workspace, home)}/${rawDir}`).replace(/\/$/, "") : "";
    if (resolvedDir) baseCwds.add(resolvedDir);
  }
  const isDestructive = /\b(?:rm|rmdir|unlink|shred|srm|trash|rd|del|erase|remove-item|ri|mv|move)\b/i.test(command);
  // 复制、解包、下载到目录：目标是设置文件所在的目录（如数据目录本身、-C、-d、cp 到 .）也算改设置。
  const writesIntoDirectory = /\b(?:cp|install|rsync|tar|bsdtar|unzip|7z|7za|ditto|scp|ln|wget|copy|copy-item|cpi|xcopy|robocopy|expand-archive)\b/i.test(command);
  const settingsParents = new Set<string>();
  for (const item of normalizedProtected) {
    const slash = item.lastIndexOf("/");
    if (slash > 0 && isSettingsTarget(item)) settingsParents.add(item.slice(0, slash));
  }

  for (const reading of readings(expandedCommand)) {
    const lowerReading = reading.replaceAll("\\", "/").toLowerCase();
    for (const target of normalizedProtected) {
      if (hasBoundedPathSubstring(lowerReading, target)) return protectedTargetReason(target);
    }
    // 没有工作区与 cd 时相对路径无从解析，绝对路径照样核对。
    const rawTokens = reading.split(/[\s;|&<>()]+/).filter(Boolean);
    for (const rawToken of rawTokens) {
      const token = expandHomeVariables(rawToken.replace(/^(?:--\w[\w-]*=|-\w)/, "").replace(/^['"`]+|['"`]+$/g, ""), home);
      if (!token || token.startsWith("-")) continue;
      const candidates = /^(?:\/|[a-z]:)/i.test(token)
        ? [cleanDeletionPath(token)]
        : [...baseCwds].map(base => cleanDeletionPath(`${base}/${token}`));
      for (const rawCand of candidates) {
        const candidate = rawCand.replace(/\/(?:\*|\*\.\*|\.[*?])?$/, "").toLowerCase();
        if (!candidate) continue;
        const matchedProtected = normalizedProtected.find(target => candidate === target || candidate.startsWith(`${target}/`));
        if (matchedProtected) return protectedTargetReason(matchedProtected);
        if (writesIntoDirectory && settingsParents.has(candidate)) return protectedTargetReason(`${candidate}/settings.json`);
        if (isDestructive && containerParents.has(candidate)) {
          const hasPluginChild = normalizedProtected.some(target =>
            !isBotInternalProtectedTarget(target) && target.startsWith(`${candidate}/`),
          );
          return hasPluginChild
            ? "会删除或移动系统内置插件所在目录"
            : "会删除或移动 Coda 内部受保护目录";
        }
      }
    }
  }
  return undefined;
}

// 所有模式都先过这一关：命中硬性禁止时返回 blocked，宿主直接拒绝，不提供授权。
export function blockedShellCommand(command: string, home?: string, workspace?: string, protectedPaths?: readonly string[]): string | undefined {
  const texts = readings(command);
  return hardline.find(([pattern]) => texts.some(text => pattern.test(text)))?.[1]
    ?? deletionRisk(command, home, workspace).blocked
    ?? blockedBuiltinPluginShellTarget(command, home, workspace, protectedPaths);
}

export function reviewShellDeletion(command: string, home?: string, workspace?: string): ShellReview {
  return deletionRisk(command, home, workspace).uncertain
    ? { allow: false, reason: "删除命令的目标无法静态确定，必须逐次明确授权" }
    : { allow: true };
}

function matchedDangerRules(command: string, workspace?: string) {
  const texts = readings(command);
  const maskedTexts = workspace ? texts.map(text => maskBoundWorkspacePaths(text, workspace)) : texts;
  return dangerous.filter(rule => {
    const [pattern] = rule;
    const candidates = rule === outsideWriteRule ? maskedTexts : texts;
    return candidates.some(text => pattern.test(text));
  });
}

// 危险清单命中的全部原因（去重，按清单顺序）。
export function shellDangerReasons(command: string, workspace?: string): string[] {
  return [...new Set(matchedDangerRules(command, workspace).map(([, reason]) => reason))];
}

// 危险清单命中的全部风险编码（去重，按清单顺序）。
export function shellDangerCodes(command: string, workspace?: string): string[] {
  return [...new Set(matchedDangerRules(command, workspace).map(([, , code]) => code))];
}

// 长期授权不覆盖的间接写法（docs/imConnectorDesign.md §8）：受保护路径只按命令原文核对，变量、命令替换、转义、
// heredoc、通配、多次 cd、建链接、eval/source、解释器内联代码与管道交给 shell 都能把路径藏起来。这类命令记为
// shell.opaque，只能逐次批准。用文件里的脚本或构建工具执行任意代码仍然不在此列，见设计文档的已知限制。
const shellInterpreters = /^(?:python[\d.]*|pypy[\d.]*|node|nodejs|deno|bun|perl|ruby|php|lua(?:jit)?|tclsh|osascript|pwsh|powershell|bash|sh|zsh|dash|ksh|fish|busybox|awk|gawk|mawk|nawk)$/;
const indirectCommands = new Set(["eval", "source", ".", "exec", "xargs", "ln", "alias"]);
const findActions = /^-(?:exec|execdir|ok|okdir|delete|fprint|fprint0|fprintf|fls)$/;
// 包装命令：真正运行的是它后面的那个命令。
const wrapperCommands = new Set(["sudo", "doas", "env", "command", "builtin", "nohup", "nice", "time", "timeout", "stdbuf", "ionice", "chrt", "taskset", "unbuffer"]);

type PipeSegment = { text: string; piped: boolean };

// 按引号外的 ; | & 换行切段，记下每段是不是接在单个 | 后面；引号没闭合返回 undefined。
// 引号外以空白开头的 # 到行尾是注释，直接去掉。词中间夹引号（如 sett""ings）时 midQuote 为 true。
function shellSegments(command: string): { segments: PipeSegment[]; midQuote: boolean } | undefined {
  const segments: PipeSegment[] = [];
  let current = "";
  let piped = false;
  let quote: "'" | "\"" | undefined;
  let midQuote = false;
  const separators = ";|&\n";
  const boundary = (char: string | undefined) => char === undefined || /\s/.test(char) || separators.includes(char) || "=<>".includes(char);
  for (let index = 0; index < command.length; index++) {
    const char = command[index]!;
    if (quote) {
      current += char;
      if (char === quote) {
        quote = undefined;
        const next = command[index + 1];
        if (!boundary(next) && next !== ")") midQuote = true;
      }
      continue;
    }
    if (char === "'" || char === "\"") {
      if (!boundary(command[index - 1]) && command[index - 1] !== "(") midQuote = true;
      quote = char;
      current += char;
      continue;
    }
    if (char === "#" && (index === 0 || /\s/.test(command[index - 1]!))) {
      while (index + 1 < command.length && command[index + 1] !== "\n") index++;
      continue;
    }
    if (separators.includes(char)) {
      const single = char === "|" && command[index + 1] !== "|" && command[index - 1] !== "|";
      if (current.trim()) segments.push({ text: current.trim(), piped });
      current = "";
      piped = single;
      continue;
    }
    current += char;
  }
  if (quote) return undefined;
  if (current.trim()) segments.push({ text: current.trim(), piped });
  return { segments, midQuote };
}

// 去掉包装命令（及其选项、VAR=值），返回真正运行的命令名（不含目录）与其余的词。
function unwrapCommand(words: string[]): { base: string; rest: string[] } {
  let index = 0;
  while (index < words.length) {
    const word = words[index]!;
    const base = word.replace(/^.*\//, "");
    if (/^\w+=/.test(word) || word.startsWith("-") || /^\d+(?:\.\d+)?[smhd]?$/.test(word) || wrapperCommands.has(base)) {
      index++;
      continue;
    }
    return { base, rest: words.slice(index + 1) };
  }
  return { base: "", rest: [] };
}

type ShellWord = { text: string; glob: boolean; group: boolean };

// 一段命令按引号外的空白与重定向符号切词；通配与花括号只看引号外的字符。
function segmentWords(text: string): ShellWord[] {
  const words: ShellWord[] = [];
  let word: ShellWord | undefined;
  let quote: "'" | "\"" | undefined;
  const push = () => { if (word) words.push(word); word = undefined; };
  for (const char of text) {
    if (quote) {
      if (char === quote) quote = undefined;
      else word!.text += char;
      continue;
    }
    if (char === "'" || char === "\"") { quote = char; word ??= { text: "", glob: false, group: false }; continue; }
    if (/\s/.test(char) || char === ">" || char === "<") { push(); continue; }
    word ??= { text: "", glob: false, group: false };
    if ("*?[".includes(char)) word.glob = true;
    if ("{}()".includes(char)) word.group = true;
    word.text += char;
  }
  push();
  // 只是比较或测试的方括号、网址里的 ? 不算通配。
  for (const item of words) {
    if (/^(?:\[\[?|\]\]?)$/.test(item.text) || /^[a-z][\w+.-]*:\/\//i.test(item.text)) item.glob = false;
  }
  return words;
}

function opaqueShellCommand(command: string): boolean {
  if (/[$`\\]|<<|<\(|>\(/.test(command)) return true;
  const parsed = shellSegments(command);
  if (!parsed || parsed.midQuote) return true;
  let sawCd = false;
  for (const segment of parsed.segments) {
    const parts = segmentWords(segment.text);
    // 子 shell、花括号展开与命令组、引号外的通配都可能把路径藏起来。
    if (parts.some(part => part.glob || part.group)) return true;
    const { base, rest } = unwrapCommand(parts.map(part => part.text));
    if (!base) continue;
    if (indirectCommands.has(base)) return true;
    if (base === "cd" || base === "pushd" || base === "chdir") {
      const target = rest.find(word => !word.startsWith("-")) ?? "";
      // 第二次起的相对 cd（.. 除外）按工作区核对会解析错，看不清最终在哪个目录。
      if (sawCd && target && target !== ".." && target !== "-" && !/^(?:\/|~|[A-Za-z]:)/.test(target)) return true;
      sawCd = true;
    }
    // 管道交给 shell 或解释器、又没给脚本文件：运行的是前面命令输出的代码。
    if (segment.piped && shellInterpreters.test(base) && !rest.some(word => !word.startsWith("-") && word !== "-")) return true;
    // shell 的 -c（含 -lc、-ec 等合写）：运行的是后面那串文本。
    if (/^(?:bash|sh|zsh|dash|ksh|fish|busybox)$/.test(base)) {
      const firstArg = rest.findIndex(word => !word.startsWith("-"));
      const options = firstArg < 0 ? rest : rest.slice(0, firstArg);
      if (options.some(word => /^-[a-z]*c[a-z]*$/i.test(word) || word === "--command")) return true;
    }
    if (/^(?:awk|gawk|mawk|nawk)$/.test(base) && rest.some(word => /\bsystem\s*\(|print\s*>|\|\s*"/.test(word))) return true;
    if (base === "find" && rest.some(word => findActions.test(word))) return true;
  }
  // 解释器内联代码：危险清单已能认出（含包装命令、git 别名与 PowerShell），一并不进长期授权。
  return matchedDangerRules(command).some(([, , code]) => code === "shell.inlineCode");
}

export function shellOpaqueCodes(command: string): string[] {
  return opaqueShellCommand(command) ? ["shell.opaque"] : [];
}

// 风险编码的中文名，供授权卡与权限连接器设置显示。
export const shellRiskCodeLabels: Readonly<Record<string, string>> = Object.fromEntries(
  [
    ...dangerous.map(([, reason, code]) => [code, reason.replace(/^会/, "")]),
    ["shell.run", "运行命令"],
    ["shell.opaque", "用变量、解释器内联代码等间接写法"],
  ],
);

// 自动模式：没有命中危险清单就直接执行，包括在工作区里运行脚本和程序。
export function reviewShellDanger(command: string, workspace?: string): ShellReview {
  const reasons = shellDangerReasons(command, workspace);
  return reasons.length ? { allow: false, reason: reasons.slice(0, 2).join("，") } : { allow: true };
}

// 每次询问模式：只有确认只读且只涉及 Coda 工作区的命令直接执行。
export function reviewShellCommand(command: string, workspace?: string): ShellReview {
  const segments = splitCommand(command);
  if (!segments) return { allow: false, reason: "命令里有变量、命令替换、注释、反斜杠、重定向或子 shell，无法确认只读" };
  const unsafe = [...new Set(segments.filter(([name, ...args]) => name!.glob || !readOnlyCommands.get(name!.text)?.(args)).map(([name]) => name!.text))];
  if (unsafe.length) return { allow: false, reason: `会运行 ${unsafe.slice(0, 3).join("、")}${unsafe.length > 3 ? " 等命令" : ""}，可能改动文件或系统` };
  if (segments.some(([, ...args]) => args.some(arg => outside(arg, workspace)))) {
    return { allow: false, reason: "可能读取当前工作区以外的文件，或通配展开成命令选项" };
  }
  return { allow: true };
}
