// Coda 模型路由：DeepSeek Harness（dsh）插件。
//
// 随 Coda 内嵌；Coda 启动 `dsh --profile acp --patch <覆盖层>` 时，覆盖层按绝对路径把本文件
// 作为插件加载，配置为 `{ bridge, bootstrap, catalog? }`：
//   - bridge     Coda 模型桥的回环地址，形如 http://127.0.0.1:<端口>
//   - bootstrap  一次性引导令牌，只用来换运行令牌
//   - catalog    初始模型目录 `{ rev, routes: { coda: { models }, 'coda-custom': { models } } }`
//
// 插件只做 dsh 一侧的接口适配，逻辑与凭据都留在 Coda：
//   1. 注册 `coda`（账号模型）与 `coda-custom`（自定义模型）两条路由，模型表取自 Coda 推送的目录；
//   2. 把 dsh 的生成请求按 JSON 转给模型桥，把桥回的 NDJSON 分片原样交还 dsh；
//   3. 按 Coda 指令读写会话权限预设，并上报预设表与各会话当前预设；
//   4. 把 dsh 进程内的实时生成分片（`agent/assistant-stream`）批量转述给模型桥：dsh 的 ACP 只在一步定稿后
//      整段发出思考与正文，Coda 靠这份转述逐字显示（只是预览，定稿仍以 ACP 为准）。
//
// 边界：
//   - 零依赖，只用 Node 内置能力与 dsh 注入的 ctx；不读写磁盘，运行令牌只存在模块内存里。
//   - stdout 归 ACP 协议所有，绝不写；诊断只走上报或 ctx.logger（stderr）。
//   - `apply` 必须同步：它返回被拒绝的 Promise，或挂载后出现未处理的拒绝、定时器里抛错，
//     都会让整个 dsh 进程退出。所以所有异步路径各自带 catch；同步配置错误只让本插件停用。
//   - 取不到 `dsh-llm` 的 `LlmError`，失败一律抛带 `code` 与 `failure` 属性的普通 Error，
//     dsh 按这两个自有属性还原失败码。

export const name = 'coda-model-router'
export const inject = ['llm']

const routes = ['coda', 'coda-custom']
const routeNames = { coda: 'Coda 账号模型', 'coda-custom': 'Coda 自定义模型' }
const levelNames = { off: '关闭', minimal: '最小', low: '低', medium: '中', high: '高', xhigh: '极高', max: '最大' }

// 这三种会话事件之一出现，就可能改变会话当前的权限预设。
const presetEvents = new Set(['permission/preset', 'sandbox/mode', 'approval/policy'])

const reconnectBaseMs = 200
const reconnectMaxMs = 5000
const reportTimeoutMs = 10000
const maxQueuedReports = 200

// 实时分片：约每 50 毫秒发一批；同一块相邻的增量合并，单条合并到 64K 字符就另起一条，一批至多 96K 字符
// （远低于模型桥 1 MiB 的上限）。积压超过 4M 字符说明 Coda 收不过来，在途的生成停止预览（定稿照常显示）。
const liveFlushMs = 50
const maxLiveItemChars = 64 * 1024
const maxLiveBatchChars = 96 * 1024
const maxLiveBatchItems = 256
const maxLiveBacklogChars = 4 * 1024 * 1024
const maxRememberedCommits = 256

// dsh 要的是「已解析」的重试策略（resolveRetryPolicy 的产物，字段必须齐全）。
// 模型桥已在 Rust 侧处理过重试，这里把 maxRetries 设为 0，让 dsh 不再叠一层；
// retryableCodes 只是满足结构（dsh-llm-retry 会对它排序），maxRetries 为 0 时不会生效。
const noRetryPolicy = Object.freeze({
  mode: 'normal',
  maxRetries: 0,
  retryableCodes: Object.freeze(['RATE_LIMIT', 'SERVER', 'TIMEOUT', 'TRANSPORT']),
  initialDelayMs: 500,
  maxDelayMs: 10000,
  jitterRatio: 0.1,
})

// 桥返回的错误体缺少文字时的中文兜底。
const statusMessages = {
  401: 'Coda 账号未登录或登录已失效，请在 Coda 中登录后重试',
  402: 'Coda 账号额度不足，请到 Coda 账号充值',
  403: '该模型当前不可用，请重新选择模型',
  429: '请求过于频繁，请稍后重试',
  502: 'Coda 模型服务暂时不可用，请稍后重试',
  503: 'Coda 模型服务暂时不可用，请稍后重试',
  504: 'Coda 模型服务响应超时，请稍后重试',
}

const messageOf = (error) => String(error?.message ?? error).slice(0, 300)

/** 构造 dsh 认得的失败：自有数据属性 `code` 与 `failure`，二者的 code 必须一致。 */
function llmFailure(message, code, extra = {}) {
  const text = String(message ?? '').trim() || 'Coda 模型请求失败'
  const failure = Object.freeze({ message: text, code, ...extra })
  const error = new Error(text)
  error.name = 'LlmError'
  Object.defineProperty(error, 'code', { value: code, enumerable: true, writable: true, configurable: true })
  Object.defineProperty(error, 'failure', { value: failure, enumerable: true, writable: true, configurable: true })
  return error
}

const aborted = () => llmFailure('请求已取消', 'ABORTED')

/** HTTP 状态到 dsh 失败码。 */
function codeForStatus(status) {
  if (status === 401) return 'AUTH'
  if (status === 402) return 'ACCOUNT_QUOTA'
  if (status === 403) return 'MODEL_UNSUPPORTED'
  if (status === 408 || status === 504) return 'TIMEOUT'
  if (status === 429) return 'RATE_LIMIT'
  if (status >= 500) return 'SERVER'
  return `HTTP_${status}`
}

/** 把模型桥的开始前失败（HTTP 非 2xx + JSON 错误体）转成 dsh 的失败。 */
async function failureFromResponse(res) {
  let detail = {}
  try {
    const parsed = JSON.parse(await res.text())
    if (parsed?.error && typeof parsed.error === 'object') detail = parsed.error
  } catch {
    // 非 JSON 错误体：只用状态码
  }
  const status = res.status
  const code = typeof detail.code === 'string' && /^[A-Z][A-Z0-9_]*$/.test(detail.code) ? detail.code : codeForStatus(status)
  const headerSeconds = Number(res.headers.get('retry-after'))
  const retryAfterMs = Number(detail.retryAfterMs) > 0 ? Number(detail.retryAfterMs) : headerSeconds > 0 ? headerSeconds * 1000 : 0
  const extra = {}
  if (Number.isInteger(status) && status >= 100 && status <= 599) extra.status = status
  if (Number.isFinite(retryAfterMs) && retryAfterMs > 0) extra.providerRetryAfterMs = retryAfterMs
  const message = typeof detail.message === 'string' && detail.message.trim() !== ''
    ? detail.message
    : statusMessages[status] ?? `Coda 模型桥返回 ${status}`
  return llmFailure(message, code, extra)
}

/** 目录里的一条模型整理成插件内部形态：去掉坏数据，免得 dsh 校验元数据时整条路由出错。 */
function cleanModel(raw) {
  if (!raw || typeof raw.id !== 'string' || raw.id === '') return undefined
  const efforts = []
  const seen = new Set()
  for (const level of Array.isArray(raw.reasoningLevels) ? raw.reasoningLevels : []) {
    const id = typeof level === 'string' ? level : level?.id
    if (typeof id !== 'string' || id === '' || seen.has(id)) continue
    seen.add(id)
    const given = typeof level === 'string' ? undefined : level.name
    efforts.push({ id, name: typeof given === 'string' && given !== '' ? given : levelNames[id] ?? id })
  }
  const modalities = (Array.isArray(raw.inputModalities) ? raw.inputModalities : []).filter((m) => m === 'text' || m === 'image')
  return {
    id: raw.id,
    name: typeof raw.name === 'string' && raw.name !== '' ? raw.name : raw.id,
    description: typeof raw.description === 'string' && raw.description !== '' ? raw.description : undefined,
    inputModalities: modalities.length > 0 ? modalities : ['text'],
    contextWindow: Number.isInteger(raw.contextWindow) && raw.contextWindow > 0 ? raw.contextWindow : undefined,
    maxTokens: Number.isSafeInteger(raw.maxTokens) && raw.maxTokens > 0 ? raw.maxTokens : undefined,
    efforts,
    defaultEffort: seen.has(raw.defaultReasoning) ? raw.defaultReasoning : undefined,
  }
}

/** 从没见过的模型：只为续接兜底，名字用模型 ID，思考档位全开（实际能否生成由模型桥决定）。 */
function unknownModel(provider, id) {
  return {
    provider,
    id,
    name: id,
    inputModalities: ['text'],
    reasoning: { efforts: Object.entries(levelNames).map(([level, name]) => ({ id: level, name })) },
  }
}

/** dsh 的 `resolveModel` 结果。 */
function resolvedModel(provider, model) {
  return {
    provider,
    id: model.id,
    name: model.name,
    ...(model.description ? { description: model.description } : {}),
    inputModalities: [...model.inputModalities],
    ...(model.contextWindow ? { context: { contextWindow: model.contextWindow } } : {}),
    ...(model.maxTokens ? { defaultMaxTokens: model.maxTokens } : {}),
    ...(model.efforts.length > 0
      ? {
          reasoning: {
            efforts: model.efforts.map((effort) => ({ ...effort })),
            ...(model.defaultEffort ? { defaultEffort: model.defaultEffort } : {}),
          },
        }
      : {}),
  }
}

/** 目录修订号；取不到有限数字时为 undefined。 */
function catalogRev(catalog) {
  const rev = Number(catalog?.rev ?? catalog?.revision)
  return Number.isFinite(rev) ? rev : undefined
}

function parseBridge(value) {
  let url
  try {
    url = new URL(String(value))
  } catch {
    throw new Error('coda-model-router: bridge 配置无效')
  }
  if (url.protocol !== 'http:' || url.hostname !== '127.0.0.1') {
    throw new Error('coda-model-router: bridge 必须是 http://127.0.0.1:<端口>')
  }
  return url.origin
}

function parseChunk(line) {
  let chunk
  try {
    chunk = JSON.parse(line)
  } catch {
    chunk = undefined
  }
  if (!chunk || typeof chunk.type !== 'string') {
    throw llmFailure('Coda 模型桥返回了无法解析的分片', 'MALFORMED_RESPONSE')
  }
  return chunk
}

export function apply(ctx, config) {
  const settings = config ?? {}
  const bridge = parseBridge(settings.bridge)
  if (typeof settings.bootstrap !== 'string' || settings.bootstrap === '') {
    throw new Error('coda-model-router: 缺少 bootstrap 配置')
  }

  // 插件卸载时整体中止：所有请求、休眠与定时器都挂在这个信号上。
  const life = new AbortController()
  const closed = () => life.signal.aborted

  let token
  let rev = -1
  const catalog = { coda: [], 'coda-custom': [] }
  const remembered = new Map() // 路由 + 模型 -> 见过的模型元数据（tombstone）
  const handles = new Map() // 路由 -> 注册句柄（只含注册成功的）

  const service = (key) => {
    try {
      return ctx.get(key)
    } catch {
      return undefined
    }
  }

  // ---------- 上报（按顺序排队，令牌到手前先攒着） ----------
  const outbox = []
  let pumping = false

  async function pump() {
    if (pumping || !token) return
    pumping = true
    try {
      while (outbox.length > 0 && token && !closed()) {
        const item = outbox.shift()
        try {
          const res = await fetch(`${bridge}/dsh/v1/report`, {
            method: 'POST',
            headers: { 'content-type': 'application/json', authorization: `Bearer ${token}` },
            body: JSON.stringify(item),
            signal: AbortSignal.any([life.signal, AbortSignal.timeout(reportTimeoutMs)]),
          })
          await res.body?.cancel()
        } catch {
          // 上报失败不影响功能
        }
      }
    } finally {
      pumping = false
    }
  }

  function report(kind, data) {
    try {
      outbox.push({ kind, ...data })
      if (outbox.length > maxQueuedReports) outbox.shift()
      pump().catch(() => {})
    } catch {
      // 上报失败不影响功能
    }
  }

  function warn(message) {
    try {
      ctx.logger?.warn?.(`coda-model-router: ${message}`)
    } catch {
      // 日志失败不影响功能
    }
    report('log', { level: 'warn', message })
  }

  // ---------- 实时分片 ----------
  // 尝试号只在同一个 Agent 实例内递增（续接会话会重建 Agent、从头计数，进程重启也一样）：每个 Agent 一个随机前缀，
  // 让 Coda 不会把新的生成当成旧的迟到分片。
  const randomId = () => globalThis.crypto?.randomUUID?.() ?? `${Date.now().toString(36)}${Math.random().toString(36).slice(2)}`
  const agentKeys = new WeakMap()
  const liveQueue = []
  let liveChars = 0
  let liveTimer
  let liveSending = false
  // 某批没送到的生成：之后的增量不再发，保证 Coda 收到的永远是这次生成的前缀，对账才可靠。
  const brokenAttempts = new Set()
  const maxBrokenAttempts = 256
  // 会话 + 事件序号 -> 定稿的助手消息 ID：生成结束帧只带序号，Coda 按消息 ID 与 ACP 的定稿对上。
  const commitIds = new Map()

  function rememberCommit(sessionId, seq, messageId) {
    if (typeof messageId !== 'string' || messageId === '') return
    commitIds.set(`${sessionId}\0${seq}`, messageId)
    if (commitIds.size > maxRememberedCommits) commitIds.delete(commitIds.keys().next().value)
  }

  function flushLiveSoon(ms) {
    if (liveTimer !== undefined) {
      if (ms > 0) return
      clearTimeout(liveTimer)
    }
    liveTimer = setTimeout(() => {
      liveTimer = undefined
      sendLive().catch(() => {})
    }, ms)
    liveTimer.unref?.()
  }

  async function sendLive() {
    if (liveSending) return
    liveSending = true
    try {
      while (liveQueue.length > 0 && !closed()) {
        if (!token) {
          // 还没有运行令牌：预览直接丢掉。
          liveQueue.length = 0
          liveChars = 0
          break
        }
        const batch = []
        let size = 0
        while (liveQueue.length > 0 && batch.length < maxLiveBatchItems && (batch.length === 0 || size < maxLiveBatchChars)) {
          const item = liveQueue.shift()
          size += item.text?.length ?? 0
          batch.push(item)
        }
        liveChars = Math.max(0, liveChars - size)
        const events = batch.map(({ seq, ...item }) => {
          if (item.type !== 'end' || !item.committed) return item
          const messageId = commitIds.get(`${item.sessionId}\0${seq}`)
          return messageId ? { ...item, messageId } : item
        })
        let ok = false
        try {
          const res = await fetch(`${bridge}/dsh/v1/live`, {
            method: 'POST',
            headers: { 'content-type': 'application/json', authorization: `Bearer ${token}` },
            body: JSON.stringify({ events }),
            signal: AbortSignal.any([life.signal, AbortSignal.timeout(reportTimeoutMs)]),
          })
          ok = res.ok
          await res.body?.cancel()
        } catch {
          // 预览送不到不影响生成
        }
        if (!ok) markBroken(batch)
      }
    } finally {
      liveSending = false
    }
    if (liveQueue.length > 0 && !closed()) flushLiveSoon(liveFlushMs)
  }

  // 一批没送到：其中还没结束的生成停止预览，队列里已排着的同一生成的增量一并丢掉（结束帧保留）。
  function markBroken(batch) {
    const failed = new Set(batch.filter((item) => item.type !== 'end').map((item) => item.attempt))
    breakAttempts(batch, [...batch, ...liveQueue])
    dropQueuedDeltas((item) => failed.has(item.attempt))
  }

  // 已经排着结束帧的生成不再记（结束帧会把它移出集合，之后再加就留在里面了）。
  function breakAttempts(items, scan) {
    const ended = new Set()
    for (const item of scan) if (item.type === 'end') ended.add(item.attempt)
    for (const item of items) {
      if (item.type === 'end' || ended.has(item.attempt)) continue
      brokenAttempts.add(item.attempt)
      if (brokenAttempts.size > maxBrokenAttempts) brokenAttempts.delete(brokenAttempts.values().next().value)
    }
  }

  function dropQueuedDeltas(match) {
    for (let i = liveQueue.length - 1; i >= 0; i -= 1) {
      const item = liveQueue[i]
      if (item.type !== 'delta' || !match(item)) continue
      liveChars -= item.text.length
      liveQueue.splice(i, 1)
    }
    liveChars = Math.max(0, liveChars)
  }

  // 积压过多：在途生成的增量丢掉并停止预览（开始与结束帧保留，Coda 据此撤回或对账）。
  function shedLive() {
    breakAttempts(liveQueue.filter((item) => item.type === 'delta'), liveQueue)
    dropQueuedDeltas(() => true)
  }

  function onStreamFrame(agent, frame) {
    const session = agent?.session
    if (!session || session.header?.origin === 'subagent' || !frame) return
    const sessionId = String(session.id ?? session.header?.id ?? '')
    if (sessionId === '') return
    let agentKey = agentKeys.get(agent)
    if (agentKey === undefined) {
      agentKey = randomId()
      agentKeys.set(agent, agentKey)
    }
    const attempt = `${agentKey}:${String(frame.attemptId)}`
    if (frame.type === 'start') {
      brokenAttempts.delete(attempt)
      liveQueue.push({ type: 'start', sessionId, attempt })
      flushLiveSoon(liveFlushMs)
      return
    }
    if (frame.type === 'end') {
      const outcome = frame.outcome
      const committed = outcome?.kind === 'committed' && outcome.eventType === 'assistant/message'
      liveQueue.push({ type: 'end', sessionId, attempt, committed, seq: committed ? outcome.seq : undefined })
      brokenAttempts.delete(attempt)
      flushLiveSoon(0)
      return
    }
    if (frame.type !== 'chunk' || brokenAttempts.has(attempt)) return
    const chunk = frame.chunk
    let kind
    let text
    if (chunk?.type === 'text-delta') [kind, text] = ['text', chunk.text]
    else if (chunk?.type === 'reasoning-delta') [kind, text] = ['thinking', chunk.text]
    else if (chunk?.type === 'tool-call-delta') [kind, text] = ['tool', chunk.argumentsDelta ?? '']
    else return
    if (typeof text !== 'string') return
    const toolName = kind === 'tool' && typeof chunk.name === 'string' && chunk.name !== '' ? chunk.name : undefined
    if (text === '' && !toolName) return
    const last = liveQueue.at(-1)
    if (
      last?.type === 'delta' && last.attempt === attempt && last.block === chunk.index && last.kind === kind
      && last.text.length < maxLiveItemChars
    ) {
      last.text += text
      if (toolName && !last.toolName) last.toolName = toolName
    } else {
      liveQueue.push({
        type: 'delta',
        sessionId,
        attempt,
        block: chunk.index,
        kind,
        text,
        ...(kind === 'tool' ? { toolCallId: String(chunk.id ?? ''), ...(toolName ? { toolName } : {}) } : {}),
      })
    }
    liveChars += text.length
    if (liveChars > maxLiveBacklogChars) shedLive()
    flushLiveSoon(liveFlushMs)
  }

  // ---------- 目录 ----------
  function storeCatalog(next) {
    const nextRev = catalogRev(next)
    if (nextRev !== undefined) rev = nextRev
    for (const route of routes) {
      const models = []
      const ids = new Set()
      for (const raw of Array.isArray(next?.routes?.[route]?.models) ? next.routes[route].models : []) {
        const model = cleanModel(raw)
        if (!model || ids.has(model.id)) continue
        ids.add(model.id)
        models.push(model)
        remembered.set(`${route}\0${model.id}`, model)
      }
      catalog[route] = models
    }
  }

  function onCatalog(next) {
    const nextRev = catalogRev(next)
    if (nextRev === undefined) {
      warn('目录推送缺少有效的 rev，已忽略')
      return
    }
    if (nextRev <= rev) return // 重连后首份目录或重复推送
    storeCatalog(next)
    for (const [route, handle] of handles) {
      try {
        handle.replace([route])
      } catch (error) {
        warn(`通知 dsh 更新路由 ${route} 失败：${messageOf(error)}`)
      }
    }
    report('catalog-applied', { rev: nextRev })
  }

  // ---------- 适配器（鸭子类型，不能 import dsh-llm 的 LlmAdapter） ----------
  async function inlineImages(messages, signal) {
    const hasImage = (message) => Array.isArray(message?.content) && message.content.some((block) => block?.type === 'image')
    if (!messages.some(hasImage)) return messages
    const attachments = service('attachments')
    if (!attachments) throw llmFailure('dsh 附件服务不可用，无法读取图片', 'INVALID_REQUEST')
    const loaded = new Map() // 附件 id -> 读取任务，同一张图在历史里出现多次只读一次
    const load = (ref) => {
      let task = loaded.get(ref?.attachmentId)
      if (!task) {
        task = Promise.resolve()
          .then(() => attachments.readImage(ref, signal))
          .then((stored) => ({
            mediaType: stored.ref?.mediaType ?? ref.mediaType,
            data: Buffer.from(stored.data.buffer, stored.data.byteOffset, stored.data.byteLength).toString('base64'),
          }))
        loaded.set(ref?.attachmentId, task)
      }
      return task
    }
    const inlineBlock = async (block) => {
      if (block?.type !== 'image') return block
      // 已被 dsh 因请求体积卸载的图片没有字节可发，换成一行说明。
      if (block.offloaded) return { type: 'text', text: `[image omitted; attachment ${String(block.attachment?.attachmentId ?? '')}]` }
      const { mediaType, data } = await load(block.attachment)
      return { type: 'image', mediaType, data }
    }
    try {
      return await Promise.all(
        messages.map(async (message) => (hasImage(message) ? { ...message, content: await Promise.all(message.content.map(inlineBlock)) } : message)),
      )
    } catch (error) {
      if (signal?.aborted) throw aborted()
      throw llmFailure(`无法读取图片附件：${messageOf(error)}`, 'INVALID_REQUEST')
    }
  }

  // 只做传输：序列化请求、转给模型桥，把 NDJSON 逐行还原成 StreamChunk。
  async function* generate(options) {
    const signal = options.signal
    if (signal?.aborted || closed()) throw aborted()
    await tokenReady
    if (!token) throw llmFailure('无法连接 Coda 模型桥（未取得访问令牌）', 'TRANSPORT')

    const messages = await inlineImages(Array.isArray(options.messages) ? options.messages : [], signal)
    const body = {}
    for (const [key, value] of Object.entries(options)) {
      if (key === 'signal' || key === 'toolHistory' || value === undefined) continue
      body[key] = value
    }
    body.messages = messages

    // 消费方提前结束迭代时，finally 中止请求，模型桥随之取消上游。
    const request = new AbortController()
    const fused = AbortSignal.any([request.signal, life.signal, ...(signal ? [signal] : [])])
    try {
      let res
      try {
        res = await fetch(`${bridge}/dsh/v1/generate`, {
          method: 'POST',
          headers: { 'content-type': 'application/json', accept: 'application/x-ndjson', authorization: `Bearer ${token}` },
          body: JSON.stringify(body),
          signal: fused,
        })
      } catch (error) {
        if (fused.aborted) throw aborted()
        throw llmFailure(`无法连接 Coda 模型桥（${error?.cause?.code ?? error?.name ?? '未知错误'}）`, 'TRANSPORT')
      }
      if (!res.ok) throw await failureFromResponse(res)

      const decoder = new TextDecoder()
      let buffer = ''
      try {
        for await (const part of res.body) {
          buffer += decoder.decode(part, { stream: true })
          let newline
          while ((newline = buffer.indexOf('\n')) >= 0) {
            const line = buffer.slice(0, newline).trim()
            buffer = buffer.slice(newline + 1)
            if (line === '') continue // 空行可作保活
            const chunk = parseChunk(line)
            yield chunk
            if (chunk.type === 'finish') return
          }
        }
        buffer += decoder.decode()
        if (buffer.trim() !== '') {
          const chunk = parseChunk(buffer.trim())
          yield chunk
          if (chunk.type === 'finish') return
        }
        throw llmFailure('Coda 模型桥响应提前结束', 'STREAM_CLOSED')
      } catch (error) {
        if (error?.failure) throw error
        if (fused.aborted) throw aborted()
        throw llmFailure(`Coda 模型桥响应中断（${error?.cause?.code ?? error?.message ?? error}）`, 'STREAM_CLOSED')
      }
    } finally {
      request.abort()
    }
  }

  const adapter = {
    providerInfo: (provider) => ({ id: provider, name: routeNames[provider] ?? provider }),
    providerRetryPolicy: () => noRetryPolicy,
    imageRequestPricing: () => undefined,
    imageRequestTarget: (_provider, _model, image) => ({ width: image.width, height: image.height, maxBytes: image.bytes }),
    async listModels(provider) {
      return (catalog[provider] ?? []).map((model) => ({
        provider,
        id: model.id,
        name: model.name,
        ...(model.description ? { description: model.description } : {}),
        inputModalities: [...model.inputModalities],
      }))
    },
    // 目录里没有的模型：见过的按记住的元数据回答（tombstone）；从没见过的（例如续接一个模型已下架的旧会话）宽松返回，
    // 并声明全部思考档位，免得 dsh 因会话里记着的强度拒绝续接。请求照样由模型桥以 403 拒绝，主人重选即可。
    async resolveModel(provider, model) {
      const found = (catalog[provider] ?? []).find((item) => item.id === model) ?? remembered.get(`${provider}\0${model}`)
      return found ? resolvedModel(provider, found) : unknownModel(provider, model)
    },
    async prepareCall(provider, model, _signal) {
      return { model: await adapter.resolveModel(provider, model), stream: (options) => generate(options) }
    },
    stream: (options) => generate(options),
  }

  // ---------- 权限预设 ----------
  const known = new Map() // 会话 id -> 最近上报的预设
  const dirty = new Map() // 会话 id -> 待同步的会话
  let syncScheduled = false
  let presetsSent = false

  function syncSession(session) {
    try {
      const id = String(session.header.id)
      const presets = service('permissionPresets')
      if (!presets) return
      const preset = presets.current(session)
      if (known.get(id) === preset) return
      known.set(id, preset)
      report('session-preset', { sessionId: id, preset })
    } catch {
      // 预设服务未就绪或会话已释放：下次事件再试
    }
  }

  // 一次 set 会连发三个事件，等它们都落完（微任务）再读，免得上报到中间态。
  function markDirty(session) {
    dirty.set(String(session.header.id), session)
    if (syncScheduled) return
    syncScheduled = true
    queueMicrotask(() => {
      syncScheduled = false
      const batch = [...dirty.values()]
      dirty.clear()
      for (const session of batch) syncSession(session)
    })
  }

  function reportPresets() {
    if (presetsSent) return true
    try {
      const presets = service('permissionPresets')
      if (!presets) return false
      const table = presets.catalog()
      const options = table.options.map((option) => option.value)
      presetsSent = true
      report('presets', { options, defaultPreset: table.defaultPreset })
      return true
    } catch {
      return false
    }
  }

  function onPreset(command) {
    let error
    try {
      const session = service('sessions')?.get(command?.sessionId)
      if (!session) throw new Error('会话不存在或尚未在本进程中打开')
      const presets = service('permissionPresets')
      if (!presets) throw new Error('权限预设服务不可用')
      if (typeof command.preset !== 'string' || !presets.names.includes(command.preset)) {
        throw new Error(`未知的权限预设：${String(command.preset)}`)
      }
      presets.set(session, command.preset)
      syncSession(session) // 先报当前预设再报结果，调用方拿到结果时状态已是新的
    } catch (cause) {
      error = messageOf(cause)
    }
    report('preset-result', {
      reqId: typeof command?.reqId === 'string' ? command.reqId : '',
      ok: error === undefined,
      ...(error === undefined ? {} : { error }),
    })
  }

  // ---------- 控制通道：换令牌、订阅目录与预设指令 ----------
  const sleep = (ms) =>
    new Promise((resolve) => {
      if (closed()) return resolve()
      const done = () => {
        clearTimeout(timer)
        life.signal.removeEventListener('abort', done)
        resolve()
      }
      const timer = setTimeout(done, ms)
      life.signal.addEventListener('abort', done, { once: true })
    })

  async function exchangeToken(bootstrap) {
    // 只在连接层失败时重试；桥明确拒绝（引导令牌用过或未知）就不再试。
    for (let attempt = 0; attempt < 5 && !closed(); attempt += 1) {
      let res
      try {
        res = await fetch(`${bridge}/dsh/v1/token`, {
          method: 'POST',
          headers: { 'content-type': 'application/json' },
          body: JSON.stringify({ bootstrap }),
          signal: life.signal,
        })
      } catch {
        await sleep(reconnectBaseMs * 2 ** attempt)
        continue
      }
      try {
        if (!res.ok) {
          await res.body?.cancel()
          warn(`换取运行令牌失败：HTTP ${res.status}`)
          return false
        }
        const issued = (await res.json())?.token
        if (typeof issued !== 'string' || issued === '') throw new Error('响应里没有令牌')
        token = issued
        return true
      } catch (error) {
        warn(`换取运行令牌失败：${messageOf(error)}`)
        return false
      }
    }
    return false
  }

  function onEvent(event, raw) {
    try {
      const data = JSON.parse(raw)
      if (event === 'catalog') onCatalog(data)
      else if (event === 'preset') onPreset(data)
    } catch (error) {
      warn(`处理控制事件 ${event} 失败：${messageOf(error)}`)
    }
  }

  // 读一条 SSE 连接直到断开。
  async function subscribe() {
    const res = await fetch(`${bridge}/dsh/v1/events`, {
      headers: { authorization: `Bearer ${token}`, accept: 'text/event-stream' },
      signal: life.signal,
    })
    if (!res.ok) {
      await res.body?.cancel()
      throw new Error(`events 返回 ${res.status}`)
    }
    const decoder = new TextDecoder()
    let buffer = ''
    let event = 'message'
    let data = []
    for await (const part of res.body) {
      buffer += decoder.decode(part, { stream: true })
      let newline
      while ((newline = buffer.indexOf('\n')) >= 0) {
        let line = buffer.slice(0, newline)
        buffer = buffer.slice(newline + 1)
        if (line.endsWith('\r')) line = line.slice(0, -1)
        if (line === '') {
          if (data.length > 0) onEvent(event, data.join('\n'))
          event = 'message'
          data = []
        } else if (!line.startsWith(':')) {
          const colon = line.indexOf(':')
          const field = colon < 0 ? line : line.slice(0, colon)
          const value = colon < 0 ? '' : line.slice(colon + 1).replace(/^ /, '')
          if (field === 'event') event = value
          else if (field === 'data') data.push(value)
        }
      }
    }
  }

  // 令牌到手后一直跟着目录与预设指令走，断线按指数退避重连，直到插件卸载。
  async function follow() {
    pump().catch(() => {})
    reportPresets()
    let delay = reconnectBaseMs
    let outage = false
    while (!closed()) {
      const startedAt = Date.now()
      try {
        await subscribe()
      } catch (error) {
        if (closed()) return
        if (!outage) warn(`目录推送连接断开，正在重连：${messageOf(error)}`)
        outage = true
      }
      if (closed()) return
      if (Date.now() - startedAt >= reconnectMaxMs) {
        delay = reconnectBaseMs
        outage = false
      }
      await sleep(delay)
      delay = Math.min(delay * 2, reconnectMaxMs)
    }
  }

  // ---------- 挂载 ----------
  // 初始目录写在覆盖层里：经 SSE 送达的首份目录比 initialize 晚，会与首个 session/new 竞态。
  if (settings.catalog) storeCatalog(settings.catalog)

  // 逐条注册：registerAdapter 对一次传入的路由全有或全无，撞名时只丢撞名的那条。
  const registered = []
  for (const route of routes) {
    try {
      handles.set(route, ctx.llm.registerAdapter([route], adapter))
      registered.push({ id: route, ok: true })
    } catch (error) {
      registered.push({ id: route, ok: false, error: messageOf(error) })
    }
  }
  report('registered', { routes: registered })

  // 会话出现（新建或续接）与会话事件都可能带来预设变化。监听器里绝不能抛错：
  // session/created 的同步异常会让会话创建回滚。
  try {
    ctx.on('session/created', (session) => {
      try {
        if (session.header.origin !== 'subagent') markDirty(session)
      } catch {
        // 监听失败不影响会话
      }
    })
    ctx.on('session/event', (session, event) => {
      try {
        if (session.header.origin === 'subagent') return
        if (event.type === 'assistant/message') rememberCommit(String(session.header.id), event.seq, event.data?.message?.id)
        if (presetEvents.has(event.type) || !known.has(String(session.header.id))) markDirty(session)
        if (!presetsSent) reportPresets()
      } catch {
        // 监听失败不影响会话
      }
    })
    // 实时生成分片：dsh 在生成循环里同步调用，这里只排队，绝不抛错、不做耗时工作。
    ctx.on('agent/assistant-stream', (payload) => {
      try {
        onStreamFrame(payload?.agent, payload?.frame)
      } catch {
        // 预览失败不影响生成
      }
    })
    ctx.on('session/disposed', (session) => {
      try {
        known.delete(String(session.header.id))
        dirty.delete(String(session.header.id))
      } catch {
        // 监听失败不影响会话
      }
    })
  } catch (error) {
    warn(`监听会话事件失败：${messageOf(error)}`)
  }

  // 预设服务在挂载时多半还没就绪：就绪后上报一次预设表（最多轮询约 30 秒，之后由会话事件补上）。
  let polls = 0
  const pollTimer = setInterval(() => {
    try {
      polls += 1
      if (reportPresets() || polls >= 120 || closed()) clearInterval(pollTimer)
    } catch {
      clearInterval(pollTimer)
    }
  }, 250)
  pollTimer.unref?.()

  ctx.effect(() => () => {
    clearInterval(pollTimer)
    if (liveTimer !== undefined) clearTimeout(liveTimer)
    life.abort()
  })

  // 换令牌立即开始；generate 等它落定（成功或失败）后再读 token。
  const tokenReady = exchangeToken(settings.bootstrap).catch(() => false)
  tokenReady
    .then((ok) => (ok ? follow() : undefined))
    .catch((error) => {
      if (!closed()) warn(`连接模型桥失败：${messageOf(error)}`)
    })
}
