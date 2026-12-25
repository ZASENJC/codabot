// 发布入口：升版 → 推送 dev → 开 PR → 三端提前构建 → （确认）合并 → 盯到公开并核对。中断后重跑同一命令会接着走。
// 用法：bun run release:ship <版本号> [--othersReviewed] [--noWait]   升版、开 PR 并请求提前构建，等三端结果后停下
//       bun run release:ship <版本号> --merge [--allowPartial]        确认后合并，等发布完成并核对附件与更新清单
//       bun run release:ship <版本号> --retry <平台|publish>           让编排服务重试某个平台或发布步骤
// 编排服务只认仓库管理员在 PR 里发出、未被编辑过的指令评论，且指令写明完整提交；推送到 dev 不会自动触发构建。
// 前提：gh 以仓库管理员身份登录；在 dev 上且工作树干净。
import { readFileSync } from "@coda/file";
import { execFileSync } from "node:child_process";
import { join } from "node:path";
import { parseArgs } from "node:util";
import { fullReleaseTargets, gh, git, parseVersion, projectDir, targetNames, targets } from "./releaseShared";

const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    merge: { type: "boolean" }, allowPartial: { type: "boolean" }, othersReviewed: { type: "boolean" },
    noWait: { type: "boolean" }, retry: { type: "string" },
  },
});
const version = parseVersion(positionals[0]);
const tag = `v${version}`;
const repo = gh(["repo", "view", "--json", "nameWithOwner", "-q", ".nameWithOwner"]);
const waitLimitMs = 120 * 60_000;
const log = (text: string) => console.log(`[${new Date().toISOString().slice(11, 19)}Z] ${text}`);
const packageVersion = () => (JSON.parse(readFileSync(join(projectDir, "package.json"), "utf8")) as { version: string }).version;
const run = (command: string, args: string[]) => execFileSync(command, args, { cwd: projectDir, stdio: "inherit" });

type Pull = { number: number; state: string; headRefOid: string; mergeCommit: { oid: string } | null; url: string };
const pullFields = "number,state,headRefOid,mergeCommit,url";
const openPull = () => (JSON.parse(gh(["pr", "list", "--base", "main", "--head", "dev", "--state", "open", "--json", pullFields], { repo })) as Pull[])[0];

/** 等指定提交上的状态有结论；只在描述变化时输出一行。after 之前写下的旧状态不算。 */
async function waitStatus(sha: string, context: string, after = "") {
  const since = Date.now();
  let shown = "";
  while (Date.now() - since < waitLimitMs) {
    let status: { state: string; description: string; at: string } | undefined;
    try {
      const all = JSON.parse(gh(["api", `repos/${repo}/commits/${sha}/status`, "-q", "[.statuses[] | {context, state, description, at: .updated_at}]"])) as { context: string; state: string; description: string; at: string }[];
      status = all.find(item => item.context === context && item.at >= after);
    } catch (error) {
      log(`查询状态失败，稍后再查：${error instanceof Error ? error.message.split("\n")[0] : String(error)}`);
    }
    if (status && status.description !== shown) log(shown = status.description);
    if (status && status.state !== "pending") return status.state === "success";
    if (!shown && Date.now() - since > 10 * 60_000) throw new Error(`10 分钟内没有收到编排服务的状态（${context}）；请确认服务在运行、提前构建已请求。`);
    await Bun.sleep(20_000);
  }
  throw new Error(`等了 ${waitLimitMs / 60_000} 分钟仍没有结果（${context}）；请查看编排服务日志。`);
}

function assertReady() {
  if (git("branch", "--show-current") !== "dev") throw new Error("请在 dev 分支上运行。");
  if (git("status", "--porcelain")) throw new Error("工作树有未提交改动。");
  git("fetch", "origin", "main", "dev", "--tags");
  if (git("rev-list", "--count", "HEAD..origin/dev") !== "0") throw new Error("origin/dev 有本地没有的提交；先同步再发布。");
  if (git("ls-remote", "--tags", "origin", `refs/tags/${tag}`)) throw new Error(`${tag} 已经发布过；请换新版本号。`);
}

async function prepare() {
  assertReady();
  if (packageVersion() !== version) {
    run("bun", ["run", "version", version]);
    run("git", ["commit", "-q", "-m", `chore(release): 推进版本至 ${version}`, "--", "package.json"]);
  }
  run("git", ["push", "origin", "dev"]);
  const commit = git("rev-parse", "HEAD");
  let pull = openPull();
  if (!pull) {
    const subjects = git("log", "--no-merges", "--format=- %s", "origin/main..HEAD").split("\n");
    const body = [`发布 ${tag}。`, "", ...subjects.slice(0, 200), ...(subjects.length > 200 ? [`- 另有 ${subjects.length - 200} 个提交`] : [])].join("\n");
    gh(["pr", "create", "--base", "main", "--head", "dev", "--title", `发布 ${tag}`, "--body-file", "-"], { repo, input: body });
    pull = openPull();
    if (!pull) throw new Error("PR 创建后没有查到，请稍后重跑。");
  }
  log(`PR：${pull.url}`);

  // 提前构建会在带签名证书与发布密钥的机器上运行这个提交的代码，放行等于信任它：有别人的改动时先看过。
  // 提交作者由邮箱决定、可以冒充，所以同时核对 GitHub 记录的推送者。
  const me = gh(["api", "user", "-q", ".login"]);
  const commits = JSON.parse(gh(["api", "--paginate", "--slurp", `repos/${repo}/pulls/${pull.number}/commits?per_page=100`])) as { sha: string; author: { login?: string } | null; commit: { message: string } }[][];
  const list = commits.flat();
  const others = list.filter(item => item.author?.login !== me);
  const mergedAt = Date.parse(git("log", "-1", "--format=%cI", "origin/main"));
  const pushes = JSON.parse(gh(["api", `repos/${repo}/activity?ref=refs/heads/dev&per_page=100`])) as { actor: { login?: string } | null; timestamp: string; before: string; after: string }[];
  const otherPushes = pushes.filter(push => Date.parse(push.timestamp) > mergedAt && push.actor?.login !== me);
  const partial = list.length >= 250 || (pushes.length >= 100 && pushes.every(push => Date.parse(push.timestamp) > mergedAt));
  if ((others.length || otherPushes.length || partial) && !values.othersReviewed) {
    throw new Error([
      `上次合入 main 以来有不是 ${me} 的改动${partial ? "（记录超出接口上限，下面可能不全，请看完整 PR）" : ""}：`,
      ...others.slice(0, 30).map(item => `  提交 ${item.sha.slice(0, 8)} ${item.author?.login ?? "未知作者"} ${item.commit.message.split("\n")[0]}`),
      ...otherPushes.slice(0, 30).map(push => `  推送 ${push.before.slice(0, 8)}..${push.after.slice(0, 8)} ${push.actor?.login ?? "未知账号"}`),
      "看过这些改动后加 --othersReviewed 重跑，才会开始提前构建。",
    ].join("\n"));
  }
  const command = `/release-build ${commit}`;
  // 已有有效请求且没有失败结论时接着等，否则重新请求。
  const comments = (JSON.parse(gh(["api", "--paginate", "--slurp", `repos/${repo}/issues/${pull.number}/comments?per_page=100`])) as { body: string; user: { login: string }; created_at: string; updated_at: string }[][]).flat();
  const failed = gh(["api", `repos/${repo}/commits/${commit}/status`, "-q", '.statuses[] | select(.context == "coda-ci/candidate") | .state']) === "failure";
  const asked = !failed && comments.some(item => item.body.trim() === command && item.user.login === me && item.created_at === item.updated_at);
  const after = asked ? "" : gh(["api", "--method", "POST", `repos/${repo}/issues/${pull.number}/comments`, "-f", `body=${command}`, "-q", ".created_at"]);
  log(`${asked ? "已请求过" : "已请求"}提前构建 ${commit.slice(0, 8)}，与审查同时进行。`);
  if (values.noWait) return;
  const ok = await waitStatus(commit, "coda-ci/candidate", after);
  log(ok ? `三端都已就绪。确认合并后运行：bun run release:ship ${version} --merge` : "有平台没有通过，见上面的状态。修好后推送并重跑本命令，或用 --retry 重试。");
  if (!ok) process.exitCode = 1;
}

async function mergeAndWatch() {
  let pull = openPull();
  if (pull) {
    assertReady();
    const commit = git("rev-parse", "HEAD");
    if (packageVersion() !== version) throw new Error(`package.json 版本不是 ${version}；先运行 bun run release:ship ${version}。`);
    if (pull.headRefOid !== commit) throw new Error(`PR 的最新提交 ${pull.headRefOid.slice(0, 8)} 不是本地 HEAD ${commit.slice(0, 8)}。`);
    if (!await waitStatus(commit, "coda-ci/candidate") && !values.allowPartial) {
      throw new Error("提前构建没有全部通过，未合并。只发布通过的平台时加 --allowPartial。");
    }
    gh(["pr", "merge", String(pull.number), "--merge", "--admin", "--match-head-commit", commit], { repo });
    log(`已合并 PR #${pull.number}。`);
  }
  // 重跑时 PR 已合并：按版本找回对应的合并提交，继续盯发布。
  git("fetch", "origin", "main");
  const main = git("rev-parse", "origin/main");
  const mainVersion = (JSON.parse(git("show", `${main}:package.json`)) as { version: string }).version;
  if (mainVersion !== version) throw new Error(`main 的版本是 ${mainVersion}，不是 ${version}。`);
  const ok = await waitStatus(main, "coda-ci/release");
  await verify();
  if (!ok) throw new Error("有平台没有发布，见上面的状态。");
}

/** 核对公开结果：Release 附件与各平台更新清单。 */
async function verify() {
  const release = JSON.parse(gh(["release", "view", tag, "--json", "isDraft,assets,url"], { repo })) as { isDraft: boolean; url: string; assets: { name: string }[] };
  const names = release.assets.map(asset => asset.name);
  const base = (process.env.CODA_DESKTOP_UPDATE_URL ?? "https://dl.codabot.app/desktop").replace(/\/+$/, "");
  for (const target of fullReleaseTargets) {
    const missing = targets[target].installers(version).filter(name => !names.includes(name));
    const response = await fetch(`${base}/${targets[target].manifest}?t=${Date.now()}`, { signal: AbortSignal.timeout(30_000) });
    const online = response.ok ? (await response.json() as { version?: string }).version : `HTTP ${response.status}`;
    log(`${targets[target].label}：安装包${missing.length ? `缺 ${missing.join("、")}` : "齐全"}，更新清单 ${online}`);
  }
  log(`${release.isDraft ? "仍是草稿" : "已公开"}：${release.url}（${names.length} 个附件）`);
}

if (values.retry) {
  if (values.retry !== "publish" && !targetNames.includes(values.retry as typeof targetNames[number])) throw new Error(`--retry 须为 publish 或平台名：${fullReleaseTargets.join("、")}`);
  const pulls = JSON.parse(gh(["pr", "list", "--base", "main", "--head", "dev", "--state", "all", "--limit", "1", "--json", pullFields], { repo })) as Pull[];
  if (!pulls[0]) throw new Error("没有找到 dev → main 的 PR。");
  gh(["pr", "comment", String(pulls[0].number), "--body", `/release-retry ${version} ${values.retry}`], { repo });
  log(`已请求重试 ${values.retry}。`);
} else if (values.merge) await mergeAndWatch();
else await prepare();
