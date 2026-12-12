// 仓库导航。功能描述只在 featureMap.md 维护，技术目录按需从已有清单读取。
import { readFileSync, existsSync, realpathSync } from "@coda/file";
import { isAbsolute, relative, resolve, sep } from "node:path";

const root = resolve(import.meta.dir, "..");
const read = (file: string) => readFileSync(resolve(root, file), "utf8");
const args = Bun.argv.slice(2);
const mode = args[0]?.startsWith("--") ? args.shift() : undefined;
const sectionFile = mode === "--section" ? args.shift() : undefined;
const terms = args.join(" ").trim().toLowerCase().split(/\s+/).filter(Boolean);
const matches = (value: string) => terms.every(term => value.toLowerCase().includes(term));

function location(file: string, label: string) {
  if (!existsSync(resolve(root, file))) return file + "（文件已移动）";
  if (!/^\w+$/.test(label)) return file;
  const declaration = new RegExp("\\b(?:fn|struct|trait|enum|static|const|function|class)\\s+" + label + "\\b");
  const line = read(file).split(/\r?\n/).findIndex(text => declaration.test(text));
  return line < 0 ? file : file + ":" + (line + 1);
}

function features() {
  const results: string[] = [];
  let section = "";
  for (const row of read("docs/featureMap.md").split(/\r?\n/)) {
    if (row.startsWith("## ")) section = row.slice(3);
    if (!row.startsWith("| ") || !row.includes("](../")) continue;
    const [, name, entries, note, reference] = row.split("|").map(cell => cell.trim());
    if (!matches(section + " " + row)) continue;
    const title = section + " / " + name;
    if (!terms.length) {
      results.push(title);
      continue;
    }
    const steps = Array.from(entries.matchAll(/\[`([^`]+)`\]\(\.\.\/([^)]+)\)/g),
      ([, label, file]) => "  " + label + " → " + location(file, label));
    const doc = reference.match(/\(\.\/([^)]+)\)/)?.[1] ?? "docMap.md";
    results.push([title, ...steps, "  " + note, "  docs/" + doc].join("\n"));
  }
  return results;
}

function routes() {
  const inventory: { routes: { method: string; path: string; source: string }[] } =
    JSON.parse(read("packages/contracts/frontendApi.json"));
  return inventory.routes.map(route => route.method + " " + route.path + " → " + route.source);
}

function tools() {
  const dir = "crates/codaRuntime/src/builtinTools/";
  const source = read(dir + "mod.rs");
  const entries = source.match(/const registeredBuiltinTools[^=]*=\s*&\[([\s\S]*?)\];/)?.[1];
  if (!entries) throw Error("未找到 registeredBuiltinTools，请查看 " + dir + "mod.rs");
  return Array.from(entries.matchAll(/(?:#\[cfg\(feature = "(\w+)"\)\]\s*)?&(\w+)::(\w+),/g),
    ([, feature, name, plugin]) => {
      const file = dir + name + ".rs";
      return name + (feature ? " [" + feature + "]" : "") + " → " + location(file, plugin);
    });
}

type Dependencies = Record<string, string | { path?: string; package?: string }>;
type Manifest = { dependencies?: Dependencies; "build-dependencies"?: Dependencies; "dev-dependencies"?: Dependencies };

function crates() {
  const { workspace } = Bun.TOML.parse(read("Cargo.toml")) as { workspace: { members: string[] } };
  return workspace.members.map(dir => {
    const file = dir + "/Cargo.toml";
    const manifest = Bun.TOML.parse(read(file)) as Manifest & {
      package: { name: string };
      target?: Record<string, Manifest>;
    };
    const local = new Set<string>();
    for (const group of [manifest, ...Object.values(manifest.target ?? {})]) {
      for (const deps of [group.dependencies, group["build-dependencies"], group["dev-dependencies"]]) {
        for (const [name, dep] of Object.entries(deps ?? {})) {
          if (typeof dep !== "string" && dep.path) local.add(dep.package ?? name);
        }
      }
    }
    return manifest.package.name + " (" + file + ") → " + ([...local].sort().join(", ") || "无本地依赖");
  });
}

function packages() {
  const patterns = ["{apps,packages}/*/package.json", "{apps,packages}/*/*/package.json"];
  return patterns.flatMap(pattern => [...new Bun.Glob(pattern).scanSync({ cwd: root })]).sort()
    .filter(path => !path.includes("node_modules"))
    .map(path => {
      const pkg = JSON.parse(read(path));
      const entry = typeof pkg.exports === "string" ? pkg.exports : pkg.exports?.["."] ?? pkg.main;
      return pkg.name + " → " + path.replaceAll("\\", "/") + (typeof entry === "string" ? " · " + entry : "");
    });
}

// 只展示唯一命中的章节。目录保留行号，便于在未编号或重名的小节中继续定位。
function section(file: string) {
  if (!file.endsWith(".md") || !existsSync(resolve(root, file))) {
    throw Error("请指定仓库中的 Markdown 文件，如 bun run map --section docs/developerWhitepaper.md 2.4");
  }
  const path = realpathSync(resolve(root, file));
  const local = relative(realpathSync(root), path);
  if (isAbsolute(local) || local.startsWith(".." + sep) || !local.endsWith(".md")) {
    throw Error("只支持仓库内的 Markdown 文件");
  }
  const lines = read(path).split(/\r?\n/);
  const headings: { index: number; level: number; title: string }[] = [];
  let fence = "";
  for (const [index, line] of lines.entries()) {
    const code = line.match(/^ {0,3}(`{3,}|~{3,})/);
    if (code && !fence) fence = code[1];
    else if (fence && code?.[1].startsWith(fence) && line.trim() === code[1]) fence = "";
    if (fence) continue;
    const heading = line.match(/^ {0,3}(#{1,6})\s+(.+)/);
    if (heading) headings.push({ index, level: heading[1].length, title: heading[2].trim() });
  }
  const number = terms.length === 1 && /^\d+(\.\d+)*$/.test(terms[0]);
  const exact = headings.filter(h => h.title.toLowerCase() === terms.join(" "));
  const hits = exact.length ? exact : headings.filter(({ title, level }) => {
    if (!terms.length) return level <= 2;
    return number ? title.split(/\s+/)[0].replace(/\.$/, "") === terms[0] : matches(title);
  });
  const listing = hits.map(h => file + ":" + (h.index + 1) + " " + h.title);
  if (hits.length !== 1 || !terms.length || hits[0].level === 1) return listing;
  const hit = hits[0];
  const next = headings.find(h => h.index > hit.index && h.level <= hit.level);
  return [...listing, lines.slice(hit.index + 1, next?.index).join("\n").trim()];
}

function search() {
  switch (mode) {
    case "--section": return section(sectionFile ?? "");
    case "--routes": return routes().filter(matches);
    case "--crates": return crates().filter(matches);
    case "--tools": return tools().filter(matches);
    case "--packages": return packages().filter(matches);
    case undefined: {
      const hits = features();
      if (terms.some(term => term.startsWith("/api/")) || !hits.length) hits.push(...routes().filter(matches));
      return hits;
    }
    default: throw Error("用法：bun run map [--routes | --crates | --tools | --packages | --section 文档路径] [关键词…]");
  }
}

const results = search();
console.log(results.join("\n") || "没有匹配项，请尝试更短的关键词或查看 docs/featureMap.md。");
