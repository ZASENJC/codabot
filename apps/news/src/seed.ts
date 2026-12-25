import type { D1Database, D1PreparedStatement, Env, NewsChannelId } from "./bindings";
import { composeAndSaveEdition } from "./edition";
import { getMeta, initialSources, makeItemId, setMeta, sha256Hex } from "./sources";

interface SeedItemSpec {
  channelId: NewsChannelId;
  origin: "cloud" | "curatedX";
  sourceId: string;
  sourceName: string;
  url: string;
  originalTitle: string;
  zhTitle: string;
  oneLiner: string;
  summary: string;
  author: string;
  offsetHours: number;
  hotScore: number;
  funScore: number;
  tags: string[];
  clusterTopic?: string;
}

const seedItems: readonly SeedItemSpec[] = [
  {
    channelId: "ai_frontier",
    origin: "cloud",
    sourceId: "src_hf_daily_papers",
    sourceName: "Hugging Face Daily Papers",
    url: "https://huggingface.co/papers/2501.00001",
    originalTitle: "Structured Context Compression for Long-Horizon Coding Agents",
    zhTitle: "面向长程编程 Agent 的结构化上下文压缩",
    oneLiner: "提出分层摘要与引用索引方案，在保持代码修改准确率的同时将长会话推理开销降低约四成。",
    summary: "A benchmark study comparing hierarchical context compaction and tool-trace indexing across multi-file coding repositories.",
    author: "HF Research",
    offsetHours: 2,
    hotScore: 94,
    funScore: 28,
    tags: ["Paper", "Agent", "LLM"],
    clusterTopic: "ctx-compress-2026",
  },
  {
    channelId: "ai_frontier",
    origin: "cloud",
    sourceId: "src_simon_willison",
    sourceName: "Simon Willison",
    url: "https://simonwillison.net/2026/12/08/local-eval-harnesses",
    originalTitle: "Designing Fast Local Evaluation Harnesses for Tool-Calling Models",
    zhTitle: "为工具调用模型构建快速本地评测框架",
    oneLiner: "分享轻量级回放夹具与确定性回归评分思路，帮助开发者在不烧高额账单的前提下验证提示词迭代。",
    summary: "Practical notes on deterministic tool-use evaluation and caching model traces during agent iteration.",
    author: "Simon Willison",
    offsetHours: 4,
    hotScore: 88,
    funScore: 34,
    tags: ["Agent", "DevTools", "LLM"],
  },
  {
    channelId: "dev_oss",
    origin: "cloud",
    sourceId: "src_hn_top",
    sourceName: "Hacker News",
    url: "https://github.com/codabot-community/tiny-context-packer",
    originalTitle: "Tiny Context Packer: Zero-dependency AST slice bundler for coding agents",
    zhTitle: "Tiny Context Packer：零依赖代码上下文 AST 切片工具",
    oneLiner: "自动提取仓库符号图并按 token 预算打包最小依赖片段，适合集成到本地 CLI 与编辑器工作流。",
    summary: "An open-source CLI that builds symbol-level context bundles with deterministic byte budgets.",
    author: "oss_maintainer",
    offsetHours: 3,
    hotScore: 91,
    funScore: 42,
    tags: ["OpenSource", "DevTools", "Agent"],
    clusterTopic: "ctx-compress-2026",
  },
  {
    channelId: "dev_oss",
    origin: "cloud",
    sourceId: "src_lobsters",
    sourceName: "Lobsters",
    url: "https://lobste.rs/s/rust_sqlite_wal_notes",
    originalTitle: "SQLite WAL Concurrency Patterns in Single-Binary Desktop Tools",
    zhTitle: "单文件桌面工具中的 SQLite WAL 并发实践",
    oneLiner: "梳理连接池、读写分离与 busy_timeout 调优细节，避免桌面端与后台同步线程互相锁死。",
    summary: "Engineering write-up on WAL checkpointing, read snapshots, and lock contention avoidance in Rust desktop apps.",
    author: "db_craft",
    offsetHours: 6,
    hotScore: 84,
    funScore: 22,
    tags: ["Rust", "OpenSource"],
  },
  {
    channelId: "cn_tech",
    origin: "cloud",
    sourceId: "src_sspai",
    sourceName: "少数派",
    url: "https://sspai.com/post/coda-workflow-reading-gap",
    originalTitle: "利用 AI 编程等待间隙建立高效技术情报流",
    zhTitle: "利用 AI 编程等待间隙建立高效技术情报流",
    oneLiner: "介绍在编译与多轮 Agent 运行的 30 秒到 3 分钟窗口内，如何通过早晚报与精简摘要避免信息过载。",
    summary: "探讨开发者在多任务并行与 Agent 等待间隙中的低打扰阅读节奏与知识沉淀方法。",
    author: "少数派编辑部",
    offsetHours: 5,
    hotScore: 83,
    funScore: 30,
    tags: ["中文科技", "DevTools"],
  },
  {
    channelId: "cn_tech",
    origin: "cloud",
    sourceId: "src_v2ex_hot",
    sourceName: "V2EX Hot",
    url: "https://www.v2ex.com/t/1090001",
    originalTitle: "大家在本地跑小参数代码补全模型的真实延迟体验如何？",
    zhTitle: "本地小参数代码补全模型的真实延迟与内存占用讨论",
    oneLiner: "社区开发者汇总了不同量化精度在端侧推理引擎下的首字延迟与上下文稳定性反馈。",
    summary: "V2EX 开发者围绕本地推理引擎、量化参数与 IDE 补全插件延迟展开实测对比。",
    author: "v2_dev",
    offsetHours: 7,
    hotScore: 79,
    funScore: 36,
    tags: ["LLM", "中文科技"],
  },
  {
    channelId: "global_buzz",
    origin: "cloud",
    sourceId: "src_reddit_localllama",
    sourceName: "r/LocalLLaMA",
    url: "https://www.reddit.com/r/LocalLLaMA/comments/example_kv_cache_quant",
    originalTitle: "4-bit KV Cache Benchmarks on 64K Context Coding Sessions",
    zhTitle: "64K 上下文编程会话下的 4-bit KV Cache 基准测试",
    oneLiner: "社区实测显示合理分层量化 KV Cache 可节省近一半显存，同时长程检索退化控制在 2% 以内。",
    summary: "Community benchmark comparing FP16, Q8, and Q4 KV cache accuracy on multi-turn repository refactoring tasks.",
    author: "llama_bench",
    offsetHours: 5,
    hotScore: 86,
    funScore: 32,
    tags: ["LLM", "Paper"],
  },
  {
    channelId: "global_buzz",
    origin: "cloud",
    sourceId: "src_latent_space",
    sourceName: "Latent Space",
    url: "https://www.latent.space/p/async-agent-ux",
    originalTitle: "Why Asynchronous Agent UX Needs Ambient Pulse Instead of Modal Popups",
    zhTitle: "为什么异步 Agent 体验需要轻量脉搏条而非阻塞弹窗",
    oneLiner: "分析开发者在多会话并行时的注意力切换成本，提出状态脉搏与单点审批收口的设计原则。",
    summary: "Design essays on ambient agent observability, approval fatigue, and non-blocking companion interfaces.",
    author: "Latent Space",
    offsetHours: 8,
    hotScore: 81,
    funScore: 29,
    tags: ["Agent", "DevTools"],
  },
  {
    channelId: "x_radar",
    origin: "curatedX",
    sourceId: "src_curated_x",
    sourceName: "X 精选雷达",
    url: "https://x.com/ai_builders_digest/status/2000000001",
    originalTitle: "Prompt caching hit-rate tricks for multi-agent tool loops",
    zhTitle: "多 Agent 工具循环中提升 Prompt Cache 命中率的三个技巧",
    oneLiner: "保持系统指令与工具 Schema 前缀稳定、将动态时间戳与状态置后，可显著降低长会话 API 费用。",
    summary: "Curated thread summarizing practical prefix-stability rules for Anthropic and OpenAI prompt caching.",
    author: "@ai_builders_digest",
    offsetHours: 3,
    hotScore: 89,
    funScore: 35,
    tags: ["Agent", "LLM", "X热点"],
  },
  {
    channelId: "x_radar",
    origin: "curatedX",
    sourceId: "src_curated_x",
    sourceName: "X 精选雷达",
    url: "https://x.com/oss_radar/status/2000000002",
    originalTitle: "Minimalist terminal diffs: turning git patches into readable storyboards",
    zhTitle: "极简终端 Diff 视图：把 Git 补丁变成可快速扫读的变更分镜",
    oneLiner: "一线工程师展示用折叠上下文块替代整文件对比的新交互，几秒即可定位高风险变更。",
    summary: "Short demo highlighting semantic hunk folding for reviewing AI-generated pull requests.",
    author: "@oss_radar",
    offsetHours: 6,
    hotScore: 82,
    funScore: 48,
    tags: ["DevTools", "OpenSource", "X热点"],
  },
  {
    channelId: "fun_toys",
    origin: "cloud",
    sourceId: "src_hn_show",
    sourceName: "Show HN",
    url: "https://news.ycombinator.com/item?id=42000001",
    originalTitle: "Show HN: ASCII Aquarium that reacts to your terminal CPU load",
    zhTitle: "Show HN：随终端 CPU 负载游动的 ASCII 字符水族馆",
    oneLiner: "编译等待时在角落放一只开源字符鱼缸，负载越高鱼群游得越欢，还支持自定义珊瑚配色。",
    summary: "A lightweight terminal toy written in Rust that renders animated ASCII marine life driven by system metrics.",
    author: "ascii_maker",
    offsetHours: 2,
    hotScore: 85,
    funScore: 92,
    tags: ["ShowHN", "Rust", "OpenSource"],
  },
  {
    channelId: "fun_toys",
    origin: "cloud",
    sourceId: "src_github_toys",
    sourceName: "GitHub Fun Toys",
    url: "https://github.com/codabot-community/pixel-synth-cli",
    originalTitle: "pixel-synth-cli: Turn commit history into retro 8-bit chiptune loops",
    zhTitle: "pixel-synth-cli：把 Git 提交历史谱成复古 8-bit 芯片音乐",
    oneLiner: "读取仓库最近提交节奏与改动行数生成复古旋律，适合在代码重构收尾后听一曲项目主题曲。",
    summary: "Playful CLI toy mapping commit cadence, diff size, and file extensions onto deterministic chiptune arpeggios.",
    author: "retro_coder",
    offsetHours: 4,
    hotScore: 80,
    funScore: 89,
    tags: ["OpenSource", "DevTools"],
  },
];

// 官方信源目录以 sources.ts 的 initialSources 为准：目录有变化时按 id 写入或更新（地址变了清空条件请求缓存与失败退避、立即重抓），
// 目录里已没有的旧源一律停用。目录摘要记在 meta，未变化时只读一次 meta。
export async function syncSourceCatalog(db: D1Database, now: number): Promise<void> {
  const catalogKey = await sha256Hex(JSON.stringify(initialSources));
  if ((await getMeta(db, "sourceCatalog")) === catalogKey) return;

  // url 有唯一约束：先让占用目录地址的其他 id（换 id 沿用地址、两个源互换地址）腾出地址，再按 id 写入。
  const statements: D1PreparedStatement[] = [
    db
      .prepare(
        `UPDATE sources SET url = 'moved:' || id, updatedAt = ?1
         WHERE EXISTS (
           SELECT 1 FROM json_each(?2) AS entry
           WHERE json_extract(entry.value, '$.url') = sources.url
             AND json_extract(entry.value, '$.id') != sources.id
         )`,
      )
      .bind(now, JSON.stringify(initialSources.map(({ id, url }) => ({ id, url })))),
  ];
  statements.push(...initialSources.map(src =>
    db
      .prepare(
        `INSERT INTO sources (id, channelId, name, url, kind, enabled, pollIntervalMs, nextFetchAt, updatedAt)
         VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, 0, ?7)
         ON CONFLICT (id) DO UPDATE SET
           channelId = excluded.channelId,
           name = excluded.name,
           kind = excluded.kind,
           enabled = 1,
           pollIntervalMs = excluded.pollIntervalMs,
           etag = CASE WHEN sources.url = excluded.url THEN sources.etag END,
           lastModified = CASE WHEN sources.url = excluded.url THEN sources.lastModified END,
           failCount = CASE WHEN sources.url = excluded.url THEN sources.failCount ELSE 0 END,
           lastError = CASE WHEN sources.url = excluded.url THEN sources.lastError END,
           nextFetchAt = CASE WHEN sources.url = excluded.url THEN sources.nextFetchAt ELSE 0 END,
           url = excluded.url,
           updatedAt = excluded.updatedAt`,
      )
      .bind(src.id, src.channelId, src.name, src.url, src.kind, src.pollIntervalMs, now),
  ));
  statements.push(
    db
      .prepare("UPDATE sources SET enabled = 0, updatedAt = ?1 WHERE enabled = 1 AND id NOT IN (SELECT value FROM json_each(?2))")
      .bind(now, JSON.stringify(initialSources.map(src => src.id))),
  );
  await db.batch(statements);
  await setMeta(db, "sourceCatalog", catalogKey, now);
}

// 示例条目与首期早报是编造的演示内容，只在本地开发显式开启 `NEWS_DEV_SEED=1` 时写入；线上只写官方信源目录。
export async function ensureSeeded(env: Pick<Env, "DB" | "NEWS_DEV_SEED">): Promise<boolean> {
  const db = env.DB;
  const devSamples = env.NEWS_DEV_SEED === "1";
  const already = await getMeta(db, "seededAt");
  if (already) return false;

  const now = Date.now();
  await syncSourceCatalog(db, now);

  let seededSamples = false;
  const itemCount = devSamples ? await db.prepare("SELECT count(*) AS c FROM items").first<{ c: number }>() : null;
  if (devSamples && (itemCount?.c ?? 0) === 0) {
    const clusterGroups = new Map<string, Array<{ id: string; spec: SeedItemSpec; publishedAt: number }>>();
    const prepared: Array<{ id: string; spec: SeedItemSpec; publishedAt: number }> = [];

    for (const spec of seedItems) {
      const id = await makeItemId(spec.origin === "curatedX" ? "x" : "cloud", spec.url);
      const publishedAt = now - spec.offsetHours * 3_600_000;
      const entry = { id, spec, publishedAt };
      prepared.push(entry);
      if (spec.clusterTopic) {
        const list = clusterGroups.get(spec.clusterTopic) ?? [];
        list.push(entry);
        clusterGroups.set(spec.clusterTopic, list);
      }
    }

    const statements: D1PreparedStatement[] = [];
    for (const entry of prepared) {
      const { id, spec, publishedAt } = entry;
      const group = spec.clusterTopic ? clusterGroups.get(spec.clusterTopic) : undefined;
      let clusterId: string | null = null;
      let clusterCount = 1;
      let clusterLinksJson: string | null = null;

      if (group && group.length > 1) {
        clusterId = `cl_${(await sha256Hex(spec.clusterTopic!)).slice(0, 16)}`;
        clusterCount = group.length;
        if (group[0]!.id === id) {
          const links = group.slice(1).map(other => ({
            title: other.spec.originalTitle,
            url: other.spec.url,
            sourceName: other.spec.sourceName,
            publishedAt: other.publishedAt,
          }));
          clusterLinksJson = JSON.stringify(links);
          statements.push(
            db
              .prepare(
                `INSERT OR IGNORE INTO clusters (id, repItemId, topicKey, linkCount, linksJson, updatedAt)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)`,
              )
              .bind(clusterId, id, spec.clusterTopic!, clusterCount, clusterLinksJson, now),
          );
        }
      }

      statements.push(
        db
          .prepare(
            `INSERT OR IGNORE INTO items (
               id, origin, channelId, sourceId, sourceName, url, canonicalUrl,
               originalTitle, zhTitle, oneLiner, summary, author, publishedAt, fetchedAt,
               hotScore, funScore, tagsJson, clusterId, clusterCount, clusterLinksJson,
               llmEnriched, updatedAt
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, 1, ?14)`,
          )
          .bind(
            id,
            spec.origin,
            spec.channelId,
            spec.sourceId,
            spec.sourceName,
            spec.url,
            spec.url,
            spec.originalTitle,
            spec.zhTitle,
            spec.oneLiner,
            spec.summary,
            spec.author,
            publishedAt,
            now,
            spec.hotScore,
            spec.funScore,
            JSON.stringify(spec.tags),
            clusterId,
            clusterCount,
            clusterLinksJson,
          ),
      );

      if (spec.origin === "curatedX") {
        statements.push(
          db
            .prepare(
              `INSERT OR IGNORE INTO curated_x_items (
                 id, canonicalUrl, url, author, originalTitle, zhTitle, oneLiner,
                 summary, hotScore, funScore, tagsJson, publishedAt, ingestedAt
               ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)`,
            )
            .bind(
              id,
              spec.url,
              spec.url,
              spec.author,
              spec.originalTitle,
              spec.zhTitle,
              spec.oneLiner,
              spec.summary,
              spec.hotScore,
              spec.funScore,
              JSON.stringify(spec.tags),
              publishedAt,
              now,
            ),
        );
      }
    }

    await db.batch(statements);
    seededSamples = true;
  }

  const edCount = devSamples ? await db.prepare("SELECT count(*) AS c FROM editions").first<{ c: number }>() : null;
  if (devSamples && (edCount?.c ?? 0) === 0) {
    await composeAndSaveEdition(db, "am", now, true, true);
    seededSamples = true;
  }

  await setMeta(db, "seededAt", String(now), now);
  const existingCacheVer = await getMeta(db, "cacheVersion");
  if (!existingCacheVer) {
    await setMeta(db, "cacheVersion", String(now), now);
  }
  return seededSamples;
}
